//! Dedicated Win32 kernel message-pump thread, `HWND_MESSAGE` wakeup channel,
//! lock-free `Arc<AppConfig>` runtime state, app-rule auto-application, and
//! [`OverlayController`] port.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, Once};
use std::thread;
use std::time::{Duration, Instant};

use lumapane_core::{
    AppConfig, BatchMacroAction, CompiledAppRules, CoreError, ForegroundAction, GpuAdapterInfo,
    HwndId, KernelCommand, KernelStats, ManagedWindowProfileSnapshot, NormalizedCropRect,
    OverlayConfigMutation, RecoveryLedgerStore, SavedAppProfile, WindowAction, WindowMatchTarget,
    GLASS_BLUR_MAX_PX, GLASS_BLUR_MIN_PX,
};
use tracing::{debug, info, trace, warn};
use windows::core::{w, Error as WinError, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_BROKEN_PIPE, ERROR_CLASS_ALREADY_EXISTS, ERROR_TIMEOUT, HINSTANCE, HWND,
    LPARAM, LRESULT, POINT, S_FALSE, S_OK, WIN32_ERROR, WPARAM,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetAncestor, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, KillTimer, PostMessageW,
    PostQuitMessage, RegisterClassW, SetTimer, TranslateMessage, EVENT_OBJECT_CREATE,
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW,
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, GA_ROOT,
    HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_TIMER, WNDCLASSW,
};

use crate::dpi::{hwnd_from_id, id_from_hwnd};
use crate::error::{Win32Error, Win32Result};
use crate::hook::{WinEventHookGuard, WinEventNotification};
use crate::hover_timer::{HoverOpacityAnimator, HOVER_ANIM_INTERVAL_MS, HOVER_POLL_INTERVAL_MS};
use crate::registry::{
    alpha_to_percent, percent_to_alpha, reconcile_crash_ledger_on_startup, ManagedWindowEntry,
    WindowStateRegistry,
};
use crate::window::{
    get_extended_frame_bounds, get_window_class_name, get_window_process_info, get_window_title,
    is_eligible_target_window_with_pid_policy, is_shell_or_system_blacklisted_class,
    is_valid_window, is_window_cloaked, is_window_fullscreen, is_window_minimized,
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

static PUMP_CLASS_INIT: Once = Once::new();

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

/// Visual shader filter kind delegated to [`OverlayController`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilterKind {
    /// Smart dark-mode inversion filter with image color preservation.
    Dark,
    /// Semantic 3-layer frosted-glass filter.
    Glass,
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
    /// during the latest periodic tick (e.g. Hover Toolbar sub-panel toggles or blur sliders).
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

    /// Populates overlay-owned per-window state (active Dark/Glass filters, PiP normalized crop)
    /// into `snapshots` so Settings Center can capture the live window configuration in one click.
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

    /// Handles a Dark or Glass shader filter toggle/set action for `_hwnd`.
    fn handle_filter_action(
        &mut self,
        _hwnd: HwndId,
        _kind: FilterKind,
        _mode: ToggleOrSet,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        Ok(())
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

/// Callback invoked when a native overlay control mutates a persisted preference.
pub type OverlayConfigMutationCallback = Arc<dyn Fn(OverlayConfigMutation) + Send + Sync>;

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

const _: fn() = || {
    fn assert_clone_send_sync_static<T: Clone + Send + Sync + 'static>() {}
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

    fn is_thread_finished(&self) -> bool {
        let slot = match self.join_handle.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        slot.as_ref().is_none_or(thread::JoinHandle::is_finished)
    }

    fn join_thread_if_present(&self) {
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

fn recv_kernel_reply<T>(rx: &mpsc::Receiver<T>, context: &'static str) -> Win32Result<T> {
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

struct ComStaGuard {
    active: bool,
}

impl ComStaGuard {
    fn init() -> Win32Result<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self { active: true })
        } else {
            Err(Win32Error::WinApi {
                context: "CoInitializeEx(COINIT_APARTMENTTHREADED)",
                source: WinError::from(hr),
            })
        }
    }
}

impl Drop for ComStaGuard {
    fn drop(&mut self) {
        if self.active {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct MessageWindowGuard {
    hwnd: HWND,
}

impl MessageWindowGuard {
    fn create() -> Win32Result<Self> {
        let module =
            unsafe { GetModuleHandleW(PCWSTR::null()) }.map_err(|source| Win32Error::WinApi {
                context: "GetModuleHandleW",
                source,
            })?;
        let hinstance = HINSTANCE(module.0);

        register_pump_window_class(hinstance)?;

        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("LumaPane.KernelMessagePump"),
                w!("LumaPaneKernelWakePump"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                hinstance,
                None,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "CreateWindowExW(HWND_MESSAGE)",
            source,
        })?;

        Ok(Self { hwnd })
    }

    fn id(&self) -> HwndId {
        id_from_hwnd(self.hwnd)
    }
}

impl Drop for MessageWindowGuard {
    fn drop(&mut self) {
        if !self.hwnd.is_invalid() && !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

fn register_pump_window_class(hinstance: HINSTANCE) -> Win32Result<()> {
    let mut reg_error: Option<Win32Error> = None;

    PUMP_CLASS_INIT.call_once(|| {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(kernel_message_wnd_proc),
            hInstance: hinstance,
            lpszClassName: w!("LumaPane.KernelMessagePump"),
            ..Default::default()
        };

        let atom = unsafe { RegisterClassW(&wc) };
        if atom == 0 {
            let last_err = unsafe { GetLastError() };
            if last_err != ERROR_CLASS_ALREADY_EXISTS && last_err != WIN32_ERROR(0) {
                reg_error = Some(Win32Error::WinApi {
                    context: "RegisterClassW(LumaPane.KernelMessagePump)",
                    source: WinError::from_hresult(last_err.to_hresult()),
                });
            }
        }
    });

    if let Some(err) = reg_error {
        Err(err)
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
enum PendingKernelEvent {
    WakeCommands,
    Timer(usize),
    WinEvent(WinEventNotification),
}

thread_local! {
    static PENDING_EVENTS: RefCell<VecDeque<PendingKernelEvent>> = const { RefCell::new(VecDeque::new()) };
    static KERNEL_RUNTIME: RefCell<Option<KernelRuntime>> = const { RefCell::new(None) };
}

fn push_pending_event(event: PendingKernelEvent) {
    let _ = PENDING_EVENTS.try_with(|queue| {
        if let Ok(mut borrow) = queue.try_borrow_mut() {
            borrow.push_back(event);
        }
    });
}

fn pop_pending_event() -> Option<PendingKernelEvent> {
    PENDING_EVENTS
        .try_with(|queue| queue.try_borrow_mut().ok().and_then(|mut q| q.pop_front()))
        .ok()
        .flatten()
}

fn enqueue_and_drain_kernel_event(event: PendingKernelEvent) {
    push_pending_event(event);
    drain_pending_kernel_events();
}

fn drain_pending_kernel_events() {
    let _ = KERNEL_RUNTIME.try_with(|slot| {
        let Ok(mut borrow) = slot.try_borrow_mut() else {
            return;
        };
        let Some(runtime) = borrow.as_mut() else {
            return;
        };

        while let Some(event) = pop_pending_event() {
            runtime.dispatch_event(event);
            if runtime.shutting_down {
                break;
            }
        }
    });
}

/// FFI `WndProc` for the hidden `HWND_MESSAGE` command-wakeup window.
///
/// Wraps all Rust logic in `catch_unwind` so panics can never unwind into `user32.dll`.
unsafe extern "system" fn kernel_message_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match msg {
        WM_APP_WAKE => {
            enqueue_and_drain_kernel_event(PendingKernelEvent::WakeCommands);
            LRESULT(0)
        }
        WM_TIMER => {
            enqueue_and_drain_kernel_event(PendingKernelEvent::Timer(wparam.0));
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }));

    result.unwrap_or(LRESULT(0))
}

fn run_kernel_thread<F, O>(
    options: KernelSpawnOptions,
    overlay_factory: F,
    cmd_rx: mpsc::Receiver<KernelCommand>,
    startup_tx: mpsc::SyncSender<Win32Result<(HwndId, Option<GpuAdapterInfo>)>>,
) where
    F: FnOnce(&AppConfig) -> Win32Result<O>,
    O: OverlayController,
{
    let init_res = (|| -> Win32Result<(
        ComStaGuard,
        MessageWindowGuard,
        WinEventHookGuard,
        Option<GpuAdapterInfo>,
    )> {
        let com_guard = ComStaGuard::init()?;

        if options.reconcile_crash_ledger {
            let recovered = reconcile_crash_ledger_on_startup(&options.ledger_store)?;
            if recovered > 0 {
                info!(
                    module = MODULE_NAME,
                    action = "startup_crash_reconcile",
                    recovered_count = recovered,
                    "Recovered external windows from pre-crash ledger on kernel startup"
                );
            }
        }

        let registry = WindowStateRegistry::new(options.ledger_store)?;
        let compiled_rules = CompiledAppRules::compile(&options.initial_config.app_rules)?;
        let hover_animator = HoverOpacityAnimator::new();
        let overlay = overlay_factory(&options.initial_config)?;
        let gpu_info = overlay.query_gpu_adapter();

        let window_guard = MessageWindowGuard::create()?;
        let wake_hwnd = window_guard.id();

        let mut runtime = KernelRuntime {
            wake_hwnd,
            excluded_pid: options.excluded_pid,
            config: options.initial_config,
            compiled_rules,
            registry,
            hover_animator,
            overlay: Box::new(overlay),
            on_overlay_config_mutation: options.on_overlay_config_mutation,
            cmd_rx,
            start_instant: Instant::now(),
            hover_poll_timer_active: false,
            hover_anim_timer_active: false,
            ui_periodic_timer_active: false,
            ui_periodic_interval_ms: 0,
            pending_profile_hwnds: HashMap::new(),
            auto_applied_hwnds: HashSet::new(),
            shutting_down: false,
            shutdown_cleaned_up: false,
            shutdown_acks: Vec::new(),
        };
        runtime.sync_timers();

        KERNEL_RUNTIME.with(|slot| {
            *slot.borrow_mut() = Some(runtime);
        });

        let skip_own_process = options.excluded_pid.is_some();
        let hook_guard = match WinEventHookGuard::install(skip_own_process, |notification| {
            enqueue_and_drain_kernel_event(PendingKernelEvent::WinEvent(notification));
        }) {
            Ok(guard) => guard,
            Err(err) => {
                KERNEL_RUNTIME.with(|slot| {
                    if let Some(mut rt) = slot.borrow_mut().take() {
                        rt.perform_shutdown_cleanup();
                    }
                });
                return Err(err);
            }
        };

        Ok((com_guard, window_guard, hook_guard, gpu_info))
    })();

    let (com_guard, window_guard, hook_guard, gpu_info) = match init_res {
        Ok(components) => components,
        Err(err) => {
            let _ = startup_tx.send(Err(err));
            return;
        }
    };

    let wake_hwnd = window_guard.id();
    if startup_tx.send(Ok((wake_hwnd, gpu_info))).is_err() {
        drop(hook_guard);
        KERNEL_RUNTIME.with(|slot| {
            if let Some(mut rt) = slot.borrow_mut().take() {
                rt.perform_shutdown_cleanup();
            }
        });
        drop(window_guard);
        drop(com_guard);
        return;
    }

    enqueue_and_drain_kernel_event(PendingKernelEvent::WakeCommands);

    loop {
        let mut msg = MSG::default();
        let ret = unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) };
        if ret.0 == 0 {
            break;
        }
        if ret.0 == -1 {
            let err = WinError::from_win32();
            warn!(
                module = MODULE_NAME,
                action = "get_message_error",
                error = %err,
                "GetMessageW returned -1; terminating Win32 kernel loop"
            );
            break;
        }

        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        drain_pending_kernel_events();
    }

    drop(hook_guard);

    let shutdown_acks = KERNEL_RUNTIME.with(|slot| {
        let mut borrow = slot.borrow_mut();
        if let Some(mut rt) = borrow.take() {
            rt.perform_shutdown_cleanup();
            while let Ok(trailing_cmd) = rt.cmd_rx.try_recv() {
                if let KernelCommand::Shutdown(extra_ack) = trailing_cmd {
                    rt.shutdown_acks.push(extra_ack);
                }
            }
            std::mem::take(&mut rt.shutdown_acks)
        } else {
            Vec::new()
        }
    });

    PENDING_EVENTS.with(|queue| {
        queue.borrow_mut().clear();
    });

    drop(window_guard);
    drop(com_guard);

    for ack_tx in shutdown_acks {
        let _ = ack_tx.send(());
    }
}

struct KernelRuntime {
    wake_hwnd: HwndId,
    excluded_pid: Option<u32>,
    config: Arc<AppConfig>,
    compiled_rules: CompiledAppRules,
    registry: WindowStateRegistry,
    hover_animator: HoverOpacityAnimator,
    overlay: Box<dyn OverlayController>,
    on_overlay_config_mutation: Option<OverlayConfigMutationCallback>,
    cmd_rx: mpsc::Receiver<KernelCommand>,
    start_instant: Instant,
    hover_poll_timer_active: bool,
    hover_anim_timer_active: bool,
    ui_periodic_timer_active: bool,
    ui_periodic_interval_ms: u32,
    pending_profile_hwnds: HashMap<HwndId, u64>,
    auto_applied_hwnds: HashSet<HwndId>,
    shutting_down: bool,
    shutdown_cleaned_up: bool,
    shutdown_acks: Vec<mpsc::SyncSender<()>>,
}

impl KernelRuntime {
    fn monotonic_ms(&self) -> u64 {
        u64::try_from(self.start_instant.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn dispatch_event(&mut self, event: PendingKernelEvent) {
        if self.shutting_down {
            return;
        }

        match event {
            PendingKernelEvent::WakeCommands => self.drain_commands(),
            PendingKernelEvent::Timer(timer_id) => self.handle_timer(timer_id),
            PendingKernelEvent::WinEvent(notification) => self.handle_win_event(notification),
        }
    }

    fn drain_commands(&mut self) {
        while !self.shutting_down {
            let Ok(cmd) = self.cmd_rx.try_recv() else {
                break;
            };
            self.handle_command(cmd);
        }
    }

    fn handle_command(&mut self, cmd: KernelCommand) {
        match cmd {
            KernelCommand::UpdateConfig(new_cfg) => self.handle_update_config(new_cfg),
            KernelCommand::ActOnForeground(fg_action) => self.handle_act_on_foreground(fg_action),
            KernelCommand::ActOnWindow { hwnd, action } => self.handle_act_on_window(hwnd, action),
            KernelCommand::RunBatchMacro(batch_action) => self.handle_batch_macro(batch_action),
            KernelCommand::UntopAllWindows => self.handle_untop_all_windows(),
            KernelCommand::RestoreAllWindows(reply_tx) => {
                let restored = self.handle_restore_all_windows();
                if let Some(tx) = reply_tx {
                    let _ = tx.send(restored);
                }
            }
            KernelCommand::QueryRuntimeStats(reply_tx) => {
                let mut stats = self.registry.stats();
                self.overlay.fill_overlay_stats(&mut stats);
                let _ = reply_tx.send(stats);
            }
            KernelCommand::QueryManagedProfiles(reply_tx) => {
                let mut snapshots: HashMap<HwndId, ManagedWindowProfileSnapshot> = HashMap::new();
                for entry in self.registry.entries() {
                    let opacity_percent = if entry.opacity_enabled && entry.target_alpha < 255 {
                        Some(alpha_to_percent(entry.target_alpha))
                    } else {
                        None
                    };
                    snapshots.insert(
                        entry.hwnd,
                        ManagedWindowProfileSnapshot {
                            topmost: entry.topmost_enabled,
                            opacity_percent,
                            click_through: entry.click_through,
                            dark_mode: false,
                            glass_mode: false,
                            pip_crop_norm: None,
                        },
                    );
                }
                self.overlay.fill_managed_profile_snapshots(&mut snapshots);
                snapshots.retain(|_, snap| {
                    snap.topmost
                        || snap.opacity_percent.is_some()
                        || snap.click_through
                        || snap.dark_mode
                        || snap.glass_mode
                        || snap.pip_crop_norm.is_some()
                });
                let _ = reply_tx.send(snapshots);
            }
            KernelCommand::Shutdown(ack_tx) => {
                self.shutting_down = true;
                self.shutdown_acks.push(ack_tx);
                self.perform_shutdown_cleanup();
                unsafe {
                    PostQuitMessage(0);
                }
            }
        }
    }

    fn perform_shutdown_cleanup(&mut self) {
        if self.shutdown_cleaned_up {
            return;
        }
        self.shutdown_cleaned_up = true;
        self.shutting_down = true;

        self.kill_all_timers();
        self.pending_profile_hwnds.clear();
        self.auto_applied_hwnds.clear();
        self.overlay.shutdown_all(&mut self.registry);
        self.hover_animator
            .reset_all_hover_restores(&mut self.registry);
        let _ = self.registry.restore_all_windows();
    }

    fn handle_update_config(&mut self, new_cfg: Arc<AppConfig>) {
        match CompiledAppRules::compile(&new_cfg.app_rules) {
            Ok(compiled) => {
                self.compiled_rules = compiled;
            }
            Err(err) => {
                warn!(
                    module = MODULE_NAME,
                    action = "update_config_compile_rules",
                    error = %err,
                    "Failed to compile updated app rules; keeping previous rule engine"
                );
            }
        }

        if !new_cfg.opacity.restore_on_mouse_hover && self.config.opacity.restore_on_mouse_hover {
            self.hover_animator
                .reset_all_hover_restores(&mut self.registry);
        }

        let topmost_hwnds: Vec<HwndId> = self
            .registry
            .entries()
            .filter(|entry| entry.topmost_enabled)
            .map(|entry| entry.hwnd)
            .collect();

        for hwnd in topmost_hwnds {
            if !is_valid_window(hwnd) {
                self.handle_window_destroyed(hwnd);
                continue;
            }
            let _ = self
                .registry
                .on_window_maximize_check(hwnd, new_cfg.topmost.pause_when_maximized);
            let visible = self.should_show_topmost_border(hwnd, &new_cfg);
            self.overlay.sync_topmost_border(hwnd, visible, &new_cfg);
        }

        self.config = new_cfg;
        self.overlay
            .on_config_updated(&self.config, &mut self.registry);
        self.sync_timers();
    }

    fn handle_act_on_foreground(&mut self, fg_action: ForegroundAction) {
        let cursor = query_cursor_pos().unwrap_or((i32::MIN, i32::MIN));

        // Clicking a ghost (WS_EX_TRANSPARENT) window cannot focus it, so pressing the
        // ToggleClickThrough hotkey while hovering a managed click-through window rescues it
        // directly instead of applying click-through to whatever window sits behind it.
        if fg_action == ForegroundAction::ToggleClickThrough {
            if let Some(ghost_hwnd) = find_click_through_window_at_point(&self.registry, cursor) {
                debug!(
                    module = MODULE_NAME,
                    action = "rescue_click_through_under_cursor",
                    hwnd = ghost_hwnd.as_i64(),
                    "Rescuing managed click-through window directly beneath cursor"
                );
                self.handle_act_on_window(ghost_hwnd, WindowAction::ToggleClickThrough);
                return;
            }
        }

        if let Some(override_hwnd) = self
            .overlay
            .resolve_hotkey_target_override(fg_action, cursor)
        {
            debug!(
                module = MODULE_NAME,
                action = "dispatch_hotkey_target_override",
                hwnd = override_hwnd.as_i64(),
                ?fg_action,
                "Resolved smart overlay hotkey target override instead of foreground window"
            );
            let win_action = map_foreground_to_window_action(fg_action);
            self.handle_act_on_window(override_hwnd, win_action);
            return;
        }

        let raw_fg = unsafe { GetForegroundWindow() };
        if raw_fg.0.is_null() {
            return;
        }
        let fg_hwnd = id_from_hwnd(raw_fg);
        if fg_hwnd == self.wake_hwnd {
            return;
        }

        let already_managed = self.registry.entry(fg_hwnd).is_some();
        if !already_managed && !self.is_window_allowed_by_rules(fg_hwnd) {
            debug!(
                module = MODULE_NAME,
                action = "skip_foreground_action_disallowed",
                hwnd = fg_hwnd.as_i64(),
                ?fg_action,
                "Skipped foreground action on ineligible or rule-excluded window"
            );
            return;
        }

        let fullscreen_paused =
            self.config.general.pause_in_fullscreen && is_window_fullscreen(fg_hwnd);
        if fullscreen_paused && fg_action != ForegroundAction::ToggleTopmost && !already_managed {
            debug!(
                module = MODULE_NAME,
                action = "skip_foreground_action_fullscreen",
                hwnd = fg_hwnd.as_i64(),
                ?fg_action,
                "Skipped non-topmost foreground action while fullscreen pause is active"
            );
            return;
        }

        let win_action = map_foreground_to_window_action(fg_action);
        self.handle_act_on_window(fg_hwnd, win_action);
    }

    fn handle_act_on_window(&mut self, hwnd: HwndId, action: WindowAction) {
        if hwnd.raw() == 0 || hwnd == self.wake_hwnd {
            return;
        }

        if !is_valid_window(hwnd) {
            self.handle_window_destroyed(hwnd);
            return;
        }

        let already_managed = self.registry.entry(hwnd).is_some();
        if !already_managed && !self.is_window_allowed_by_rules(hwnd) {
            debug!(
                module = MODULE_NAME,
                action = "skip_window_action_disallowed",
                hwnd = hwnd.as_i64(),
                ?action,
                "Skipped window action on ineligible or blacklisted target window"
            );
            return;
        }

        if let Err(err) = self.execute_window_action(hwnd, action) {
            warn!(
                module = MODULE_NAME,
                action = "execute_window_action",
                hwnd = hwnd.as_i64(),
                ?action,
                error = %err,
                "Failed to execute window action on external HWND"
            );
        }

        self.sync_timers();
    }

    fn execute_window_action(&mut self, hwnd: HwndId, action: WindowAction) -> Win32Result<()> {
        match action {
            WindowAction::ToggleTopmost => {
                let effective = self
                    .registry
                    .toggle_topmost(hwnd, self.config.topmost.pause_when_maximized)?;
                let visible = effective && self.should_show_topmost_border(hwnd, &self.config);
                self.overlay
                    .sync_topmost_border(hwnd, visible, &self.config);
            }
            WindowAction::SetTopmost(enabled) => {
                let effective = self.registry.set_topmost(
                    hwnd,
                    enabled,
                    self.config.topmost.pause_when_maximized,
                )?;
                let visible = effective && self.should_show_topmost_border(hwnd, &self.config);
                self.overlay
                    .sync_topmost_border(hwnd, visible, &self.config);
            }
            WindowAction::ToggleOpacityPreset => {
                self.registry
                    .toggle_opacity_preset(hwnd, self.config.opacity.default_opacity_percent)?;
            }
            WindowAction::SetOpacityAlpha(alpha) => {
                self.registry.set_opacity_alpha(hwnd, alpha)?;
            }
            WindowAction::ToggleClickThrough => {
                self.registry.toggle_click_through(hwnd)?;
            }
            WindowAction::SetClickThrough(enabled) => {
                self.registry.set_click_through(hwnd, enabled)?;
            }
            WindowAction::TogglePip => {
                self.overlay.handle_pip_action(
                    hwnd,
                    PipOverlayAction::Toggle { crop: None },
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::TogglePipInteract => {
                self.overlay.handle_pip_action(
                    hwnd,
                    PipOverlayAction::ToggleInteract,
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::StartPipCrop => {
                self.overlay.handle_pip_action(
                    hwnd,
                    PipOverlayAction::StartCrop,
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::ToggleDark => {
                self.overlay.handle_filter_action(
                    hwnd,
                    FilterKind::Dark,
                    ToggleOrSet::Toggle,
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::SetDark(enabled) => {
                self.overlay.handle_filter_action(
                    hwnd,
                    FilterKind::Dark,
                    ToggleOrSet::Set(enabled),
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::ToggleGlass => {
                self.overlay.handle_filter_action(
                    hwnd,
                    FilterKind::Glass,
                    ToggleOrSet::Toggle,
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::SetGlass(enabled) => {
                self.overlay.handle_filter_action(
                    hwnd,
                    FilterKind::Glass,
                    ToggleOrSet::Set(enabled),
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::ToggleAnchor => {
                self.overlay
                    .handle_anchor_toggle(hwnd, &self.config, &mut self.registry)?;
            }
            WindowAction::Restore => {
                self.overlay.sync_topmost_border(hwnd, false, &self.config);
                let _ = self.overlay.handle_pip_action(
                    hwnd,
                    PipOverlayAction::Exit,
                    &self.config,
                    &mut self.registry,
                );
                let _ = self.overlay.handle_filter_action(
                    hwnd,
                    FilterKind::Dark,
                    ToggleOrSet::Set(false),
                    &self.config,
                    &mut self.registry,
                );
                let _ = self.overlay.handle_filter_action(
                    hwnd,
                    FilterKind::Glass,
                    ToggleOrSet::Set(false),
                    &self.config,
                    &mut self.registry,
                );
                if self.registry.is_manual_anchor(hwnd) {
                    let _ =
                        self.overlay
                            .handle_anchor_toggle(hwnd, &self.config, &mut self.registry);
                }
                self.registry.restore_window(hwnd)?;
            }
        }

        Ok(())
    }

    fn handle_untop_all_windows(&mut self) {
        let affected = self.registry.untop_all_windows();
        for hwnd in affected {
            self.overlay.sync_topmost_border(hwnd, false, &self.config);
        }
        self.sync_timers();
    }

    fn handle_batch_macro(&mut self, batch_action: BatchMacroAction) {
        if batch_action == BatchMacroAction::UntopAll {
            self.handle_untop_all_windows();
        }
        if let Err(err) =
            self.overlay
                .handle_batch_macro(batch_action, &self.config, &mut self.registry)
        {
            warn!(
                module = MODULE_NAME,
                action = "handle_batch_macro",
                ?batch_action,
                error = %err,
                "Overlay batch macro execution returned error"
            );
        }
        self.sync_timers();
    }

    fn handle_restore_all_windows(&mut self) -> usize {
        self.pending_profile_hwnds.clear();
        self.overlay.shutdown_all(&mut self.registry);
        self.hover_animator
            .reset_all_hover_restores(&mut self.registry);
        let restored = self.registry.restore_all_windows();
        self.sync_timers();
        restored
    }

    fn handle_timer(&mut self, timer_id: usize) {
        let now_ms = self.monotonic_ms();
        match timer_id {
            TIMER_ID_HOVER_POLL => {
                let suppressed = self.overlay.opacity_hover_suppressed_hwnd();
                self.hover_animator.poll_with_suppression(
                    now_ms,
                    self.config.opacity.hover_fade_duration_ms,
                    suppressed,
                    &mut self.registry,
                );
                self.sync_timers();
            }
            TIMER_ID_HOVER_ANIM => {
                self.hover_animator
                    .tick_animations(now_ms, &mut self.registry);
                self.sync_timers();
            }
            TIMER_ID_UI_PERIODIC => {
                self.apply_due_saved_profiles(now_ms);

                if self
                    .overlay
                    .needs_periodic_ui_tick(&self.config, &self.registry)
                {
                    let actions =
                        self.overlay
                            .on_periodic_ui_tick(now_ms, &self.config, &mut self.registry);
                    let config_mutations = self.overlay.drain_config_mutations();
                    if !config_mutations.is_empty() {
                        let mut updated = (*self.config).clone();
                        for mutation in &config_mutations {
                            match *mutation {
                                OverlayConfigMutation::SetPipHideOriginal(hide) => {
                                    updated.pip.hide_original_window = hide;
                                }
                                OverlayConfigMutation::SetGlassBlurRadius(radius) => {
                                    updated.filters.glass_blur_radius = if radius.is_finite() {
                                        radius.clamp(GLASS_BLUR_MIN_PX, GLASS_BLUR_MAX_PX)
                                    } else {
                                        18.0
                                    };
                                }
                            }
                        }
                        self.config = Arc::new(updated);
                        if let Some(ref callback) = self.on_overlay_config_mutation {
                            for mutation in config_mutations {
                                callback(mutation);
                            }
                        }
                    }
                    for (hwnd, action) in actions {
                        self.handle_act_on_window(hwnd, action);
                    }
                }

                self.sync_timers();
            }
            _ => {}
        }
    }

    fn handle_win_event(&mut self, notification: WinEventNotification) {
        let hwnd = notification.hwnd;
        if hwnd.raw() == 0 || hwnd == self.wake_hwnd {
            return;
        }

        match notification.event {
            EVENT_SYSTEM_FOREGROUND => {
                let fullscreen_active =
                    self.config.general.pause_in_fullscreen && is_window_fullscreen(hwnd);
                let fg_hwnd = if self.is_window_allowed_by_rules(hwnd) {
                    Some(hwnd)
                } else {
                    None
                };
                self.overlay.on_foreground_changed(
                    fg_hwnd,
                    fullscreen_active,
                    &self.config,
                    &mut self.registry,
                );
                self.sync_timers();
            }
            EVENT_OBJECT_LOCATIONCHANGE => {
                let is_managed = self.registry.entry(hwnd).is_some();
                if is_managed {
                    if let Ok(Some(_)) = self
                        .registry
                        .on_window_maximize_check(hwnd, self.config.topmost.pause_when_maximized)
                    {
                        let visible = self.should_show_topmost_border(hwnd, &self.config);
                        self.overlay
                            .sync_topmost_border(hwnd, visible, &self.config);
                    }
                    self.overlay
                        .on_window_location_changed(hwnd, &self.config, &mut self.registry);
                } else if self.is_window_allowed_by_rules(hwnd) {
                    self.overlay
                        .on_window_location_changed(hwnd, &self.config, &mut self.registry);
                }
            }
            EVENT_SYSTEM_MINIMIZESTART | EVENT_SYSTEM_MINIMIZEEND => {
                self.sync_managed_visibility_and_notify(hwnd);
                self.sync_timers();
            }
            EVENT_OBJECT_HIDE => {
                self.pending_profile_hwnds.remove(&hwnd);
                self.sync_managed_visibility_and_notify(hwnd);
                self.sync_timers();
            }
            EVENT_OBJECT_SHOW => {
                self.sync_managed_visibility_and_notify(hwnd);
                self.try_schedule_saved_profile(hwnd);
                self.sync_timers();
            }
            EVENT_OBJECT_CREATE => {
                if is_window_visible(hwnd) {
                    self.try_schedule_saved_profile(hwnd);
                    self.sync_timers();
                }
            }
            EVENT_OBJECT_DESTROY => {
                self.handle_window_destroyed(hwnd);
            }
            _ => {
                trace!(
                    module = MODULE_NAME,
                    action = "unhandled_win_event",
                    event = notification.event,
                    hwnd = hwnd.as_i64()
                );
            }
        }
    }

    fn sync_managed_visibility_and_notify(&mut self, hwnd: HwndId) {
        if self.registry.entry(hwnd).is_some() {
            let _ = self
                .registry
                .on_window_maximize_check(hwnd, self.config.topmost.pause_when_maximized);
            if self
                .registry
                .entry(hwnd)
                .is_some_and(|entry| entry.topmost_enabled)
            {
                let visible = self.should_show_topmost_border(hwnd, &self.config);
                self.overlay
                    .sync_topmost_border(hwnd, visible, &self.config);
            }
            self.overlay.on_window_visibility_or_minimize_changed(
                hwnd,
                &self.config,
                &mut self.registry,
            );
        } else if self.is_non_excluded_root_window(hwnd) {
            self.overlay.on_window_visibility_or_minimize_changed(
                hwnd,
                &self.config,
                &mut self.registry,
            );
        }
    }

    fn handle_window_destroyed(&mut self, hwnd: HwndId) {
        self.pending_profile_hwnds.remove(&hwnd);
        self.auto_applied_hwnds.remove(&hwnd);
        let removed = self.registry.on_window_destroyed(hwnd);
        self.overlay
            .on_window_destroyed(hwnd, &self.config, &mut self.registry);
        if removed {
            self.sync_timers();
        }
    }

    fn try_schedule_saved_profile(&mut self, hwnd: HwndId) {
        if self.auto_applied_hwnds.contains(&hwnd) || self.pending_profile_hwnds.contains_key(&hwnd)
        {
            return;
        }

        if self.find_matching_saved_profile(hwnd).is_some() {
            let due_ms = self
                .monotonic_ms()
                .saturating_add(SAVED_PROFILE_APPLY_DELAY_MS);
            self.pending_profile_hwnds.insert(hwnd, due_ms);
            debug!(
                module = MODULE_NAME,
                action = "schedule_saved_profile",
                hwnd = hwnd.as_i64(),
                due_ms,
                "Scheduled delayed SavedAppProfile application for newly shown window"
            );
        }
    }

    fn apply_due_saved_profiles(&mut self, now_ms: u64) {
        if self.pending_profile_hwnds.is_empty() {
            return;
        }

        let due_hwnds: Vec<HwndId> = self
            .pending_profile_hwnds
            .iter()
            .filter_map(|(&hwnd, &due_ms)| (now_ms >= due_ms).then_some(hwnd))
            .collect();

        for hwnd in due_hwnds {
            self.pending_profile_hwnds.remove(&hwnd);
            if self.auto_applied_hwnds.contains(&hwnd) {
                continue;
            }
            if !self.is_window_allowed_by_rules(hwnd) {
                continue;
            }

            let Some(profile) = self.find_matching_saved_profile(hwnd) else {
                continue;
            };

            self.auto_applied_hwnds.insert(hwnd);
            self.apply_saved_profile_to_window(hwnd, &profile);
        }
    }

    fn apply_saved_profile_to_window(&mut self, hwnd: HwndId, profile: &SavedAppProfile) {
        if let Some(topmost) = profile.topmost {
            if let Err(err) = self.execute_window_action(hwnd, WindowAction::SetTopmost(topmost)) {
                warn!(
                    module = MODULE_NAME,
                    action = "auto_apply_topmost",
                    hwnd = hwnd.as_i64(),
                    profile_id = %profile.id,
                    error = %err,
                    "Failed to auto-apply SavedAppProfile topmost setting"
                );
            }
        }

        if let Some(opacity_pct) = profile.opacity_percent {
            let alpha = percent_to_alpha(opacity_pct);
            if let Err(err) = self.execute_window_action(hwnd, WindowAction::SetOpacityAlpha(alpha))
            {
                warn!(
                    module = MODULE_NAME,
                    action = "auto_apply_opacity",
                    hwnd = hwnd.as_i64(),
                    profile_id = %profile.id,
                    error = %err,
                    "Failed to auto-apply SavedAppProfile opacity setting"
                );
            }
        }

        if let Some(click_through) = profile.click_through {
            if let Err(err) =
                self.execute_window_action(hwnd, WindowAction::SetClickThrough(click_through))
            {
                warn!(
                    module = MODULE_NAME,
                    action = "auto_apply_click_through",
                    hwnd = hwnd.as_i64(),
                    profile_id = %profile.id,
                    error = %err,
                    "Failed to auto-apply SavedAppProfile click-through setting"
                );
            }
        }

        if let Some(dark_mode) = profile.dark_mode {
            if let Err(err) = self.execute_window_action(hwnd, WindowAction::SetDark(dark_mode)) {
                warn!(
                    module = MODULE_NAME,
                    action = "auto_apply_dark_mode",
                    hwnd = hwnd.as_i64(),
                    profile_id = %profile.id,
                    error = %err,
                    "Failed to auto-apply SavedAppProfile dark mode setting"
                );
            }
        }

        if let Some(glass_mode) = profile.glass_mode {
            if let Err(err) = self.execute_window_action(hwnd, WindowAction::SetGlass(glass_mode)) {
                warn!(
                    module = MODULE_NAME,
                    action = "auto_apply_glass_mode",
                    hwnd = hwnd.as_i64(),
                    profile_id = %profile.id,
                    error = %err,
                    "Failed to auto-apply SavedAppProfile glass mode setting"
                );
            }
        }

        if let Some(crop) = profile.pip_crop_norm.clone() {
            if let Err(err) = self.overlay.handle_pip_action(
                hwnd,
                PipOverlayAction::Toggle { crop: Some(crop) },
                &self.config,
                &mut self.registry,
            ) {
                warn!(
                    module = MODULE_NAME,
                    action = "auto_apply_pip",
                    hwnd = hwnd.as_i64(),
                    profile_id = %profile.id,
                    error = %err,
                    "Failed to auto-apply SavedAppProfile PiP crop setting"
                );
            }
        }

        info!(
            module = MODULE_NAME,
            action = "applied_saved_app_profile",
            hwnd = hwnd.as_i64(),
            profile_id = %profile.id,
            exe_name = %profile.exe_name,
            "Automatically applied matched SavedAppProfile to newly shown window"
        );
    }

    fn find_matching_saved_profile(&self, hwnd: HwndId) -> Option<SavedAppProfile> {
        if !is_eligible_target_window_with_pid_policy(hwnd, self.excluded_pid) {
            return None;
        }

        let proc_info = get_window_process_info(hwnd)?;
        if !self.compiled_rules.is_process_allowed(&proc_info.exe_name) {
            return None;
        }

        let class_name = get_window_class_name(hwnd);
        let title = get_window_title(hwnd);
        let target = WindowMatchTarget {
            exe_name: &proc_info.exe_name,
            class_name: &class_name,
            title: &title,
        };

        self.compiled_rules.match_saved_profile(&target).cloned()
    }

    fn is_window_allowed_by_rules(&self, hwnd: HwndId) -> bool {
        if !is_eligible_target_window_with_pid_policy(hwnd, self.excluded_pid) {
            return false;
        }

        let Some(proc_info) = get_window_process_info(hwnd) else {
            return false;
        };

        self.compiled_rules.is_process_allowed(&proc_info.exe_name)
    }

    fn is_non_excluded_root_window(&self, hwnd: HwndId) -> bool {
        if !is_valid_window(hwnd) {
            return false;
        }

        let raw = hwnd_from_id(hwnd);
        if let Some(excluded) = self.excluded_pid {
            let mut pid: u32 = 0;
            unsafe {
                GetWindowThreadProcessId(raw, Some(&mut pid));
            }
            if pid == 0 || pid == excluded {
                return false;
            }
        }

        if unsafe { GetAncestor(raw, GA_ROOT) } != raw {
            return false;
        }

        let class_name = get_window_class_name(hwnd);
        !class_name.is_empty() && !is_shell_or_system_blacklisted_class(&class_name)
    }

    fn should_show_topmost_border(&self, hwnd: HwndId, cfg: &AppConfig) -> bool {
        cfg.topmost.border_enabled
            && self
                .registry
                .entry(hwnd)
                .is_some_and(ManagedWindowEntry::is_effectively_topmost)
            && is_window_visible(hwnd)
            && !is_window_minimized(hwnd)
            && !is_window_cloaked(hwnd)
    }

    fn sync_timers(&mut self) {
        if self.shutting_down {
            self.kill_all_timers();
            return;
        }

        let raw_wake = hwnd_from_id(self.wake_hwnd);

        let want_hover_poll = HoverOpacityAnimator::needs_polling_timer(
            &self.registry,
            self.config.opacity.restore_on_mouse_hover,
        );
        let want_hover_anim = self.hover_animator.has_active_animations();
        let want_ui_periodic = !self.pending_profile_hwnds.is_empty()
            || self
                .overlay
                .needs_periodic_ui_tick(&self.config, &self.registry);
        let desired_ui_interval = if want_ui_periodic && self.overlay.needs_high_freq_ui_tick() {
            UI_HIGH_FREQ_INTERVAL_MS
        } else {
            UI_PERIODIC_INTERVAL_MS
        };

        set_win32_timer_state(
            raw_wake,
            TIMER_ID_HOVER_POLL,
            HOVER_POLL_INTERVAL_MS,
            &mut self.hover_poll_timer_active,
            want_hover_poll,
        );
        set_win32_timer_state(
            raw_wake,
            TIMER_ID_HOVER_ANIM,
            HOVER_ANIM_INTERVAL_MS,
            &mut self.hover_anim_timer_active,
            want_hover_anim,
        );
        if want_ui_periodic {
            if !self.ui_periodic_timer_active || self.ui_periodic_interval_ms != desired_ui_interval
            {
                let res = unsafe { SetTimer(raw_wake, TIMER_ID_UI_PERIODIC, desired_ui_interval, None) };
                if res != 0 {
                    self.ui_periodic_timer_active = true;
                    self.ui_periodic_interval_ms = desired_ui_interval;
                } else {
                    let err = WinError::from_win32();
                    warn!(
                        module = MODULE_NAME,
                        action = "set_timer_failed",
                        timer_id = TIMER_ID_UI_PERIODIC,
                        interval_ms = desired_ui_interval,
                        error = %err,
                        "Failed to start or adjust Win32 UI periodic timer"
                    );
                }
            }
        } else if self.ui_periodic_timer_active {
            let _ = unsafe { KillTimer(raw_wake, TIMER_ID_UI_PERIODIC) };
            self.ui_periodic_timer_active = false;
            self.ui_periodic_interval_ms = 0;
        }
    }

    fn kill_all_timers(&mut self) {
        let raw_wake = hwnd_from_id(self.wake_hwnd);
        set_win32_timer_state(
            raw_wake,
            TIMER_ID_HOVER_POLL,
            HOVER_POLL_INTERVAL_MS,
            &mut self.hover_poll_timer_active,
            false,
        );
        set_win32_timer_state(
            raw_wake,
            TIMER_ID_HOVER_ANIM,
            HOVER_ANIM_INTERVAL_MS,
            &mut self.hover_anim_timer_active,
            false,
        );
        if self.ui_periodic_timer_active {
            let _ = unsafe { KillTimer(raw_wake, TIMER_ID_UI_PERIODIC) };
            self.ui_periodic_timer_active = false;
            self.ui_periodic_interval_ms = 0;
        }
    }
}

fn set_win32_timer_state(
    hwnd: HWND,
    timer_id: usize,
    interval_ms: u32,
    currently_active: &mut bool,
    should_be_active: bool,
) {
    if should_be_active && !*currently_active {
        let res = unsafe { SetTimer(hwnd, timer_id, interval_ms, None) };
        if res != 0 {
            *currently_active = true;
        } else {
            let err = WinError::from_win32();
            warn!(
                module = MODULE_NAME,
                action = "set_timer_failed",
                timer_id,
                interval_ms,
                error = %err,
                "Failed to arm on-demand Win32 kernel timer"
            );
        }
    } else if !should_be_active && *currently_active {
        unsafe {
            let _ = KillTimer(hwnd, timer_id);
        }
        *currently_active = false;
    }
}

const fn map_foreground_to_window_action(fg_action: ForegroundAction) -> WindowAction {
    match fg_action {
        ForegroundAction::ToggleTopmost => WindowAction::ToggleTopmost,
        ForegroundAction::ToggleOpacityPreset => WindowAction::ToggleOpacityPreset,
        ForegroundAction::SetOpacityAlpha(alpha) => WindowAction::SetOpacityAlpha(alpha),
        ForegroundAction::ToggleClickThrough => WindowAction::ToggleClickThrough,
        ForegroundAction::TogglePip => WindowAction::TogglePip,
        ForegroundAction::TogglePipInteract => WindowAction::TogglePipInteract,
        ForegroundAction::StartPipCrop => WindowAction::StartPipCrop,
        ForegroundAction::ToggleDark => WindowAction::ToggleDark,
        ForegroundAction::ToggleGlass => WindowAction::ToggleGlass,
        ForegroundAction::ToggleAnchor => WindowAction::ToggleAnchor,
    }
}

fn query_cursor_pos() -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
        Some((pt.x, pt.y))
    } else {
        None
    }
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
