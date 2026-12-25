//! Dedicated Win32 kernel message-pump thread, `HWND_MESSAGE` wakeup channel,
//! lock-free `Arc<AppConfig>` runtime state, app-rule auto-application, and
//! [`OverlayController`] port.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, Once};
use std::thread;
use std::time::Duration;

use lumapane_core::{
    AppConfig,
    BatchMacroAction, CoreError, ForegroundAction,
    GpuAdapterInfo, HwndId, KernelCommand, KernelStats,
    ManagedWindowProfileSnapshot, NormalizedCropRect, OverlayConfigMutation,
    ParsedHotkey, RecoveryLedgerStore, RememberedAppState, WheelAdjustTarget, WheelPrecision, WindowAction,
    WindowFilterToggleKind, WindowShaderEffects,
};
use windows::core::Error as WinError;
use windows::Win32::Foundation::{
    ERROR_BROKEN_PIPE, ERROR_TIMEOUT,
    LPARAM, WPARAM,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, WM_APP,
};

use crate::dpi::hwnd_from_id;
use crate::error::{Win32Error, Win32Result};
use crate::registry::WindowStateRegistry;
use crate::window::{
    get_extended_frame_bounds,
    is_valid_window, is_window_cloaked, is_window_minimized,
    is_window_visible,
};

const MODULE_NAME: &str = "win32::kernel";

/// Window class registered for the hidden `HWND_MESSAGE` command-wakeup pump.
pub const KERNEL_MESSAGE_WINDOW_CLASS: &str = "LumaPane.KernelMessagePump";

/// Custom application message posted to the `HWND_MESSAGE` pump whenever a [`KernelCommand`] is queued.
pub const WM_APP_WAKE: u32 = WM_APP + 1;

/// Interval (`50ms` / 20 Hz) used for on-demand periodic overlay ticks and delayed rule application.
pub const UI_PERIODIC_INTERVAL_MS: u32 = 50;

/// High-frequency interval (`16ms` / ~60 FPS) used while an interactive overlay needs smooth
/// real-time pointer tracking (e.g. top-edge pull-down cue gliding along a window's top rim).
pub const UI_HIGH_FREQ_INTERVAL_MS: u32 = 16;

/// Stabilization delay (`120ms`) after `EVENT_OBJECT_SHOW` before applying a matched [`SavedAppProfile`].
pub const SAVED_PROFILE_APPLY_DELAY_MS: u64 = 120;

const COMMAND_REPLY_TIMEOUT: Duration = Duration::from_secs(3);

const TIMER_ID_HOVER_POLL: usize = 1;
const TIMER_ID_HOVER_ANIM: usize = 2;
const TIMER_ID_UI_PERIODIC: usize = 3;
const TIMER_ID_MODIFIER_WHEEL_ARM: usize = 4;
const MODIFIER_WHEEL_HOLD_ARM_MS: u32 = 100;
const HID_USAGE_PAGE_GENERIC: u16 = 0x01;
const HID_USAGE_GENERIC_KEYBOARD: u16 = 0x06;

static PUMP_CLASS_INIT: Once = Once::new();


mod actions;
mod profile_sync;
mod pump;
mod runtime;
mod wheel_input;

use pump::run_kernel_thread;
use runtime::KernelRuntime;

/// Picture-in-Picture overlay operations delegated from the Win32 kernel to [`OverlayController`].
#[derive(Debug, Clone, PartialEq)]
pub enum PipOverlayAction {
    /// Toggles PiP preview for the target window, optionally applying an initial crop region.
    Toggle { crop: Option<NormalizedCropRect> },
    /// Toggles interactive input forwarding on an active PiP window.
    ToggleInteract,
    /// Opens the interactive magnetic crop selector overlay for the target window.
    StartCrop,
    /// Closes any active PiP session for the target window and restores its original placement.
    Exit,
}

/// Boolean state transition directive passed to overlay filter handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToggleOrSet {
    /// Flips the current boolean state.
    Toggle,
    /// Forces an explicit boolean state.
    Set(bool),
}

impl ToggleOrSet {
    /// Resolves the next boolean state given `current`.
    #[must_use]
    pub const fn resolve(self, current: bool) -> bool {
        match self {
            Self::Toggle => !current,
            Self::Set(val) => val,
        }
    }
}

/// Port implemented by `lumapane-overlay` and executed synchronously on the Win32 kernel thread.
///
/// Running overlay management on the same STA thread as `SetWinEventHook` eliminates cross-thread
/// serialization lag during window dragging while preserving strict one-way crate decoupling.
pub trait OverlayController: 'static {
    /// Invoked whenever the immutable [`AppConfig`] snapshot is hot-swapped.
    fn on_config_updated(&mut self, _config: &AppConfig, _registry: &mut WindowStateRegistry) {}

    /// Shows, updates, or hides the Direct2D highlight border around a topmost window.
    fn sync_topmost_border(&mut self, _hwnd: HwndId, _visible: bool, _config: &AppConfig) {}

    /// Invoked on `EVENT_SYSTEM_FOREGROUND` with the active eligible window (if allowed) and fullscreen state.
    fn on_foreground_changed(
        &mut self,
        _fg_hwnd: Option<HwndId>,
        _fullscreen_active: bool,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) {
    }

    /// Invoked on `EVENT_OBJECT_LOCATIONCHANGE` when a window moves, resizes, maximizes, or restores.
    fn on_window_location_changed(
        &mut self,
        _hwnd: HwndId,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) {
    }

    /// Invoked on minimize, un-minimize, show, or hide state transitions.
    fn on_window_visibility_or_minimize_changed(
        &mut self,
        _hwnd: HwndId,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) {
    }

    /// Invoked on `EVENT_OBJECT_DESTROY` to tear down orphaned overlay attachments.
    fn on_window_destroyed(
        &mut self,
        _hwnd: HwndId,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) {
    }

    /// Returns `true` when the overlay subsystem needs the `50ms` periodic UI timer active.
    fn needs_periodic_ui_tick(&self, _config: &AppConfig, _registry: &WindowStateRegistry) -> bool {
        false
    }

    /// Returns `true` when an interactive overlay needs smooth ~60 FPS (`16ms`) pointer tracking.
    fn needs_high_freq_ui_tick(&self) -> bool {
        false
    }

    /// Advances periodic overlay state (e.g. hover toolbar dwell, auto-move) and returns queued window actions.
    fn on_periodic_ui_tick(
        &mut self,
        _now_ms: u64,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) -> Vec<(HwndId, WindowAction)> {
        Vec::new()
    }

    /// Drains any user-initiated configuration mutations emitted by native overlay controls
    /// during the latest periodic tick (e.g. Hover Toolbar sub-panel toggles or filter/spotlight sliders).
    fn drain_config_mutations(&mut self) -> Vec<OverlayConfigMutation> {
        Vec::new()
    }

    /// Resolves an optional target window override for a foreground hotkey action before
    /// falling back to `GetForegroundWindow()` (for example, targeting an active PiP session
    /// under the cursor or the most recent PiP when toggling Interact mode).
    fn resolve_hotkey_target_override(
        &self,
        _action: ForegroundAction,
        _cursor: (i32, i32),
    ) -> Option<HwndId> {
        None
    }

    /// Returns a window handle for which hover-to-opaque restoration should be temporarily
    /// suppressed (for example while the Hover Toolbar opacity slider sub-panel is open for it).
    fn opacity_hover_suppressed_hwnd(&self) -> Option<HwndId> {
        None
    }

    /// Populates overlay-owned per-window state (active shader filters, acrylic, spotlight, PiP
    /// normalized crop) into `snapshots` so Settings Center can capture the live window
    /// configuration in one click.
    fn fill_managed_profile_snapshots(
        &self,
        _snapshots: &mut HashMap<HwndId, ManagedWindowProfileSnapshot>,
    ) {
    }

    /// Handles a PiP action for `_hwnd`.
    fn handle_pip_action(
        &mut self,
        _hwnd: HwndId,
        _action: PipOverlayAction,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        Ok(())
    }

    /// Handles a single Layer 1 window filter toggle/set action for `_hwnd`.
    fn handle_window_filter_action(
        &mut self,
        _hwnd: HwndId,
        _kind: WindowFilterToggleKind,
        _mode: ToggleOrSet,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        Ok(())
    }

    /// Toggles Layer 1 quick filter preset (`quick_shader_preset`) when no filter/acrylic is
    /// active, or disables all active Layer 1 shader filters / acrylic on `_hwnd`.
    fn handle_toggle_quick_filter_or_clear(
        &mut self,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        self.handle_window_filter_action(
            hwnd,
            WindowFilterToggleKind::SmartDark,
            ToggleOrSet::Toggle,
            config,
            registry,
        )
    }

    /// Replaces the active Layer 1 [`WindowShaderEffects`] combination for `_hwnd`.
    fn handle_set_shader_effects(
        &mut self,
        _hwnd: HwndId,
        _effects: WindowShaderEffects,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        Ok(())
    }

    /// Handles a Focus Spotlight toggle/set action for `_hwnd`.
    fn handle_spotlight_action(
        &mut self,
        _hwnd: HwndId,
        _mode: ToggleOrSet,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        Ok(())
    }

    /// Triggers or toggles a zero-hook hotkey + mouse wheel adjustment session for `_target`.
    #[allow(clippy::too_many_arguments)]
    fn handle_wheel_adjust_trigger(
        &mut self,
        _hwnd: Option<HwndId>,
        _target: WheelAdjustTarget,
        _precision: WheelPrecision,
        _hold_keys: WheelHoldKeySpec,
        _cursor: (i32, i32),
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        Ok(())
    }

    /// Handles foreground `ToggleSpotlight` (`Alt+F`) even when focus is on desktop, taskbar, or
    /// an excluded window so global desktop spotlight can toggle seamlessly.
    fn handle_foreground_toggle_spotlight(
        &mut self,
        fg_hwnd: Option<HwndId>,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        if let Some(hwnd) = fg_hwnd {
            self.handle_spotlight_action(hwnd, ToggleOrSet::Toggle, config, registry)
        } else {
            Ok(())
        }
    }

    /// Invoked on high-frequency (`16ms`) UI timer ticks with the live physical screen cursor
    /// coordinates (`GetCursorPos`), obeying `ARCH001` (zero `WH_MOUSE_LL`).
    fn on_high_freq_cursor_tick(
        &mut self,
        _now_ms: u64,
        _cursor: (i32, i32),
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) {
    }

    /// Toggles a desktop floating anchor for `_hwnd`.
    fn handle_anchor_toggle(
        &mut self,
        _hwnd: HwndId,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        Ok(())
    }

    /// Executes a desktop-wide batch macro across overlay subsystems.
    fn handle_batch_macro(
        &mut self,
        _action: BatchMacroAction,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        Ok(())
    }

    /// Populates live overlay-specific counters onto `_stats`.
    fn fill_overlay_stats(&self, _stats: &mut KernelStats) {}

    /// Queries D3D11 / WGC hardware adapter capabilities initialized on the kernel thread.
    fn query_gpu_adapter(&self) -> Option<GpuAdapterInfo> {
        None
    }

    /// Destroys all active overlay windows prior to bulk restoration or kernel shutdown.
    fn shutdown_all(&mut self, _registry: &mut WindowStateRegistry) {}
}

/// Default zero-overhead [`OverlayController`] used in headless kernel mode and isolated Win32 tests.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopOverlayController;

impl OverlayController for NoopOverlayController {}

/// Virtual-key codes monitored via lightweight read-only `GetAsyncKeyState` during hold-mode
/// wheel adjustment sessions (obeying `ARCH001`: zero `WH_KEYBOARD_LL` / `WH_MOUSE_LL`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WheelHoldKeySpec {
    pub modifier_vks: Vec<u16>,
    pub primary_vk: Option<u16>,
}

/// Converts a canonical [`ParsedHotkey`] into its Win32 virtual-key hold specification.
#[must_use]
pub fn parsed_hotkey_to_hold_spec(parsed: &ParsedHotkey) -> WheelHoldKeySpec {
    let mut modifier_vks = Vec::with_capacity(4);
    if parsed.modifiers.ctrl {
        modifier_vks.push(0x11); // VK_CONTROL
    }
    if parsed.modifiers.alt {
        modifier_vks.push(0x12); // VK_MENU
    }
    if parsed.modifiers.shift {
        modifier_vks.push(0x10); // VK_SHIFT
    }
    if parsed.modifiers.win {
        modifier_vks.push(0x5B); // VK_LWIN (checked alongside VK_RWIN in overlay)
    }
    WheelHoldKeySpec {
        modifier_vks,
        primary_vk: map_canonical_key_to_vk(&parsed.key),
    }
}

pub(super) fn map_canonical_key_to_vk(key: &str) -> Option<u16> {
    if key.len() == 1 {
        let ch = key.as_bytes()[0];
        if ch.is_ascii_uppercase() || ch.is_ascii_digit() {
            return Some(u16::from(ch));
        }
    }
    if let Some(rest) = key.strip_prefix('F') {
        if let Ok(num) = rest.parse::<u16>() {
            if (1..=24).contains(&num) {
                return Some(0x70 + (num - 1));
            }
        }
    }
    match key {
        "Space" => Some(0x20),
        "Tab" => Some(0x09),
        "Enter" => Some(0x0D),
        "Escape" => Some(0x1B),
        "Backspace" => Some(0x08),
        "Insert" => Some(0x2D),
        "Delete" => Some(0x2E),
        "Home" => Some(0x24),
        "End" => Some(0x23),
        "PageUp" => Some(0x21),
        "PageDown" => Some(0x22),
        "Left" | "ArrowLeft" => Some(0x25),
        "Up" | "ArrowUp" => Some(0x26),
        "Right" | "ArrowRight" => Some(0x27),
        "Down" | "ArrowDown" => Some(0x28),
        "Minus" | "-" => Some(0xBD),
        "Equal" | "=" => Some(0xBB),
        "BracketLeft" | "[" => Some(0xDB),
        "BracketRight" | "]" => Some(0xDD),
        "Semicolon" | ";" => Some(0xBA),
        "Quote" | "'" => Some(0xDE),
        "Comma" | "," => Some(0xBC),
        "Period" | "." => Some(0xBE),
        "Slash" | "/" => Some(0xBF),
        "Backquote" | "`" => Some(0xC0),
        "Backslash" | "\\" => Some(0xDC),
        _ => None,
    }
}

/// Callback invoked when a native overlay control mutates a persisted preference.
pub type OverlayConfigMutationCallback = Arc<dyn Fn(OverlayConfigMutation) + Send + Sync>;

/// Callback invoked when the kernel records or clears a per-app remembered [`WindowStateBundle`].
pub type RememberedAppStateCallback = Arc<dyn Fn(RememberedAppState) + Send + Sync>;

/// Startup configuration passed to [`KernelHandle::spawn`].
#[derive(Clone)]
pub struct KernelSpawnOptions {
    /// Initial immutable application configuration snapshot.
    pub initial_config: Arc<AppConfig>,
    /// Disk store backing `recovery_ledger.json`.
    pub ledger_store: RecoveryLedgerStore,
    /// Process ID excluded from target window eligibility (`Some(std::process::id())` in production, `None` in same-process tests).
    pub excluded_pid: Option<u32>,
    /// Whether to run `reconcile_crash_ledger_on_startup` before installing hooks.
    pub reconcile_crash_ledger: bool,
    /// Optional host callback receiving configuration mutations triggered from native overlays.
    pub on_overlay_config_mutation: Option<OverlayConfigMutationCallback>,
    /// Optional host callback receiving updated per-app remembered window state bundles.
    pub on_remembered_app_state_changed: Option<RememberedAppStateCallback>,
}

impl std::fmt::Debug for KernelSpawnOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KernelSpawnOptions")
            .field("excluded_pid", &self.excluded_pid)
            .field("reconcile_crash_ledger", &self.reconcile_crash_ledger)
            .field(
                "has_overlay_config_callback",
                &self.on_overlay_config_mutation.is_some(),
            )
            .field(
                "has_remembered_state_callback",
                &self.on_remembered_app_state_changed.is_some(),
            )
            .finish()
    }
}

impl KernelSpawnOptions {
    /// Creates production startup options excluding the current LumaPane process and reconciling any crash ledger.
    #[must_use]
    pub fn new(initial_config: Arc<AppConfig>, ledger_store: RecoveryLedgerStore) -> Self {
        Self {
            initial_config,
            ledger_store,
            excluded_pid: Some(std::process::id()),
            reconcile_crash_ledger: true,
            on_overlay_config_mutation: None,
            on_remembered_app_state_changed: None,
        }
    }
}

/// Thread-safe handle (`Clone + Send + Sync`) for dispatching commands to the dedicated Win32 kernel loop.
#[derive(Clone)]
pub struct KernelHandle {
    cmd_tx: Arc<Mutex<mpsc::Sender<KernelCommand>>>,
    wake_hwnd: HwndId,
    gpu_info: Option<GpuAdapterInfo>,
    join_handle: Arc<Mutex<Option<thread::JoinHandle<()>>>>,
    shutdown_lock: Arc<Mutex<()>>,
    shutdown_done: Arc<AtomicBool>,
}

pub(super) const _: fn() = || {
    pub(super) fn assert_clone_send_sync_static<T: Clone + Send + Sync + 'static>() {}
    assert_clone_send_sync_static::<KernelHandle>();
};

impl std::fmt::Debug for KernelHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KernelHandle")
            .field("wake_hwnd", &self.wake_hwnd)
            .field("gpu_info", &self.gpu_info)
            .field("shutdown_done", &self.shutdown_done.load(Ordering::Relaxed))
            .finish()
    }
}

impl KernelHandle {
    /// Spawns the dedicated `"lumapane-win32-kernel"` thread, initializes STA COM, `HWND_MESSAGE`,
    /// `SetWinEventHook`, and `overlay_factory`, and returns a connected [`KernelHandle`].
    pub fn spawn<F, O>(options: KernelSpawnOptions, overlay_factory: F) -> Win32Result<Self>
    where
        F: FnOnce(&AppConfig) -> Win32Result<O> + Send + 'static,
        O: OverlayController,
    {
        let (cmd_tx, cmd_rx) = mpsc::channel::<KernelCommand>();
        let (startup_tx, startup_rx) =
            mpsc::sync_channel::<Win32Result<(HwndId, Option<GpuAdapterInfo>)>>(1);

        let join_handle = thread::Builder::new()
            .name("lumapane-win32-kernel".to_string())
            .spawn(move || {
                run_kernel_thread(options, overlay_factory, cmd_rx, startup_tx);
            })
            .map_err(CoreError::Io)?;

        let startup_res = startup_rx.recv().map_err(|_| Win32Error::WinApi {
            context: "KernelHandle::spawn(startup_rx)",
            source: WinError::new(
                ERROR_BROKEN_PIPE.to_hresult(),
                "Win32 内核线程在完成初始化前意外退出",
            ),
        });

        match startup_res {
            Ok(Ok((wake_hwnd, gpu_info))) => Ok(Self {
                cmd_tx: Arc::new(Mutex::new(cmd_tx)),
                wake_hwnd,
                gpu_info,
                join_handle: Arc::new(Mutex::new(Some(join_handle))),
                shutdown_lock: Arc::new(Mutex::new(())),
                shutdown_done: Arc::new(AtomicBool::new(false)),
            }),
            Ok(Err(err)) => {
                let _ = join_handle.join();
                Err(err)
            }
            Err(err) => {
                let _ = join_handle.join();
                Err(err)
            }
        }
    }

    /// Spawns the Win32 kernel thread using [`NoopOverlayController`].
    pub fn spawn_with_noop_overlay(options: KernelSpawnOptions) -> Win32Result<Self> {
        Self::spawn(options, |_cfg| Ok(NoopOverlayController))
    }

    /// Returns the hidden `HWND_MESSAGE` handle used to wake the kernel message pump.
    #[must_use]
    pub const fn wake_hwnd(&self) -> HwndId {
        self.wake_hwnd
    }

    /// Returns hardware graphics adapter information queried during kernel startup, if available.
    #[must_use]
    pub fn gpu_adapter(&self) -> Option<&GpuAdapterInfo> {
        self.gpu_info.as_ref()
    }

    /// Enqueues `cmd` and immediately wakes the kernel `GetMessageW` pump via `PostMessageW(WM_APP_WAKE)`.
    pub fn send(&self, cmd: KernelCommand) -> Win32Result<()> {
        {
            let tx = match self.cmd_tx.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            tx.send(cmd).map_err(|_| Win32Error::WinApi {
                context: "KernelHandle::send(channel)",
                source: WinError::new(ERROR_BROKEN_PIPE.to_hresult(), "Win32 内核指令通道已关闭"),
            })?;
        }

        unsafe {
            PostMessageW(
                hwnd_from_id(self.wake_hwnd),
                WM_APP_WAKE,
                WPARAM(0),
                LPARAM(0),
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "PostMessageW(WM_APP_WAKE)",
            source,
        })
    }

    /// Hot-swaps the kernel's immutable [`AppConfig`] snapshot without locking.
    pub fn update_config(&self, cfg: Arc<AppConfig>) -> Win32Result<()> {
        self.send(KernelCommand::UpdateConfig(cfg))
    }

    /// Dispatches an action targeting the active eligible foreground window.
    pub fn act_on_foreground(&self, action: ForegroundAction) -> Win32Result<()> {
        self.send(KernelCommand::ActOnForeground(action))
    }

    /// Dispatches an action targeting a specific window handle.
    pub fn act_on_window(&self, hwnd: HwndId, action: WindowAction) -> Win32Result<()> {
        self.send(KernelCommand::ActOnWindow { hwnd, action })
    }

    /// Dispatches a desktop-wide batch macro command.
    pub fn run_batch_macro(&self, action: BatchMacroAction) -> Win32Result<()> {
        self.send(KernelCommand::RunBatchMacro(action))
    }

    /// Clears Always-on-Top across all currently pinned managed windows.
    pub fn untop_all_windows(&self) -> Win32Result<()> {
        self.send(KernelCommand::UntopAllWindows)
    }

    /// Synchronously restores all managed external windows to baseline and returns the restored count.
    pub fn restore_all_windows(&self) -> Win32Result<usize> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.send(KernelCommand::RestoreAllWindows(Some(tx)))?;
        recv_kernel_reply(&rx, "KernelHandle::restore_all_windows")
    }

    /// Synchronously queries live window and overlay counters from the kernel thread.
    pub fn query_stats(&self) -> Win32Result<KernelStats> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.send(KernelCommand::QueryRuntimeStats(tx))?;
        recv_kernel_reply(&rx, "KernelHandle::query_stats")
    }

    /// Synchronously queries active per-HWND managed state snapshots (registry + overlay state).
    pub fn query_managed_profiles(
        &self,
    ) -> Win32Result<HashMap<HwndId, ManagedWindowProfileSnapshot>> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.send(KernelCommand::QueryManagedProfiles(tx))?;
        recv_kernel_reply(&rx, "KernelHandle::query_managed_profiles")
    }

    /// Suspends or resumes modifier-only wheel-adjust Raw Input detection (used while recording hotkeys).
    pub fn set_modifier_wheel_suspended(&self, suspended: bool) -> Win32Result<()> {
        self.send(KernelCommand::SetModifierWheelSuspended(suspended))
    }

    /// Gracefully restores all managed windows, tears down overlays and hooks, exits `GetMessageW`,
    /// and joins the kernel thread if still owned.
    pub fn shutdown(&self) -> Win32Result<()> {
        let _shutdown_guard = match self.shutdown_lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };

        if self.shutdown_done.load(Ordering::Acquire) {
            self.join_thread_if_present();
            return Ok(());
        }

        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        match self.send(KernelCommand::Shutdown(ack_tx)) {
            Ok(()) => {
                recv_kernel_reply(&ack_rx, "KernelHandle::shutdown")?;
                self.shutdown_done.store(true, Ordering::Release);
                self.join_thread_if_present();
                Ok(())
            }
            Err(err) => {
                if self.shutdown_done.load(Ordering::Acquire) || self.is_thread_finished() {
                    self.shutdown_done.store(true, Ordering::Release);
                    self.join_thread_if_present();
                    Ok(())
                } else {
                    Err(err)
                }
            }
        }
    }

    pub(super) fn is_thread_finished(&self) -> bool {
        let slot = match self.join_handle.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        slot.as_ref().is_none_or(thread::JoinHandle::is_finished)
    }

    pub(super) fn join_thread_if_present(&self) {
        let maybe_handle = {
            let mut slot = match self.join_handle.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            slot.take()
        };

        if let Some(handle) = maybe_handle {
            if handle.thread().id() != thread::current().id() {
                let _ = handle.join();
            }
        }
    }
}

pub(super) fn recv_kernel_reply<T>(rx: &mpsc::Receiver<T>, context: &'static str) -> Win32Result<T> {
    rx.recv_timeout(COMMAND_REPLY_TIMEOUT)
        .map_err(|err| match err {
            mpsc::RecvTimeoutError::Timeout => Win32Error::WinApi {
                context,
                source: WinError::new(
                    ERROR_TIMEOUT.to_hresult(),
                    "等待 Win32 内核线程响应超时（3 秒）",
                ),
            },
            mpsc::RecvTimeoutError::Disconnected => Win32Error::WinApi {
                context,
                source: WinError::new(ERROR_BROKEN_PIPE.to_hresult(), "Win32 内核响应通道已断开"),
            },
        })
}


/// Finds a visible, managed click-through (`WS_EX_TRANSPARENT`) window containing `cursor`,
/// prioritizing effectively topmost windows first so ghost overlays can always be rescued via hotkey.
#[must_use]
pub fn find_click_through_window_at_point(
    registry: &WindowStateRegistry,
    cursor: (i32, i32),
) -> Option<HwndId> {
    if cursor == (i32::MIN, i32::MIN) {
        return None;
    }

    let mut fallback_non_topmost: Option<HwndId> = None;
    for entry in registry.entries() {
        if !entry.click_through
            || !is_valid_window(entry.hwnd)
            || !is_window_visible(entry.hwnd)
            || is_window_minimized(entry.hwnd)
            || is_window_cloaked(entry.hwnd)
        {
            continue;
        }

        let Ok(bounds) = get_extended_frame_bounds(entry.hwnd) else {
            continue;
        };
        if !bounds.contains_point(cursor.0, cursor.1) {
            continue;
        }

        if entry.is_effectively_topmost() {
            return Some(entry.hwnd);
        }
        if fallback_non_topmost.is_none() {
            fallback_non_topmost = Some(entry.hwnd);
        }
    }

    fallback_non_topmost
}
