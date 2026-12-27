//! Full sequential real-desktop E2E verification suite for LumaPane (`--test-threads=1`).
//!
//! Exercises real `lumapane.exe`, `lumapane_test_target.exe`, and system `notepad.exe` across
//! all 10 native desktop interaction scenarios (including `Auto-Move` whitespace avoidance),
//! saving PNG visual evidence to `.tmp/e2e/screenshots/` and guaranteeing zero residual
//! windows or processes via RAII guards.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::thread;
use std::time::Duration;

use lumapane_core::{
    atomic_write_json, AnchorDockPreference, AnchorMouseAction, AppConfig, BatchMacroAction,
    GpuAdapterInfo, HwndId, KernelStats, NormalizedCropRect, RecoveryLedgerStore, RectI32,
    SavedAppProfile, SpotlightShape, ToolbarButtonId, ToolbarTriggerMode, WindowAction,
    WindowFilterToggleKind, WindowShaderEffects,
};
use lumapane_e2e::{
    activate_window_foreground, capture_and_save_desktop_png, client_point_to_screen,
    client_rect_to_screen, ensure_e2e_root_and_screenshots_dir, ensure_per_monitor_v2_dpi,
    find_settings_window_for_daemon, find_visible_windows_by_class, is_process_alive,
    is_window_ordered_behind, isolated_base_config, list_session_webview2_pids, move_cursor_to,
    query_layered_alpha, query_process_memory_snapshot, query_window_ex_style,
    send_physical_mouse_click, sleep_pumping, wait_until, CapturedDesktopImage,
    CursorRestoreGuard, DaemonProcessGuard, PhysicalMouseButton, SafeNotepadGuard,
    ScopedCaptureAffinityGuard, TargetPatternMode, TargetProcessGuard, TargetSpawnSpec,
    TARGET_CRIMSON_SAMPLE_CLIENT_RECT, TARGET_EMERALD_SAMPLE_CLIENT_RECT,
    TARGET_PURE_WHITE_SAMPLE_CLIENT_RECT,
};
use lumapane_overlay::{
    compute_center_arrow_hotzone, compute_crop_pixel_rect, inverse_map_pip_to_source,
    OverlayManager, FILTER_OVERLAY_CLASS_NAME, PIP_HOST_CLASS_NAME,
};
use lumapane_win32::{
    get_dpi_for_hwnd, get_extended_frame_bounds, get_monitor_bounds_for_hwnd,
    get_virtual_screen_bounds, get_window_class_name, get_window_rect_raw, hwnd_from_id,
    is_valid_window, is_window_visible, percent_to_alpha, scale_dip_to_px, KernelHandle,
    KernelSpawnOptions, OverlayController, PipOverlayAction, ToggleOrSet, Win32Result,
    WindowStateRegistry,
};
use serde_json::json;
use windows::Win32::Foundation::{BOOL, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, UpdateWindow};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetForegroundWindow, GetWindowDisplayAffinity, PostMessageW, SetWindowPos,
    ShowWindow, HWND_TOP, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_MAXIMIZE, SW_RESTORE,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_CLOSE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT,
};

static DESKTOP_SUITE_LOCK: Mutex<()> = Mutex::new(());
static SHARED_RESIDENT_KERNEL: Mutex<Option<LiveKernelHarness>> = Mutex::new(None);
static PROCESS_COM_KEEPALIVE: Once = Once::new();

fn ensure_process_com_keepalive() {
    PROCESS_COM_KEEPALIVE.call_once(|| {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<()>(1);
        let _ = thread::Builder::new()
            .name("lumapane-e2e-com-keepalive".to_string())
            .spawn(move || {
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                let _ = ready_tx.send(());
                loop {
                    thread::park();
                }
            });
        let _ = ready_rx.recv_timeout(Duration::from_secs(2));
    });
}

fn dormant_kernel_config() -> AppConfig {
    let mut cfg = isolated_base_config();
    cfg.hover_toolbar.enabled = false;
    cfg.anchors.auto_enabled = false;
    cfg.opacity.restore_on_mouse_hover = false;
    cfg.pip.auto_move_avoid_content = false;
    cfg.anchors.auto_move_avoid_content = false;
    cfg
}

fn shutdown_shared_resident_kernel() {
    let existing = SHARED_RESIDENT_KERNEL
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take();
    if let Some(harness) = existing {
        drop(harness);
    }
}

type OverlayEvalJob =
    Box<dyn FnOnce(&mut OverlayManager, &AppConfig, &mut WindowStateRegistry) + Send>;

struct InstrumentedOverlayManager {
    inner: OverlayManager,
    eval_rx: mpsc::Receiver<OverlayEvalJob>,
}

impl InstrumentedOverlayManager {
    fn drain_eval_jobs(&mut self, config: &AppConfig, registry: &mut WindowStateRegistry) {
        while let Ok(job) = self.eval_rx.try_recv() {
            job(&mut self.inner, config, registry);
        }
    }
}

impl OverlayController for InstrumentedOverlayManager {
    fn on_config_updated(&mut self, config: &AppConfig, registry: &mut WindowStateRegistry) {
        self.inner.on_config_updated(config, registry);
        self.drain_eval_jobs(config, registry);
    }

    fn sync_topmost_border(&mut self, hwnd: HwndId, visible: bool, config: &AppConfig) {
        self.inner.sync_topmost_border(hwnd, visible, config);
    }

    fn on_foreground_changed(
        &mut self,
        fg_hwnd: Option<HwndId>,
        fullscreen_active: bool,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) {
        self.inner
            .on_foreground_changed(fg_hwnd, fullscreen_active, config, registry);
        self.drain_eval_jobs(config, registry);
    }

    fn on_window_location_changed(
        &mut self,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) {
        self.inner
            .on_window_location_changed(hwnd, config, registry);
    }

    fn on_window_visibility_or_minimize_changed(
        &mut self,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) {
        self.inner
            .on_window_visibility_or_minimize_changed(hwnd, config, registry);
    }

    fn on_window_destroyed(
        &mut self,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) {
        self.inner.on_window_destroyed(hwnd, config, registry);
    }

    fn needs_periodic_ui_tick(&self, config: &AppConfig, registry: &WindowStateRegistry) -> bool {
        self.inner.needs_periodic_ui_tick(config, registry)
    }

    fn needs_high_freq_ui_tick(&self) -> bool {
        self.inner.needs_high_freq_ui_tick()
    }

    fn on_high_freq_cursor_tick(
        &mut self,
        now_ms: u64,
        cursor: (i32, i32),
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) {
        self.inner
            .on_high_freq_cursor_tick(now_ms, cursor, config, registry);
    }

    fn on_periodic_ui_tick(
        &mut self,
        now_ms: u64,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Vec<(HwndId, WindowAction)> {
        self.drain_eval_jobs(config, registry);
        self.inner.on_periodic_ui_tick(now_ms, config, registry)
    }

    fn handle_pip_action(
        &mut self,
        hwnd: HwndId,
        action: PipOverlayAction,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        self.inner.handle_pip_action(hwnd, action, config, registry)
    }

    fn handle_window_filter_action(
        &mut self,
        hwnd: HwndId,
        kind: WindowFilterToggleKind,
        mode: ToggleOrSet,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        self.inner
            .handle_window_filter_action(hwnd, kind, mode, config, registry)
    }

    fn handle_set_shader_effects(
        &mut self,
        hwnd: HwndId,
        effects: WindowShaderEffects,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        self.inner
            .handle_set_shader_effects(hwnd, effects, config, registry)
    }

    fn handle_spotlight_action(
        &mut self,
        hwnd: HwndId,
        mode: ToggleOrSet,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        self.inner
            .handle_spotlight_action(hwnd, mode, config, registry)
    }

    fn handle_anchor_toggle(
        &mut self,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        self.inner.handle_anchor_toggle(hwnd, config, registry)
    }

    fn handle_batch_macro(
        &mut self,
        action: BatchMacroAction,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        self.inner.handle_batch_macro(action, config, registry)
    }

    fn fill_overlay_stats(&self, stats: &mut KernelStats) {
        self.inner.fill_overlay_stats(stats);
    }

    fn query_gpu_adapter(&self) -> Option<GpuAdapterInfo> {
        self.inner.query_gpu_adapter()
    }

    fn shutdown_all(&mut self, registry: &mut WindowStateRegistry) {
        self.inner.shutdown_all(registry);
    }
}

/// RAII harness running `KernelHandle` + `OverlayManager` on its dedicated STA thread and
/// guaranteeing clean `shutdown()` restoration on `Drop`.
struct LiveKernelHarness {
    kernel: KernelHandle,
    current_config: Arc<AppConfig>,
    eval_tx: mpsc::Sender<OverlayEvalJob>,
}

impl LiveKernelHarness {
    fn spawn(initial_config: AppConfig, scenario_dir: &Path) -> Self {
        fs::create_dir_all(scenario_dir).expect("create scenario ledger dir");
        let ledger_path = scenario_dir.join("recovery_ledger.json");
        let _ = fs::remove_file(&ledger_path);
        let ledger_store = RecoveryLedgerStore::new(ledger_path);

        let cfg_arc = Arc::new(initial_config);
        let (eval_tx, eval_rx) = mpsc::channel::<OverlayEvalJob>();
        let current_pid = std::process::id();

        let opts = KernelSpawnOptions {
            initial_config: Arc::clone(&cfg_arc),
            ledger_store,
            excluded_pid: Some(current_pid),
            reconcile_crash_ledger: false,
            on_overlay_config_mutation: None,
            on_remembered_app_state_changed: None,
        };

        let kernel = KernelHandle::spawn(opts, move |cfg| {
            let inner = OverlayManager::new(Some(current_pid), cfg)?;
            Ok(InstrumentedOverlayManager { inner, eval_rx })
        })
        .expect("KernelHandle::spawn with OverlayManager");

        Self {
            kernel,
            current_config: cfg_arc,
            eval_tx,
        }
    }

    fn kernel(&self) -> &KernelHandle {
        &self.kernel
    }

    fn update_config(&mut self, next_config: AppConfig) {
        let next_arc = Arc::new(next_config);
        self.kernel
            .update_config(Arc::clone(&next_arc))
            .expect("kernel.update_config");
        self.current_config = next_arc;
        let _ = self.kernel.query_stats().expect("kernel.query_stats fence");
    }

    fn eval_overlay<R, F>(&self, f: F) -> R
    where
        R: Send + 'static,
        F: FnOnce(&mut OverlayManager, &AppConfig, &mut WindowStateRegistry) -> R + Send + 'static,
    {
        let (tx, rx) = mpsc::sync_channel::<R>(1);
        self.eval_tx
            .send(Box::new(move |mgr, cfg, reg| {
                let out = f(mgr, cfg, reg);
                let _ = tx.send(out);
            }))
            .expect("enqueue overlay eval job");
        // Trigger `on_config_updated` + `sync_timers` synchronously on the kernel STA pump.
        self.kernel
            .update_config(Arc::clone(&self.current_config))
            .expect("wake kernel for overlay eval");
        rx.recv_timeout(Duration::from_secs(3))
            .expect("receive overlay eval response")
    }
}

impl Drop for LiveKernelHarness {
    fn drop(&mut self) {
        let _ = self.kernel.shutdown();
    }
}

/// Scoped borrow of the shared process-resident STA `LiveKernelHarness` (matching production
/// LumaPane's single resident Win32 kernel + `OverlayManager` lifecycle).
///
/// Restores all managed windows and resets configuration to a dormant baseline on `Drop`.
struct ScopedKernelSession<'a> {
    guard: MutexGuard<'a, Option<LiveKernelHarness>>,
}

impl ScopedKernelSession<'_> {
    fn acquire(initial_config: AppConfig) -> Self {
        ensure_process_com_keepalive();
        let mut guard = SHARED_RESIDENT_KERNEL
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if guard.is_none() {
            let (e2e_root, _) =
                ensure_e2e_root_and_screenshots_dir().expect("ensure .tmp/e2e root");
            let shared_dir = e2e_root.join("shared-resident-kernel");
            *guard = Some(LiveKernelHarness::spawn(
                dormant_kernel_config(),
                &shared_dir,
            ));
        }

        let harness = guard.as_mut().expect("initialized LiveKernelHarness");
        let _ = harness.kernel().restore_all_windows();
        harness.update_config(initial_config);
        Self { guard }
    }

    fn harness(&self) -> &LiveKernelHarness {
        self.guard.as_ref().expect("active LiveKernelHarness")
    }

    fn harness_mut(&mut self) -> &mut LiveKernelHarness {
        self.guard.as_mut().expect("active LiveKernelHarness")
    }

    fn kernel(&self) -> &KernelHandle {
        self.harness().kernel()
    }

    fn update_config(&mut self, next_config: AppConfig) {
        self.harness_mut().update_config(next_config);
    }

    fn eval_overlay<R, F>(&self, f: F) -> R
    where
        R: Send + 'static,
        F: FnOnce(&mut OverlayManager, &AppConfig, &mut WindowStateRegistry) -> R + Send + 'static,
    {
        self.harness().eval_overlay(f)
    }
}

impl Drop for ScopedKernelSession<'_> {
    fn drop(&mut self) {
        if let Some(harness) = self.guard.as_mut() {
            let _ = harness.kernel().restore_all_windows();
            harness.update_config(dormant_kernel_config());
        }
    }
}

fn prepare_scenario_dir(slug: &str) -> (PathBuf, PathBuf) {
    ensure_per_monitor_v2_dpi();
    let (e2e_root, screenshots_dir) =
        ensure_e2e_root_and_screenshots_dir().expect("ensure .tmp/e2e directories");
    let scenario_dir = e2e_root.join(slug);
    let _ = fs::remove_dir_all(&scenario_dir);
    fs::create_dir_all(&scenario_dir).expect("create scenario directory");
    (scenario_dir, screenshots_dir)
}

fn expand_rect_clamped(rect: RectI32, pad: i32) -> RectI32 {
    let bounds = get_virtual_screen_bounds();
    let expanded = RectI32::new(
        rect.left.saturating_sub(pad),
        rect.top.saturating_sub(pad),
        rect.right.saturating_add(pad),
        rect.bottom.saturating_add(pad),
    );
    expanded.intersect(&bounds).unwrap_or(rect)
}

fn union_rects(a: RectI32, b: RectI32) -> RectI32 {
    RectI32::new(
        a.left.min(b.left),
        a.top.min(b.top),
        a.right.max(b.right),
        a.bottom.max(b.bottom),
    )
}

fn log_e2e_line(msg: &str) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "[lumapane-e2e] {msg}");
    let _ = out.flush();
}

#[test]
fn scenario_01_cold_start_zero_webview2_memory_and_on_demand_settings_destroy() {
    let _suite_lock = DESKTOP_SUITE_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    shutdown_shared_resident_kernel();
    let (scenario_dir, screenshots_dir) = prepare_scenario_dir("scenario-01-cold-start");

    let data_dir = scenario_dir.join("data");
    let webview2_dir = scenario_dir.join("webview2");
    let init_cfg = isolated_base_config();

    let mut daemon =
        DaemonProcessGuard::spawn_isolated(data_dir.clone(), webview2_dir.clone(), Some(&init_cfg))
            .expect("spawn isolated lumapane.exe daemon");

    let daemon_pid = daemon.pid();
    assert!(daemon.is_alive(), "lumapane.exe daemon must be alive");

    // 1. Assert zero msedgewebview2.exe processes exist for this daemon/user-data-folder on cold start.
    let cold_wv2_pids = list_session_webview2_pids(daemon_pid, &webview2_dir)
        .expect("list cold-start WebView2 PIDs");
    assert!(
        cold_wv2_pids.is_empty(),
        "cold start must spawn 0 msedgewebview2.exe processes, found: {cold_wv2_pids:?}"
    );

    // 2. Measure lumapane.exe WorkingSetSize (K32GetProcessMemoryInfo) and Private Working Set (K32QueryWorkingSet).
    let mem_snap = query_process_memory_snapshot(daemon_pid)
        .expect("query lumapane.exe cold-start memory snapshot");
    let total_ws_mb = (mem_snap.working_set_bytes as f64) / (1024.0 * 1024.0);
    let private_ws_mb = (mem_snap.private_working_set_bytes as f64) / (1024.0 * 1024.0);
    let private_budget_mb = if daemon.is_release_binary() {
        20.0
    } else {
        35.0
    };
    let total_budget_mb = if daemon.is_release_binary() {
        75.0
    } else {
        95.0
    };
    log_e2e_line(&format!(
        "Scenario 1: lumapane.exe (pid={daemon_pid}, release={}) cold-start PrivateWorkingSet = {private_ws_mb:.2} MB (budget <= {private_budget_mb:.1} MB), TotalWorkingSet (incl. shared OS/D3D11 DLLs) = {total_ws_mb:.2} MB (budget <= {total_budget_mb:.1} MB), WebView2 count = 0",
        daemon.is_release_binary()
    ));
    assert!(
        private_ws_mb <= private_budget_mb,
        "lumapane.exe cold-start PrivateWorkingSet {private_ws_mb:.2} MB exceeded budget {private_budget_mb:.1} MB (release={})",
        daemon.is_release_binary()
    );
    assert!(
        total_ws_mb <= total_budget_mb,
        "lumapane.exe cold-start TotalWorkingSet {total_ws_mb:.2} MB exceeded budget {total_budget_mb:.1} MB (release={})",
        daemon.is_release_binary()
    );

    // 3. Trigger lumapane.exe --open-settings -> wait for Settings window and WebView2 count > 0.
    daemon
        .invoke_open_settings()
        .expect("invoke lumapane.exe --open-settings");

    let settings_hwnd = wait_until(
        Duration::from_secs(12),
        Duration::from_millis(80),
        || find_settings_window_for_daemon(daemon_pid),
    )
    .expect("Settings Center window must appear after --open-settings");

    let open_wv2_pids = wait_until(
        Duration::from_secs(12),
        Duration::from_millis(120),
        || {
            let pids = list_session_webview2_pids(daemon_pid, &webview2_dir).ok()?;
            (!pids.is_empty()).then_some(pids)
        },
    )
    .expect("opening Settings must spawn msedgewebview2.exe child processes");

    sleep_pumping(Duration::from_millis(400));
    if let Ok(settings_rect) = get_extended_frame_bounds(settings_hwnd) {
        let shot_path = screenshots_dir.join("01-settings-on-demand-webview2.png");
        capture_and_save_desktop_png(expand_rect_clamped(settings_rect, 16), &shot_path)
            .expect("save 01-settings-on-demand-webview2.png");
    }

    // 4. Close Settings window via WM_CLOSE -> WebView2 count must drop back to 0 while daemon lives on!
    unsafe {
        PostMessageW(
            hwnd_from_id(settings_hwnd),
            WM_CLOSE,
            WPARAM(0),
            LPARAM(0),
        )
        .expect("PostMessageW(WM_CLOSE) to Settings window");
    }

    let closed_ok = wait_until(
        Duration::from_secs(10),
        Duration::from_millis(120),
        || {
            if is_valid_window(settings_hwnd) {
                return None;
            }
            let pids = list_session_webview2_pids(daemon_pid, &webview2_dir).ok()?;
            pids.is_empty().then_some(())
        },
    );
    assert!(
        closed_ok.is_some(),
        "closing Settings window must destroy all WebView2 processes back to 0"
    );
    assert!(
        daemon.is_alive(),
        "lumapane.exe daemon must remain alive after closing Settings window"
    );

    let mem_after_close =
        query_process_memory_snapshot(daemon_pid).unwrap_or(mem_snap);
    let private_after_close_mb =
        (mem_after_close.private_working_set_bytes as f64) / (1024.0 * 1024.0);
    let total_after_close_mb = (mem_after_close.working_set_bytes as f64) / (1024.0 * 1024.0);

    let metrics_file = scenario_dir
        .parent()
        .unwrap_or(&scenario_dir)
        .join("scenario01-memory-metrics.json");
    let _ = atomic_write_json(
        &metrics_file,
        &json!({
            "exePath": daemon.exe_path().to_string_lossy(),
            "isReleaseBinary": daemon.is_release_binary(),
            "coldStartPrivateWorkingSetBytes": mem_snap.private_working_set_bytes,
            "coldStartPrivateWorkingSetMb": (private_ws_mb * 100.0).round() / 100.0,
            "coldStartTotalWorkingSetBytes": mem_snap.working_set_bytes,
            "coldStartTotalWorkingSetMb": (total_ws_mb * 100.0).round() / 100.0,
            "coldStartWebView2Count": 0,
            "openSettingsWebView2Count": open_wv2_pids.len(),
            "afterCloseWebView2Count": 0,
            "afterClosePrivateWorkingSetMb": (private_after_close_mb * 100.0).round() / 100.0,
            "afterCloseTotalWorkingSetMb": (total_after_close_mb * 100.0).round() / 100.0,
        }),
    );

    log_e2e_line(&format!(
        "Scenario 1: Settings opened ({} WebView2 procs) -> closed -> WebView2 procs = 0, daemon PrivateWorkingSet = {private_after_close_mb:.2} MB (Total = {total_after_close_mb:.2} MB)",
        open_wv2_pids.len()
    ));

    // 5. Graceful daemon shutdown via --quit.
    daemon
        .invoke_graceful_quit(Duration::from_secs(6))
        .expect("graceful lumapane.exe --quit");
    assert!(
        !is_process_alive(daemon_pid),
        "lumapane.exe must exit after --quit"
    );
}

#[test]
fn scenario_02_system_notepad_topmost_and_75_percent_opacity_with_host_safety() {
    let _suite_lock = DESKTOP_SUITE_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (scenario_dir, screenshots_dir) = prepare_scenario_dir("scenario-02-notepad");

    let sample_txt = scenario_dir.join("lumapane_e2e_notepad_sample.txt");
    let mut notepad = SafeNotepadGuard::spawn(&sample_txt)
        .expect("spawn isolated Windows system notepad.exe window");
    let notepad_hwnd = notepad.hwnd();

    assert!(
        !notepad.pre_existing_hwnds().contains(&notepad_hwnd),
        "discovered Notepad HWND must never match any pre-existing user Notepad window"
    );

    unsafe {
        let _ = SetWindowPos(
            hwnd_from_id(notepad_hwnd),
            HWND_TOP,
            140,
            120,
            580,
            380,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    sleep_pumping(Duration::from_millis(120));

    let harness = ScopedKernelSession::acquire(isolated_base_config());
    let expected_alpha = percent_to_alpha(75); // 191
    assert_eq!(expected_alpha, 191);

    harness
        .kernel()
        .act_on_window(notepad_hwnd, WindowAction::SetTopmost(true))
        .expect("SetTopmost(true) on notepad");
    harness
        .kernel()
        .act_on_window(notepad_hwnd, WindowAction::SetOpacityAlpha(expected_alpha))
        .expect("SetOpacityAlpha(191) on notepad");

    let applied = wait_until(
        Duration::from_secs(2),
        Duration::from_millis(30),
        || {
            let ex = query_window_ex_style(notepad_hwnd);
            let is_top = (ex & WS_EX_TOPMOST.0) != 0;
            let is_layered = (ex & WS_EX_LAYERED.0) != 0;
            let alpha = query_layered_alpha(notepad_hwnd);
            (is_top && is_layered && alpha == Some(expected_alpha)).then_some(())
        },
    );
    assert!(
        applied.is_some(),
        "notepad.exe window must gain WS_EX_TOPMOST + WS_EX_LAYERED with alpha=191 (75%)"
    );

    let notepad_bounds =
        get_extended_frame_bounds(notepad_hwnd).expect("notepad extended frame bounds");
    let shot_path = screenshots_dir.join("02-notepad-topmost-opacity.png");
    capture_and_save_desktop_png(expand_rect_clamped(notepad_bounds, 24), &shot_path)
        .expect("save 02-notepad-topmost-opacity.png");

    let restored_count = harness
        .kernel()
        .restore_all_windows()
        .expect("RestoreAllWindows");
    assert!(restored_count >= 1, "expected at least 1 restored window");

    let cleared = wait_until(
        Duration::from_secs(2),
        Duration::from_millis(30),
        || {
            let ex = query_window_ex_style(notepad_hwnd);
            let top_cleared = (ex & WS_EX_TOPMOST.0) == 0;
            let alpha_restored = query_layered_alpha(notepad_hwnd).unwrap_or(255) == 255;
            (top_cleared && alpha_restored).then_some(())
        },
    );
    assert!(
        cleared.is_some(),
        "RestoreAllWindows must clear WS_EX_TOPMOST and restore full opacity on notepad.exe"
    );

    notepad
        .close_cleanly()
        .expect("cleanly close only the newly spawned test Notepad window");
    assert!(
        !is_valid_window(notepad_hwnd),
        "test Notepad HWND must be closed"
    );
    log_e2e_line(&format!(
        "Scenario 2: notepad.exe (hwnd={}, pid={}) verified WS_EX_TOPMOST + alpha=191 -> restored -> cleanly closed -> {}",
        notepad_hwnd.as_i64(),
        notepad.owner_pid(),
        shot_path.display()
    ));
}

#[test]
fn scenario_03_topmost_d2d_rounded_border_z_order_and_maximize_auto_pause() {
    let _suite_lock = DESKTOP_SUITE_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let (scenario_dir, screenshots_dir) = prepare_scenario_dir("scenario-03-topmost-border");

    let cfg = isolated_base_config();
    let border_width_dip = cfg.topmost.border_width;
    let target_a = TargetProcessGuard::spawn(TargetSpawnSpec {
        title: "LumaPaneE2E-S03-BorderA".to_string(),
        bounds: RectI32::new(160, 140, 680, 500),
        state_file: scenario_dir.join("target_a.json"),
        pattern: TargetPatternMode::Standard,
    })
    .expect("spawn target A");
    let hwnd_a = target_a.hwnd();
    let harness = ScopedKernelSession::acquire(cfg);

    harness
        .kernel()
        .act_on_window(hwnd_a, WindowAction::SetTopmost(true))
        .expect("SetTopmost(true) on A");

    let border_hwnd = wait_until(
        Duration::from_secs(2),
        Duration::from_millis(30),
        || {
            if (query_window_ex_style(hwnd_a) & WS_EX_TOPMOST.0) == 0 {
                return None;
            }
            let bh = harness.eval_overlay(move |mgr, _, _| mgr.borders().border_hwnd_for(hwnd_a))?;
            is_window_visible(bh).then_some(bh)
        },
    )
    .expect("visible LumaPane.TopmostBorder overlay must be created");

    assert_eq!(
        get_window_class_name(border_hwnd),
        "LumaPane.TopmostBorder"
    );

    let a_bounds = get_extended_frame_bounds(hwnd_a).expect("target A extended bounds");
    let dpi = get_dpi_for_hwnd(hwnd_a);
    let stroke_px = scale_dip_to_px(f32::from(border_width_dip), dpi).max(1);
    let expected_border_rect = RectI32::new(
        a_bounds.left - stroke_px,
        a_bounds.top - stroke_px,
        a_bounds.right + stroke_px,
        a_bounds.bottom + stroke_px,
    );
    let actual_border_rect = get_window_rect_raw(border_hwnd).expect("border raw rect");
    assert_eq!(
        actual_border_rect, expected_border_rect,
        "LumaPane.TopmostBorder outer rect must expand around extended frame bounds by stroke_px={stroke_px}"
    );
    assert!(
        is_window_ordered_behind(hwnd_a, border_hwnd),
        "LumaPane.TopmostBorder must sit behind target A in Z-order (GW_HWNDNEXT), never in front"
    );

    let shot_path = screenshots_dir.join("03-topmost-border-overlay.png");
    capture_and_save_desktop_png(expand_rect_clamped(actual_border_rect, 20), &shot_path)
        .expect("save 03-topmost-border-overlay.png");

    // Maximize A -> WS_EX_TOPMOST auto-pauses and border hides!
    unsafe {
        let _ = ShowWindow(target_a.raw_hwnd(), SW_MAXIMIZE);
    }
    let paused_on_max = wait_until(
        Duration::from_secs(2),
        Duration::from_millis(35),
        || {
            let top_paused = (query_window_ex_style(hwnd_a) & WS_EX_TOPMOST.0) == 0;
            let border_hidden = !is_window_visible(border_hwnd);
            (top_paused && border_hidden).then_some(())
        },
    );
    assert!(
        paused_on_max.is_some(),
        "maximizing pinned window A must automatically pause WS_EX_TOPMOST and hide border_hwnd"
    );

    // Restore A -> WS_EX_TOPMOST and visible border automatically resume!
    unsafe {
        let _ = ShowWindow(target_a.raw_hwnd(), SW_RESTORE);
    }
    let resumed_on_restore = wait_until(
        Duration::from_secs(2),
        Duration::from_millis(35),
        || {
            let top_resumed = (query_window_ex_style(hwnd_a) & WS_EX_TOPMOST.0) != 0;
            let border_visible = is_window_visible(border_hwnd);
            (top_resumed && border_visible).then_some(())
        },
    );
    assert!(
        resumed_on_restore.is_some(),
        "restoring window A must automatically resume WS_EX_TOPMOST and visible border_hwnd"
    );
    log_e2e_line(&format!(
        "Scenario 3: BorderOverlay geometry ({actual_border_rect:?}), behind-target Z-order, and SW_MAXIMIZE/SW_RESTORE auto-pause verified -> {}",
        shot_path.display()
    ));
}

#[test]
fn scenario_04_click_through_ghost_mode_real_physical_mouse_click_piercing() {
    let _suite_lock = DESKTOP_SUITE_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _cursor_guard = CursorRestoreGuard::capture();
    let (scenario_dir, screenshots_dir) = prepare_scenario_dir("scenario-04-click-through");

    let mut cfg = isolated_base_config();
    cfg.hover_toolbar.enabled = false;

    let shared_bounds = RectI32::new(180, 150, 700, 510);
    let target_b = TargetProcessGuard::spawn(TargetSpawnSpec {
        title: "LumaPaneE2E-S04-BottomB".to_string(),
        bounds: shared_bounds,
        state_file: scenario_dir.join("target_b.json"),
        pattern: TargetPatternMode::Standard,
    })
    .expect("spawn bottom target B");

    let target_a = TargetProcessGuard::spawn(TargetSpawnSpec {
        title: "LumaPaneE2E-S04-TopGhostA".to_string(),
        bounds: shared_bounds,
        state_file: scenario_dir.join("target_a.json"),
        pattern: TargetPatternMode::Standard,
    })
    .expect("spawn top ghost target A");
    let harness = ScopedKernelSession::acquire(cfg);

    let hwnd_a = target_a.hwnd();
    let hwnd_b = target_b.hwnd();
    assert!(activate_window_foreground(hwnd_b));

    harness
        .kernel()
        .act_on_window(hwnd_a, WindowAction::SetTopmost(true))
        .expect("SetTopmost(true) on top window A");
    harness
        .kernel()
        .act_on_window(
            hwnd_a,
            WindowAction::SetOpacityAlpha(percent_to_alpha(60)),
        )
        .expect("SetOpacityAlpha(60%) on top window A");
    harness
        .kernel()
        .act_on_window(hwnd_a, WindowAction::SetClickThrough(true))
        .expect("SetClickThrough(true) on top window A");

    let ghost_ready = wait_until(
        Duration::from_secs(2),
        Duration::from_millis(30),
        || {
            let ex = query_window_ex_style(hwnd_a);
            let flags_ok = (ex & WS_EX_TOPMOST.0) != 0
                && (ex & WS_EX_TRANSPARENT.0) != 0
                && (ex & WS_EX_LAYERED.0) != 0;
            (flags_ok && is_window_ordered_behind(hwnd_a, hwnd_b)).then_some(())
        },
    );
    assert!(
        ghost_ready.is_some(),
        "top window A must carry WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_LAYERED above bottom window B"
    );

    assert_eq!(target_a.click_count(), 0);
    assert_eq!(target_b.click_count(), 0);

    let a_btn = target_a.button_screen_rect().expect("A button screen rect");
    let b_btn = target_b.button_screen_rect().expect("B button screen rect");
    let click_x = b_btn.left + b_btn.width() / 2;
    let click_y = b_btn.top + b_btn.height() / 2;
    assert!(
        a_btn.contains_point(click_x, click_y),
        "top ghost window A must visually cover bottom window B's clickable button center ({click_x}, {click_y})"
    );

    let shot_path = screenshots_dir.join("04-click-through-ghost-pierce.png");
    capture_and_save_desktop_png(expand_rect_clamped(shared_bounds, 20), &shot_path)
        .expect("save 04-click-through-ghost-pierce.png");

    send_physical_mouse_click(click_x, click_y, PhysicalMouseButton::Left)
        .expect("send physical left click onto overlapped button coordinate");

    let pierced = wait_until(
        Duration::from_millis(1_800),
        Duration::from_millis(25),
        || (target_b.click_count() == 1).then_some(()),
    );
    assert!(
        pierced.is_some(),
        "real SendInput left-click must pierce top ghost window A and increment bottom window B click_count to 1"
    );
    assert_eq!(
        target_a.click_count(),
        0,
        "top ghost window A must receive 0 clicks"
    );
    assert_eq!(
        target_b.read_state_snapshot().map(|s| s.click_count),
        Some(1),
        "bottom window B state file must also confirm click_count == 1"
    );
    log_e2e_line(&format!(
        "Scenario 4: physical SendInput pierced top ghost window A (clicks=0) -> bottom window B clicks=1 -> {}",
        shot_path.display()
    ));
}

#[test]
fn scenario_05_hover_150ms_smooth_opacity_restore_128_to_255_to_128() {
    let _suite_lock = DESKTOP_SUITE_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _cursor_guard = CursorRestoreGuard::capture();
    let (scenario_dir, _screenshots_dir) = prepare_scenario_dir("scenario-05-hover-opacity");

    let mut cfg = isolated_base_config();
    cfg.hover_toolbar.enabled = false;
    cfg.opacity.restore_on_mouse_hover = true;
    cfg.opacity.hover_fade_duration_ms = 150;
    let bounds_a = RectI32::new(160, 140, 680, 500);
    let target_a = TargetProcessGuard::spawn(TargetSpawnSpec {
        title: "LumaPaneE2E-S05-HoverFadeA".to_string(),
        bounds: bounds_a,
        state_file: scenario_dir.join("target_a.json"),
        pattern: TargetPatternMode::Standard,
    })
    .expect("spawn target A");
    let hwnd_a = target_a.hwnd();
    let harness = ScopedKernelSession::acquire(cfg);

    let work_rect = get_monitor_bounds_for_hwnd(hwnd_a)
        .map(|m| m.work_rect)
        .unwrap_or_else(|_| get_virtual_screen_bounds());
    let far_x = (work_rect.right - 24).max(bounds_a.right + 80);
    let far_y = (work_rect.bottom - 24).max(bounds_a.bottom + 80);
    move_cursor_to(far_x, far_y).expect("move cursor far outside A");
    let raw_a = get_window_rect_raw(hwnd_a).expect("raw rect A");
    assert!(
        !raw_a.contains_point(far_x, far_y),
        "far cursor ({far_x}, {far_y}) must lie outside target A {raw_a:?}"
    );

    harness
        .kernel()
        .act_on_window(hwnd_a, WindowAction::SetOpacityAlpha(128))
        .expect("SetOpacityAlpha(128) on A");

    let baseline_128 = wait_until(
        Duration::from_secs(2),
        Duration::from_millis(25),
        || (query_layered_alpha(hwnd_a) == Some(128)).then_some(()),
    );
    assert!(baseline_128.is_some(), "baseline alpha must settle at 128");

    // Move cursor into center of A -> smooth 150ms fade up to 255.
    let center_x = raw_a.left + raw_a.width() / 2;
    let center_y = raw_a.top + raw_a.height() / 2;
    move_cursor_to(center_x, center_y).expect("move cursor to center of A");

    let faded_to_255 = wait_until(
        Duration::from_millis(900),
        Duration::from_millis(20),
        || (query_layered_alpha(hwnd_a) == Some(255)).then_some(()),
    );
    assert!(
        faded_to_255.is_some(),
        "hovering inside target A must smoothly restore alpha to 255, got {:?}",
        query_layered_alpha(hwnd_a)
    );

    // Move cursor back outside A -> smooth 150ms fade back down to 128.
    move_cursor_to(far_x, far_y).expect("move cursor back outside A");

    let faded_back_128 = wait_until(
        Duration::from_millis(900),
        Duration::from_millis(20),
        || (query_layered_alpha(hwnd_a) == Some(128)).then_some(()),
    );
    assert!(
        faded_back_128.is_some(),
        "moving cursor outside target A must smoothly restore target alpha 128, got {:?}",
        query_layered_alpha(hwnd_a)
    );
    log_e2e_line("Scenario 5: 150ms smooth hover opacity restore (128 -> 255 -> 128) verified");
}

#[test]
fn scenario_06_top_hover_toolbar_popup_and_zero_focus_theft_real_click() {
    let _suite_lock = DESKTOP_SUITE_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _cursor_guard = CursorRestoreGuard::capture();
    let (scenario_dir, screenshots_dir) = prepare_scenario_dir("scenario-06-hover-toolbar");

    let mut cfg = isolated_base_config();
    cfg.hover_toolbar.enabled = true;
    cfg.hover_toolbar.trigger_mode = ToolbarTriggerMode::CenterArrow;
    cfg.hover_toolbar.hover_delay_ms = 150;
    let bounds_a = RectI32::new(200, 160, 740, 520);
    let target_a = TargetProcessGuard::spawn(TargetSpawnSpec {
        title: "LumaPaneE2E-S06-ToolbarFocusA".to_string(),
        bounds: bounds_a,
        state_file: scenario_dir.join("target_a.json"),
        pattern: TargetPatternMode::Standard,
    })
    .expect("spawn target A");
    let hwnd_a = target_a.hwnd();
    let raw_hwnd_a = target_a.raw_hwnd();
    move_cursor_to(bounds_a.right + 80, bounds_a.bottom + 80).expect("park cursor outside A");
    assert!(
        activate_window_foreground(hwnd_a),
        "target A must become foreground window before hover toolbar trigger"
    );
    sleep_pumping(Duration::from_millis(100));
    assert_eq!(unsafe { GetForegroundWindow() }, raw_hwnd_a);

    let harness = ScopedKernelSession::acquire(cfg);

    let ext_a = get_extended_frame_bounds(hwnd_a).expect("target A extended bounds");
    let dpi_a = get_dpi_for_hwnd(hwnd_a);
    let hotzone = compute_center_arrow_hotzone(ext_a, dpi_a);
    move_cursor_to(
        hotzone.left + hotzone.width() / 2,
        hotzone.top + hotzone.height() / 2,
    )
    .expect("move cursor into top-center adaptive band trigger hotzone");

    let cue_rect = wait_until(Duration::from_secs(2), Duration::from_millis(35), || {
        harness.eval_overlay(move |mgr, _, _| {
            (mgr.toolbar().cue_target_hwnd() == Some(hwnd_a))
                .then(|| mgr.toolbar().collapsed_indicator_screen_rect())
                .flatten()
        })
    })
    .expect("LumaPane.HoverToolbarCue must appear when hovering CenterArrow adaptive band");

    let cue_shot_path = screenshots_dir.join("06-hover-toolbar-cue.png");
    capture_and_save_desktop_png(
        expand_rect_clamped(union_rects(ext_a, cue_rect), 20),
        &cue_shot_path,
    )
    .expect("save 06-hover-toolbar-cue.png");
    log_e2e_line(&format!(
        "Scenario 6 geometry: ext_a={:?} center_hotzone={:?} cue_rect={:?}",
        ext_a, hotzone, cue_rect
    ));

    let cue_center = (
        cue_rect.left + cue_rect.width() / 2,
        cue_rect.top + cue_rect.height() / 2,
    );
    send_physical_mouse_click(cue_center.0, cue_center.1, PhysicalMouseButton::Left)
        .expect("click pull-down cue to expand toolbar");

    let (toolbar_hwnd, topmost_btn_rect) = wait_until(
        Duration::from_secs(2),
        Duration::from_millis(35),
        || {
            let (tb_opt, btn_opt) = harness.eval_overlay(|mgr, _, _| {
                (
                    mgr.toolbar().toolbar_hwnd(),
                    mgr.toolbar().button_screen_rect(ToolbarButtonId::Topmost),
                )
            });
            let tb = tb_opt?;
            let btn = btn_opt?;
            is_window_visible(tb).then_some((tb, btn))
        },
    )
    .expect("LumaPane.HoverToolbar must expand and become visible after clicking pull-down cue");

    assert_eq!(
        get_window_class_name(toolbar_hwnd),
        "LumaPane.HoverToolbar"
    );

    let shot_path = screenshots_dir.join("06-hover-toolbar-expanded.png");
    let tb_rect = get_window_rect_raw(toolbar_hwnd).unwrap_or(ext_a);
    capture_and_save_desktop_png(
        expand_rect_clamped(union_rects(ext_a, tb_rect), 20),
        &shot_path,
    )
    .expect("save 06-hover-toolbar-expanded.png");

    // Verify zero focus theft before, immediately after, and across kernel dispatch of the physical click!
    assert_eq!(
        unsafe { GetForegroundWindow() },
        raw_hwnd_a,
        "GetForegroundWindow() must equal hwnd_A before clicking HoverToolbar"
    );
    assert_eq!(
        query_window_ex_style(hwnd_a) & WS_EX_TOPMOST.0,
        0,
        "target A must initially not be topmost"
    );

    let btn_cx = topmost_btn_rect.left + topmost_btn_rect.width() / 2;
    let btn_cy = topmost_btn_rect.top + topmost_btn_rect.height() / 2;
    send_physical_mouse_click(btn_cx, btn_cy, PhysicalMouseButton::Left)
        .expect("click Topmost button on HoverToolbar");

    assert_eq!(
        unsafe { GetForegroundWindow() },
        raw_hwnd_a,
        "GetForegroundWindow() must remain hwnd_A immediately after clicking HoverToolbar (0 focus theft!)"
    );

    let toggled_topmost = wait_until(
        Duration::from_secs(2),
        Duration::from_millis(30),
        || ((query_window_ex_style(hwnd_a) & WS_EX_TOPMOST.0) != 0).then_some(()),
    );
    assert!(
        toggled_topmost.is_some(),
        "clicking HoverToolbar 'topmost' button must flip WS_EX_TOPMOST on target A"
    );
    assert_eq!(
        unsafe { GetForegroundWindow() },
        raw_hwnd_a,
        "GetForegroundWindow() must still remain hwnd_A after HoverToolbar command execution"
    );
    log_e2e_line(&format!(
        "Scenario 6: HoverToolbar popup + zero-focus-theft real click toggled WS_EX_TOPMOST -> {}",
        shot_path.display()
    ));
}

#[test]
fn scenario_07_floating_anchor_occlusion_spawn_left_click_wakeup_and_middle_click_close() {
    let _suite_lock = DESKTOP_SUITE_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _cursor_guard = CursorRestoreGuard::capture();
    let (scenario_dir, screenshots_dir) = prepare_scenario_dir("scenario-07-floating-anchor");

    let mut cfg = isolated_base_config();
    cfg.hover_toolbar.enabled = false;
    cfg.anchors.auto_enabled = true;
    cfg.anchors.middle_click_action = AnchorMouseAction::Close;
    cfg.anchors.dock_preference = AnchorDockPreference::Left;
    let target_a = TargetProcessGuard::spawn(TargetSpawnSpec {
        title: "LumaPaneE2E-S07-OccludedA".to_string(),
        bounds: RectI32::new(260, 180, 720, 500),
        state_file: scenario_dir.join("target_a.json"),
        pattern: TargetPatternMode::Standard,
    })
    .expect("spawn target A");
    let hwnd_a = target_a.hwnd();
    let raw_hwnd_a = target_a.raw_hwnd();

    let target_b = TargetProcessGuard::spawn(TargetSpawnSpec {
        title: "LumaPaneE2E-S07-OccluderB".to_string(),
        bounds: RectI32::new(200, 130, 840, 580),
        state_file: scenario_dir.join("target_b.json"),
        pattern: TargetPatternMode::Standard,
    })
    .expect("spawn occluder target B");
    let hwnd_b = target_b.hwnd();
    let harness = ScopedKernelSession::acquire(cfg);

    assert!(activate_window_foreground(hwnd_a));
    sleep_pumping(Duration::from_millis(60));
    assert!(activate_window_foreground(hwnd_b));

    let (anchor_hwnd_1, anchor_rect_1) = wait_until(
        Duration::from_secs(3),
        Duration::from_millis(40),
        || {
            let (ah, ar) = harness.eval_overlay(move |mgr, _, _| {
                (
                    mgr.anchors().anchor_hwnd_for(hwnd_a),
                    mgr.anchors().anchor_screen_rect(hwnd_a),
                )
            });
            let h = ah?;
            let r = ar?;
            is_window_visible(h).then_some((h, r))
        },
    )
    .expect("occluding window A by >= 75% with window B must spawn visible LumaPane.FloatingAnchor");

    assert_eq!(
        get_window_class_name(anchor_hwnd_1),
        "LumaPane.FloatingAnchor"
    );

    let mut anchor_affinity = 0_u32;
    unsafe {
        GetWindowDisplayAffinity(hwnd_from_id(anchor_hwnd_1), &mut anchor_affinity)
            .expect("GetWindowDisplayAffinity(anchor_hwnd_1)");
    }
    assert_eq!(anchor_affinity, WDA_NONE.0);

    let shot_path = screenshots_dir.join("07-floating-anchor-occluded.png");
    {
        let b_ext = get_extended_frame_bounds(hwnd_b).unwrap_or(anchor_rect_1);
        capture_and_save_desktop_png(
            expand_rect_clamped(union_rects(anchor_rect_1, b_ext), 24),
            &shot_path,
        )
        .expect("save 07-floating-anchor-occluded.png");
    }

    // 1. Real left-click on anchor orb center -> A rises to foreground and anchor despawns!
    let orb1_box = anchor_rect_1.width().min(anchor_rect_1.height());
    let orb1_cx = anchor_rect_1.left + anchor_rect_1.width() / 2;
    let orb1_cy = anchor_rect_1.top + orb1_box / 2;
    send_physical_mouse_click(orb1_cx, orb1_cy, PhysicalMouseButton::Left)
        .expect("left-click floating anchor orb");

    let woke_a = wait_until(
        Duration::from_secs(3),
        Duration::from_millis(40),
        || {
            let is_fg = unsafe { GetForegroundWindow() } == raw_hwnd_a;
            let despawned = harness
                .eval_overlay(move |mgr, _, _| mgr.anchors().anchor_hwnd_for(hwnd_a))
                .is_none();
            (is_fg && despawned).then_some(())
        },
    );
    assert!(
        woke_a.is_some(),
        "left-clicking FloatingAnchor must bring window A to foreground and despawn its anchor"
    );

    // 2. Re-occlude A with B -> wait for FloatingAnchor to reappear -> middle-click closes background A!
    move_cursor_to(880, 620).expect("move cursor away before re-occlusion");
    assert!(activate_window_foreground(hwnd_b));

    let (_anchor_hwnd_2, anchor_rect_2) = wait_until(
        Duration::from_secs(3),
        Duration::from_millis(40),
        || {
            let (ah, ar) = harness.eval_overlay(move |mgr, _, _| {
                (
                    mgr.anchors().anchor_hwnd_for(hwnd_a),
                    mgr.anchors().anchor_screen_rect(hwnd_a),
                )
            });
            let h = ah?;
            let r = ar?;
            is_window_visible(h).then_some((h, r))
        },
    )
    .expect("re-occluding window A must respawn LumaPane.FloatingAnchor");

    let orb2_box = anchor_rect_2.width().min(anchor_rect_2.height());
    let orb2_cx = anchor_rect_2.left + anchor_rect_2.width() / 2;
    let orb2_cy = anchor_rect_2.top + orb2_box / 2;
    send_physical_mouse_click(orb2_cx, orb2_cy, PhysicalMouseButton::Middle)
        .expect("middle-click floating anchor orb");

    let closed_bg_a = wait_until(
        Duration::from_secs(3),
        Duration::from_millis(40),
        || (!is_valid_window(hwnd_a)).then_some(()),
    );
    assert!(
        closed_bg_a.is_some(),
        "middle-clicking FloatingAnchor must post WM_CLOSE to background window A and exit it"
    );
    log_e2e_line(&format!(
        "Scenario 7: FloatingAnchor occlusion spawn, left-click wakeup, and middle-click background close verified -> {}",
        shot_path.display()
    ));
}

#[test]
fn scenario_08_cropped_pip_non_sw_hide_keepalive_interact_mapped_click_and_automove() {
    let _suite_lock = DESKTOP_SUITE_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _cursor_guard = CursorRestoreGuard::capture();
    let (scenario_dir, screenshots_dir) = prepare_scenario_dir("scenario-08-pip-interact-automove");

    let mut cfg = isolated_base_config();
    cfg.hover_toolbar.enabled = false;
    cfg.pip.hide_original_window = true;
    cfg.pip.hover_zoom_scale = 1.0;
    cfg.pip.auto_move_avoid_content = false;
    let target_a = TargetProcessGuard::spawn(TargetSpawnSpec {
        title: "LumaPaneE2E-S08-PipSourceA".to_string(),
        bounds: RectI32::new(180, 150, 700, 510),
        state_file: scenario_dir.join("target_a.json"),
        pattern: TargetPatternMode::Standard,
    })
    .expect("spawn target A");
    let hwnd_a = target_a.hwnd();
    assert_eq!(target_a.click_count(), 0);
    let mut harness = ScopedKernelSession::acquire(cfg.clone());

    move_cursor_to(80, 80).expect("park cursor away from PiP spawn corner");

    // Compute NormalizedCropRect framing target A's clickable button area.
    let raw_before = get_window_rect_raw(hwnd_a).expect("raw rect A before PiP");
    let btn_before = target_a.button_screen_rect().expect("button screen rect before PiP");
    let pad = 16;
    let crop_left = (btn_before.left - raw_before.left - pad).max(0) as f32;
    let crop_top = (btn_before.top - raw_before.top - pad).max(0) as f32;
    let crop_right = ((btn_before.right - raw_before.left + pad)
        .min(raw_before.width())) as f32;
    let crop_bottom = ((btn_before.bottom - raw_before.top + pad)
        .min(raw_before.height())) as f32;
    let raw_w_f = raw_before.width().max(1) as f32;
    let raw_h_f = raw_before.height().max(1) as f32;

    let mut crop_norm = NormalizedCropRect {
        x: crop_left / raw_w_f,
        y: crop_top / raw_h_f,
        width: (crop_right - crop_left) / raw_w_f,
        height: (crop_bottom - crop_top) / raw_h_f,
    };
    crop_norm.clamp();

    let crop_for_toggle = crop_norm.clone();
    harness
        .eval_overlay(move |mgr, c, reg| {
            mgr.handle_pip_action(
                hwnd_a,
                PipOverlayAction::Toggle {
                    crop: Some(crop_for_toggle),
                },
                c,
                reg,
            )
        })
        .expect("activate cropped PiP via PipOverlayAction::Toggle");

    let snap = wait_until(
        Duration::from_secs(2),
        Duration::from_millis(35),
        || {
            let s = harness.eval_overlay(move |mgr, _, _| mgr.pip().pip_session_snapshot(hwnd_a))?;
            is_window_visible(s.pip_hwnd).then_some(s)
        },
    )
    .expect("LumaPane.PipHost must be created and visible");

    assert_eq!(get_window_class_name(snap.pip_hwnd), PIP_HOST_CLASS_NAME);
    assert!(
        is_window_visible(hwnd_a),
        "original window A must remain IsWindowVisible == true (parked off-center, never frozen via SW_HIDE)"
    );

    let mut pip_affinity = 0_u32;
    unsafe {
        GetWindowDisplayAffinity(hwnd_from_id(snap.pip_hwnd), &mut pip_affinity)
            .expect("GetWindowDisplayAffinity(pip_hwnd)");
    }
    assert_eq!(pip_affinity, WDA_NONE.0);

    let shot_pip = screenshots_dir.join("08-pip-cropped-window.png");
    capture_and_save_desktop_png(expand_rect_clamped(snap.base_rect, 28), &shot_pip)
        .expect("save 08-pip-cropped-window.png");

    // Enable Interact mode and send a real physical click onto the mapped shrunken button coordinate!
    harness
        .kernel()
        .act_on_window(hwnd_a, WindowAction::TogglePipInteract)
        .expect("TogglePipInteract on A");

    let interact_snap = wait_until(
        Duration::from_secs(2),
        Duration::from_millis(30),
        || {
            let s = harness.eval_overlay(move |mgr, _, _| mgr.pip().pip_session_snapshot(hwnd_a))?;
            s.interact_enabled.then_some(s)
        },
    )
    .expect("PiP session must enter interact_enabled = true");

    let parked_raw = get_window_rect_raw(hwnd_a).expect("parked raw rect A");
    let parked_btn = target_a.button_screen_rect().expect("parked button screen rect");
    let btn_off_x = (parked_btn.left + parked_btn.width() / 2) - parked_raw.left;
    let btn_off_y = (parked_btn.top + parked_btn.height() / 2) - parked_raw.top;

    let crop_px = compute_crop_pixel_rect(
        interact_snap.source_size.0,
        interact_snap.source_size.1,
        interact_snap.crop_rect.clone(),
    );

    let mut pip_client_rc = windows::Win32::Foundation::RECT::default();
    unsafe {
        GetClientRect(hwnd_from_id(interact_snap.pip_hwnd), &mut pip_client_rc)
            .expect("GetClientRect(pip_hwnd)");
    }
    let pip_cw = pip_client_rc.right.max(1);
    let pip_ch = pip_client_rc.bottom.max(1);

    let pip_cx = ((((btn_off_x - crop_px.left) as f64) / (crop_px.width().max(1) as f64))
        * (pip_cw as f64))
        .round() as i32;
    let pip_cy = ((((btn_off_y - crop_px.top) as f64) / (crop_px.height().max(1) as f64))
        * (pip_ch as f64))
        .round() as i32;

    let inv_check = inverse_map_pip_to_source(
        (pip_cx, pip_cy),
        (pip_cw, pip_ch),
        crop_px,
        parked_raw,
    );
    assert!(
        parked_btn.contains_point(inv_check.target_screen_x, inv_check.target_screen_y),
        "inverse_map_pip_to_source({pip_cx}, {pip_cy}) -> ({}, {}) must fall inside button {parked_btn:?}",
        inv_check.target_screen_x,
        inv_check.target_screen_y
    );

    let (pip_click_sx, pip_click_sy) =
        client_point_to_screen(interact_snap.pip_hwnd, pip_cx, pip_cy)
            .expect("client_point_to_screen(pip_hwnd)");

    send_physical_mouse_click(pip_click_sx, pip_click_sy, PhysicalMouseButton::Left)
        .expect("click mapped button coordinate inside shrunken PipHost");

    let pip_clicked = wait_until(
        Duration::from_secs(2),
        Duration::from_millis(30),
        || (target_a.click_count() == 1).then_some(()),
    );
    assert!(
        pip_clicked.is_some(),
        "clicking mapped PiP coordinate ({pip_click_sx}, {pip_click_sy}) in Interact mode must increment target A click_count to 1"
    );

    // Part B: Verify Auto-Move content-density whitespace avoidance (`pip.auto_move_avoid_content = true`).
    let work_rect = get_monitor_bounds_for_hwnd(interact_snap.pip_hwnd)
        .map(|m| m.work_rect)
        .unwrap_or_else(|_| get_virtual_screen_bounds());
    let work_mid_x = work_rect.left + work_rect.width() / 2;

    // Spawn a full-work-area controlled backdrop with pure #F8FAFC whitespace on the left half
    // and high-edge-density black/white checkerboard stripes on the right half.
    let _density_backdrop = TargetProcessGuard::spawn(TargetSpawnSpec {
        title: "LumaPaneE2E-S08B-AutoMoveBackdrop".to_string(),
        bounds: work_rect,
        state_file: scenario_dir.join("automove_backdrop.json"),
        pattern: TargetPatternMode::RightDenseLeftClean,
    })
    .expect("spawn split-density backdrop window");
    assert!(
        activate_window_foreground(_density_backdrop.hwnd()),
        "split-density backdrop must sit unobstructed above host windows"
    );
    sleep_pumping(Duration::from_millis(80));

    // Position the active WDA_EXCLUDEFROMCAPTURE PiP window onto the dense right half.
    let dense_start_x = work_rect
        .right
        .saturating_sub(interact_snap.base_rect.width())
        .saturating_sub(24)
        .max(work_mid_x + 20);
    let dense_start_y = work_rect.top + 24;
    harness
        .eval_overlay(move |mgr, _, _| {
            mgr.pip_mut()
                .set_pip_window_position(hwnd_a, dense_start_x, dense_start_y)
        })
        .expect("position PiP window over dense right half");

    // Enable capture exclusion (`allow_screen_capture = false`) so DesktopDensitySampler sees straight through PipHost.
    cfg.general.allow_screen_capture = false;
    harness.update_config(cfg.clone());

    let excluded_ok = wait_until(Duration::from_secs(2), Duration::from_millis(30), || {
        let mut aff = 0_u32;
        unsafe {
            GetWindowDisplayAffinity(hwnd_from_id(interact_snap.pip_hwnd), &mut aff).ok()?;
        }
        (aff == WDA_EXCLUDEFROMCAPTURE.0).then_some(())
    });
    assert!(
        excluded_ok.is_some(),
        "PipHost must switch to WDA_EXCLUDEFROMCAPTURE when allow_screen_capture = false"
    );

    // Park cursor well outside the 20px hover-freeze guard around PipHost.
    move_cursor_to(work_mid_x, work_rect.bottom - 8)
        .expect("park cursor outside Auto-Move hover guard");
    sleep_pumping(Duration::from_millis(120));

    cfg.pip.auto_move_avoid_content = true;
    harness.update_config(cfg);

    let relocated_snap = wait_until(
        Duration::from_millis(3_000),
        Duration::from_millis(45),
        || {
            let (s_opt, sliding) = harness.eval_overlay(move |mgr, _, _| {
                (
                    mgr.pip().pip_session_snapshot(hwnd_a),
                    mgr.auto_move().has_active_slides(),
                )
            });
            let s = s_opt?;
            (!sliding && s.base_rect.left < work_mid_x).then_some(s)
        },
    )
    .expect("Auto-Move must slide PiP window away from dense right-half checkerboard onto clean left-half whitespace");

    let shot_automove = screenshots_dir.join("08b-pip-automove-whitespace.png");
    {
        let _cap_guard =
            ScopedCaptureAffinityGuard::temporarily_allow_capture(relocated_snap.pip_hwnd)
                .expect("temporarily allow capture of relocated PipHost");
        capture_and_save_desktop_png(
            expand_rect_clamped(relocated_snap.base_rect, 48),
            &shot_automove,
        )
        .expect("save 08b-pip-automove-whitespace.png");
    }

    log_e2e_line(&format!(
        "Scenario 8: Cropped PiP keep-alive + Interact mapped click (clicks=1) + Auto-Move slide ({dense_start_x} -> {}) verified -> {}",
        relocated_snap.base_rect.left,
        shot_pip.display()
    ));
}

#[test]
fn scenario_09_d3d11_composable_filters_acrylic_backdrop_and_spotlight_e2e() {
    let _suite_lock = DESKTOP_SUITE_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _cursor_guard = CursorRestoreGuard::capture();
    let (scenario_dir, screenshots_dir) = prepare_scenario_dir("scenario-09-filters-and-focus");

    let mut cfg = isolated_base_config();
    cfg.hover_toolbar.enabled = false;
    cfg.filters.dark_smart_preserve_images = true;
    cfg.filters.dark_auto_exempt_native_dark = true;
    cfg.spotlight.default_shape = SpotlightShape::Circle;
    let bounds_a = RectI32::new(160, 130, 680, 490);
    let target_a = TargetProcessGuard::spawn(TargetSpawnSpec {
        title: "LumaPaneE2E-S09-ShaderSurfaceA".to_string(),
        bounds: bounds_a,
        state_file: scenario_dir.join("target_a.json"),
        pattern: TargetPatternMode::Standard,
    })
    .expect("spawn target A");
    let hwnd_a = target_a.hwnd();
    let harness = ScopedKernelSession::acquire(cfg.clone());

    move_cursor_to(bounds_a.right + 100, bounds_a.bottom + 100)
        .expect("park cursor outside shader target A");
    assert!(
        activate_window_foreground(hwnd_a),
        "shader target A must sit unobstructed in the foreground"
    );
    sleep_pumping(Duration::from_millis(160));

    let ext_init = get_extended_frame_bounds(hwnd_a).expect("extended frame bounds A");
    let win_w = ext_init.width().max(520);
    let win_h = ext_init.height().max(360);
    let work = get_monitor_bounds_for_hwnd(hwnd_a)
        .map(|m| m.work_rect)
        .unwrap_or_else(|_| get_virtual_screen_bounds());
    let candidate_origins = [
        (bounds_a.left, bounds_a.top),
        ((work.right - win_w - 60).max(work.left + 20), work.top + 40),
        (work.left + 40, (work.bottom - win_h - 60).max(work.top + 40)),
        (
            (work.right - win_w - 60).max(work.left + 20),
            (work.bottom - win_h - 60).max(work.top + 40),
        ),
        (
            work.left + (work.width() - win_w).max(0) / 2,
            work.top + (work.height() - win_h).max(0) / 2,
        ),
    ];

    for &(cand_x, cand_y) in &candidate_origins {
        unsafe {
            let _ = SetWindowPos(
                target_a.raw_hwnd(),
                HWND_TOP,
                cand_x,
                cand_y,
                0,
                0,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE,
            );
        }
        sleep_pumping(Duration::from_millis(80));
        let Ok(c_rect) = client_rect_to_screen(hwnd_a, TARGET_CRIMSON_SAMPLE_CLIENT_RECT) else {
            continue;
        };
        let Ok(w_rect) = client_rect_to_screen(hwnd_a, TARGET_PURE_WHITE_SAMPLE_CLIENT_RECT) else {
            continue;
        };
        let is_unobstructed = [c_rect, w_rect].into_iter().all(|rc| {
            let pt = windows::Win32::Foundation::POINT {
                x: (rc.left + rc.right) / 2,
                y: (rc.top + rc.bottom) / 2,
            };
            let hit = unsafe { windows::Win32::UI::WindowsAndMessaging::WindowFromPoint(pt) };
            let root = unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetAncestor(
                    hit,
                    windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
                )
            };
            lumapane_win32::id_from_hwnd(root) == hwnd_a
        });
        if is_unobstructed {
            break;
        }
    }

    let ext_a = get_extended_frame_bounds(hwnd_a).expect("extended frame bounds A");
    let _ = move_cursor_to(ext_a.right + 100, ext_a.bottom + 100);
    let white_screen_rect =
        client_rect_to_screen(hwnd_a, TARGET_PURE_WHITE_SAMPLE_CLIENT_RECT)
            .expect("white sample screen rect");
    let crimson_screen_rect =
        client_rect_to_screen(hwnd_a, TARGET_CRIMSON_SAMPLE_CLIENT_RECT)
            .expect("crimson sample screen rect");
    let emerald_screen_rect =
        client_rect_to_screen(hwnd_a, TARGET_EMERALD_SAMPLE_CLIENT_RECT)
            .expect("emerald sample screen rect");

    // 1. Sample baseline screen pixels via GetDC(NULL) + BitBlt after DWM open animation settles.
    let mut last_debug = String::new();
    let (_baseline_capture, base_white, base_crimson, base_emerald) = wait_until(
        Duration::from_secs(3),
        Duration::from_millis(80),
        || {
            unsafe {
                let _ = InvalidateRect(target_a.raw_hwnd(), None, BOOL(1));
                let _ = UpdateWindow(target_a.raw_hwnd());
            }
            sleep_pumping(Duration::from_millis(60));
            let img = CapturedDesktopImage::capture_screen_rect(ext_a).ok()?;
            let w_stats = img.sample_sub_rect(white_screen_rect).ok()?;
            let c_stats = img.sample_sub_rect(crimson_screen_rect).ok()?;
            let e_stats = img.sample_sub_rect(emerald_screen_rect).ok()?;
            last_debug = format!(
                "ext={ext_a:?} w={w_stats:?} c={c_stats:?} e={e_stats:?}"
            );
            (w_stats.avg_r > 240.0
                && w_stats.avg_g > 240.0
                && w_stats.avg_b > 240.0
                && c_stats.avg_chroma_255 > 100.0
                && e_stats.avg_chroma_255 > 80.0)
                .then_some((img, w_stats, c_stats, e_stats))
        },
    )
    .unwrap_or_else(|| {
        panic!("baseline unobstructed target A must settle: {last_debug}")
    });

    assert!(
        base_white.avg_r > 240.0 && base_white.avg_g > 240.0 && base_white.avg_b > 240.0,
        "baseline #FFFFFF region must measure R,G,B > 240, got {base_white:?}"
    );
    assert!(
        base_crimson.avg_chroma_255 > 100.0 && base_crimson.avg_r > base_crimson.avg_g + 100.0,
        "baseline crimson image tile must have high chroma > 100 and dominant R, got {base_crimson:?}"
    );
    assert!(
        base_emerald.avg_chroma_255 > 80.0 && base_emerald.avg_g > base_emerald.avg_r + 100.0,
        "baseline emerald image tile must have high chroma and dominant G, got {base_emerald:?}"
    );

    // 2. Enable Smart Dark filter (WindowFilterToggleKind::SmartDark).
    harness
        .kernel()
        .act_on_window(hwnd_a, WindowAction::SetDark(true))
        .expect("SetDark(true) on target A");

    let filter_hwnd = wait_until(
        Duration::from_secs(3),
        Duration::from_millis(40),
        || {
            let fh = harness.eval_overlay(move |mgr, _, _| {
                mgr.filters()
                    .and_then(|f| f.filter_overlay_hwnd_for(hwnd_a))
            })?;
            is_window_visible(fh).then_some(fh)
        },
    )
    .expect("LumaPane.FilterOverlay must become visible for Smart Dark");

    assert_eq!(
        get_window_class_name(filter_hwnd),
        FILTER_OVERLAY_CLASS_NAME
    );

    // Trigger target repaint so WGC emits fresh frames and poll real DWM-composited desktop pixels!
    let (dark_capture, dark_white, dark_crimson, dark_emerald) = wait_until(
        Duration::from_secs(4),
        Duration::from_millis(140),
        || {
            unsafe {
                let _ = InvalidateRect(target_a.raw_hwnd(), None, BOOL(1));
                let _ = UpdateWindow(target_a.raw_hwnd());
            }
            sleep_pumping(Duration::from_millis(90));

            let img = CapturedDesktopImage::capture_screen_rect(ext_a).ok()?;
            let w_stats = img.sample_sub_rect(white_screen_rect).ok()?;
            let c_stats = img.sample_sub_rect(crimson_screen_rect).ok()?;
            let e_stats = img.sample_sub_rect(emerald_screen_rect).ok()?;
            (w_stats.avg_luma_255 < 90.0).then_some((img, w_stats, c_stats, e_stats))
        },
    )
    .expect("Smart Dark LumaPane.FilterOverlay must invert #FFFFFF background luminance below 90");

    let dark_shot = screenshots_dir.join("09a-smart-dark-shader.png");
    dark_capture
        .save_png(&dark_shot)
        .expect("save 09a-smart-dark-shader.png");

    assert!(
        dark_white.avg_luma_255 < 90.0,
        "Smart Dark #FFFFFF region luminance must drop from {:.1} to < 90.0, got {:.1}",
        base_white.avg_luma_255,
        dark_white.avg_luma_255
    );
    assert!(
        dark_crimson.avg_r > dark_crimson.avg_g + 80.0
            && dark_crimson.avg_r > dark_crimson.avg_b + 60.0,
        "Smart Dark must preserve vivid crimson dominant R hue (not invert to cyan), got {dark_crimson:?}"
    );
    assert!(
        dark_emerald.avg_g > dark_emerald.avg_r + 80.0
            && dark_emerald.avg_g > dark_emerald.avg_b + 25.0,
        "Smart Dark must preserve vivid emerald dominant G hue (not invert to magenta), got {dark_emerald:?}"
    );

    // 3. Switch to composable PaperTint + Monochrome (warm E-Ink grayscale) at 60fps with zero host alpha downgrade!
    harness
        .kernel()
        .act_on_window(
            hwnd_a,
            WindowAction::SetWindowShaderEffects(WindowShaderEffects {
                smart_dark: false,
                monochrome: true,
                paper_tint: true,
                dimmer: false,
            }),
        )
        .expect("SetWindowShaderEffects(PaperTint + Monochrome) on target A");

    let paper_hwnd = wait_until(
        Duration::from_secs(3),
        Duration::from_millis(40),
        || {
            let fh = harness.eval_overlay(move |mgr, _, _| {
                mgr.filters().and_then(|f| {
                    let eff = f.active_effects_for(hwnd_a);
                    (eff.paper_tint && eff.monochrome)
                        .then(|| f.filter_overlay_hwnd_for(hwnd_a))
                        .flatten()
                })
            })?;
            is_window_visible(fh).then_some(fh)
        },
    )
    .expect("LumaPane.FilterOverlay must stay visible for composable PaperTint + Monochrome");

    assert!(is_valid_window(paper_hwnd) && is_window_visible(paper_hwnd));
    let paper_ex = query_window_ex_style(paper_hwnd);
    assert_ne!(paper_ex & WS_EX_TRANSPARENT.0, 0);
    assert_ne!(paper_ex & WS_EX_NOACTIVATE.0, 0);
    assert_ne!(
        query_layered_alpha(hwnd_a),
        Some(26),
        "Composable shader filters must never downgrade host window alpha"
    );

    let (paper_capture, paper_white, paper_crimson, paper_emerald) = wait_until(
        Duration::from_secs(4),
        Duration::from_millis(140),
        || {
            unsafe {
                let _ = InvalidateRect(target_a.raw_hwnd(), None, BOOL(1));
                let _ = UpdateWindow(target_a.raw_hwnd());
            }
            sleep_pumping(Duration::from_millis(90));

            let img =
                CapturedDesktopImage::capture_screen_rect(expand_rect_clamped(ext_a, 16)).ok()?;
            let w_stats = img.sample_sub_rect(white_screen_rect).ok()?;
            let c_stats = img.sample_sub_rect(crimson_screen_rect).ok()?;
            let e_stats = img.sample_sub_rect(emerald_screen_rect).ok()?;
            (w_stats.avg_luma_255 > 130.0 && c_stats.avg_chroma_255 < 45.0)
                .then_some((img, w_stats, c_stats, e_stats))
        },
    )
    .expect("PaperTint + Monochrome must render warm paper luminance (> 130) and desaturate crimson");

    assert!(
        paper_white.avg_r >= paper_white.avg_b,
        "PaperTint white region must stay warm (R >= B), got {paper_white:?}"
    );
    assert!(
        paper_emerald.avg_chroma_255 < 45.0,
        "Monochrome E-Ink must desaturate vivid emerald block, got {paper_emerald:?}"
    );

    let paper_shot = screenshots_dir.join("09b-paper-eink-shader.png");
    paper_capture
        .save_png(&paper_shot)
        .expect("save 09b-paper-eink-shader.png");

    // 4. Switch to True Acrylic (exclusive with shader filters) over a vivid colorful background
    //    window so we can capture and verify real live DWM Gaussian blur + luminous glass tones!
    let bg_bounds = RectI32::new(
        (ext_a.left - 48).max(work.left),
        (ext_a.top - 36).max(work.top),
        (ext_a.right + 48).min(work.right),
        (ext_a.bottom + 36).min(work.bottom),
    );
    let target_bg = TargetProcessGuard::spawn(TargetSpawnSpec {
        title: "LumaPaneE2E-S09-ColorfulBackdrop".to_string(),
        bounds: bg_bounds,
        state_file: scenario_dir.join("target_bg.json"),
        pattern: TargetPatternMode::Standard,
    })
    .expect("spawn colorful background target");
    sleep_pumping(Duration::from_millis(120));
    unsafe {
        let _ = SetWindowPos(
            target_bg.raw_hwnd(),
            target_a.raw_hwnd(),
            0,
            0,
            0,
            0,
            windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                | SWP_NOACTIVATE,
        );
    }
    sleep_pumping(Duration::from_millis(120));

    harness
        .kernel()
        .act_on_window(
            hwnd_a,
            WindowAction::SetWindowFilter(WindowFilterToggleKind::Acrylic, true),
        )
        .expect("SetWindowFilter(Acrylic, true)");

    let backdrop_hwnd = wait_until(
        Duration::from_secs(3),
        Duration::from_millis(40),
        || {
            harness
                .eval_overlay(move |mgr, _, _| {
                    let shader_cleared = mgr
                        .filters()
                        .is_none_or(|f| !f.active_effects_for(hwnd_a).is_any_active());
                    shader_cleared
                        .then(|| mgr.acrylic().backdrop_hwnd_for(hwnd_a))
                        .flatten()
                })
                .filter(|&bh| is_window_visible(bh))
        },
    )
    .expect("LumaPane.AcrylicBackdrop must appear directly behind target A and clear shader overlay");

    assert_eq!(
        query_layered_alpha(hwnd_a),
        Some(percent_to_alpha(cfg.filters.acrylic_opacity_percent)),
        "True Acrylic must apply configured host alpha via WindowStateRegistry"
    );
    assert!(
        is_window_ordered_behind(hwnd_a, backdrop_hwnd),
        "LumaPane.AcrylicBackdrop must sit strictly behind target window"
    );
    sleep_pumping(Duration::from_millis(180));

    let acrylic_capture_rect = expand_rect_clamped(ext_a, 44);
    let acrylic_light_shot = screenshots_dir.join("09c-acrylic-frosted-light.png");
    let acrylic_light_img = CapturedDesktopImage::capture_screen_rect(acrylic_capture_rect)
        .expect("capture 09c-acrylic-frosted-light.png");
    acrylic_light_img
        .save_png(&acrylic_light_shot)
        .expect("save 09c-acrylic-frosted-light.png");

    // Capture AuroraBlue and FrostedDark at 62% opacity to showcase luminous frosted glass transmission.
    let mut cfg_aurora = cfg.clone();
    cfg_aurora.filters.acrylic_tone = lumapane_core::AcrylicTone::AuroraBlue;
    cfg_aurora.filters.acrylic_opacity_percent = 62;
    harness
        .kernel()
        .update_config(Arc::new(cfg_aurora.clone()))
        .expect("update_config AuroraBlue");
    sleep_pumping(Duration::from_millis(220));
    let acrylic_aurora_shot = screenshots_dir.join("09d-acrylic-aurora-blue.png");
    let acrylic_aurora_img = CapturedDesktopImage::capture_screen_rect(acrylic_capture_rect)
        .expect("capture 09d-acrylic-aurora-blue.png");
    acrylic_aurora_img
        .save_png(&acrylic_aurora_shot)
        .expect("save 09d-acrylic-aurora-blue.png");

    let mut cfg_dark_glass = cfg_aurora;
    cfg_dark_glass.filters.acrylic_tone = lumapane_core::AcrylicTone::FrostedDark;
    harness
        .kernel()
        .update_config(Arc::new(cfg_dark_glass))
        .expect("update_config FrostedDark");
    sleep_pumping(Duration::from_millis(220));
    let acrylic_dark_shot = screenshots_dir.join("09e-acrylic-frosted-dark.png");
    let acrylic_dark_img = CapturedDesktopImage::capture_screen_rect(acrylic_capture_rect)
        .expect("capture 09e-acrylic-frosted-dark.png");
    acrylic_dark_img
        .save_png(&acrylic_dark_shot)
        .expect("save 09e-acrylic-frosted-dark.png");

    // Restore original config before Spotlight assertion.
    harness
        .kernel()
        .update_config(Arc::new(cfg.clone()))
        .expect("restore baseline config");
    drop(target_bg);

    // Stack Focus Spotlight on top of Acrylic cleanly.
    harness
        .kernel()
        .act_on_window(hwnd_a, WindowAction::SetSpotlight(true))
        .expect("SetSpotlight(true) stacked with Acrylic");

    let spot_hwnd = wait_until(
        Duration::from_secs(3),
        Duration::from_millis(40),
        || {
            harness
                .eval_overlay(move |mgr, _, _| {
                    mgr.spotlight().pool().window_surface_hwnd_for(hwnd_a)
                })
                .filter(|&sh| is_window_visible(sh))
        },
    )
    .expect("Window Spotlight surface must become visible alongside Acrylic");

    let spot_ex = query_window_ex_style(spot_hwnd);
    assert_ne!(spot_ex & WS_EX_TRANSPARENT.0, 0);
    assert_ne!(spot_ex & WS_EX_NOACTIVATE.0, 0);

    harness
        .kernel()
        .act_on_window(hwnd_a, WindowAction::Restore)
        .expect("Restore target A");

    log_e2e_line(&format!(
        "Scenario 9: SmartDark white luma {:.1}->{:.1}, Paper+EInk white R={:.1}/B={:.1}, crimson chroma={:.1}; Acrylic backdrop={backdrop_hwnd} behind {hwnd_a}; Spotlight={spot_hwnd} -> {}, {}, {}, {}, {}",
        base_white.avg_luma_255,
        dark_white.avg_luma_255,
        paper_white.avg_r,
        paper_white.avg_b,
        paper_crimson.avg_chroma_255,
        dark_shot.display(),
        paper_shot.display(),
        acrylic_light_shot.display(),
        acrylic_aurora_shot.display(),
        acrylic_dark_shot.display(),
    ));
}

#[test]
fn scenario_10_saved_app_profile_auto_apply_untop_all_macro_and_terminate_process_crash_recovery() {
    let _suite_lock = DESKTOP_SUITE_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _cursor_guard = CursorRestoreGuard::capture();
    let (scenario_dir, screenshots_dir) = prepare_scenario_dir("scenario-10-rules-crash-recovery");

    // =========================================================================
    // Part A: SavedAppProfile Auto-Apply (TopMost + 80% Opacity) & UntopAll Macro
    // =========================================================================
    {
        let part_a_dir = scenario_dir.join("part-a");
        let mut cfg = isolated_base_config();
        cfg.hover_toolbar.enabled = false;
        cfg.app_rules.saved_profiles.push(SavedAppProfile {
            id: "e2e-auto-topmost-80".to_string(),
            enabled: true,
            exe_name: "lumapane_test_target.exe".to_string(),
            topmost: Some(true),
            opacity_percent: Some(80),
            ..SavedAppProfile::default()
        });

        let harness = ScopedKernelSession::acquire(cfg);
        let expected_alpha_80 = percent_to_alpha(80); // 204
        assert_eq!(expected_alpha_80, 204);

        let target_1 = TargetProcessGuard::spawn(TargetSpawnSpec {
            title: "LumaPaneE2E-S10A-Auto1".to_string(),
            bounds: RectI32::new(140, 130, 620, 450),
            state_file: part_a_dir.join("target_1.json"),
            pattern: TargetPatternMode::Standard,
        })
        .expect("spawn target 1");

        let target_2 = TargetProcessGuard::spawn(TargetSpawnSpec {
            title: "LumaPaneE2E-S10A-Auto2".to_string(),
            bounds: RectI32::new(650, 130, 1130, 450),
            state_file: part_a_dir.join("target_2.json"),
            pattern: TargetPatternMode::Standard,
        })
        .expect("spawn target 2");

        let h1 = target_1.hwnd();
        let h2 = target_2.hwnd();

        let both_auto_applied = wait_until(
            Duration::from_secs(3),
            Duration::from_millis(35),
            || {
                let t1_ok = (query_window_ex_style(h1) & WS_EX_TOPMOST.0) != 0
                    && query_layered_alpha(h1) == Some(expected_alpha_80);
                let t2_ok = (query_window_ex_style(h2) & WS_EX_TOPMOST.0) != 0
                    && query_layered_alpha(h2) == Some(expected_alpha_80);
                (t1_ok && t2_ok).then_some(())
            },
        );
        assert!(
            both_auto_applied.is_some(),
            "SavedAppProfile must automatically apply WS_EX_TOPMOST and alpha=204 (80%) to both spawned targets"
        );

        harness
            .kernel()
            .run_batch_macro(BatchMacroAction::UntopAll)
            .expect("run BatchMacroAction::UntopAll");

        let both_untopped = wait_until(
            Duration::from_secs(2),
            Duration::from_millis(30),
            || {
                let t1_untop = (query_window_ex_style(h1) & WS_EX_TOPMOST.0) == 0;
                let t2_untop = (query_window_ex_style(h2) & WS_EX_TOPMOST.0) == 0;
                let no_borders = find_visible_windows_by_class(
                    "LumaPane.TopmostBorder",
                    Some(std::process::id()),
                )
                .is_empty();
                (t1_untop && t2_untop && no_borders).then_some(())
            },
        );
        assert!(
            both_untopped.is_some(),
            "BatchMacroAction::UntopAll must simultaneously clear WS_EX_TOPMOST across both targets"
        );
    }

    // =========================================================================
    // Part B: Real lumapane.exe TerminateProcess Hard-Kill & Startup Ledger Recovery
    // =========================================================================
    shutdown_shared_resident_kernel();
    {
        let crash_dir = scenario_dir.join("part-b-crash");
        let crash_data_dir = crash_dir.join("data");
        let crash_wv2_dir = crash_dir.join("webview2");
        let ledger_path = crash_data_dir.join("recovery_ledger.json");
        let config_path = crash_data_dir.join("config.json");

        let mut crash_cfg = isolated_base_config();
        crash_cfg.hover_toolbar.enabled = false;
        crash_cfg.app_rules.saved_profiles.push(SavedAppProfile {
            id: "e2e-crash-ghost-60".to_string(),
            enabled: true,
            exe_name: "lumapane_test_target.exe".to_string(),
            click_through: Some(true),
            opacity_percent: Some(60),
            ..SavedAppProfile::default()
        });

        let mut daemon1 = DaemonProcessGuard::spawn_isolated(
            crash_data_dir.clone(),
            crash_wv2_dir.clone(),
            Some(&crash_cfg),
        )
        .expect("launch real lumapane.exe #1 before simulated crash");
        let daemon1_pid = daemon1.pid();

        let crash_target = TargetProcessGuard::spawn(TargetSpawnSpec {
            title: "LumaPaneE2E-S10B-CrashVictim".to_string(),
            bounds: RectI32::new(200, 160, 720, 520),
            state_file: crash_dir.join("crash_victim.json"),
            pattern: TargetPatternMode::Standard,
        })
        .expect("spawn crash victim target");
        let victim_hwnd = crash_target.hwnd();

        let locked_and_ledgered = wait_until(
            Duration::from_secs(4),
            Duration::from_millis(40),
            || {
                let is_ghost = (query_window_ex_style(victim_hwnd) & WS_EX_TRANSPARENT.0) != 0;
                if !is_ghost || !ledger_path.is_file() {
                    return None;
                }
                let ledger = RecoveryLedgerStore::new(ledger_path.clone())
                    .load_or_empty()
                    .ok()?;
                ledger.get_hwnd(victim_hwnd.as_i64()).is_some().then_some(())
            },
        );
        assert!(
            locked_and_ledgered.is_some(),
            "lumapane.exe #1 must apply WS_EX_TRANSPARENT to target and persist recovery_ledger.json entry"
        );

        // Hard-kill lumapane.exe #1 via Win32 TerminateProcess (simulating power loss / crash)!
        daemon1
            .hard_terminate_now()
            .expect("hard-kill lumapane.exe #1 via Win32 TerminateProcess");
        assert!(
            !is_process_alive(daemon1_pid),
            "lumapane.exe #1 must have exited immediately after TerminateProcess"
        );
        assert_ne!(
            query_window_ex_style(victim_hwnd) & WS_EX_TRANSPARENT.0,
            0,
            "target window must remain stranded with WS_EX_TRANSPARENT immediately after daemon TerminateProcess"
        );

        // Overwrite config.json with clean baseline config (no auto-click-through rule) while
        // keeping recovery_ledger.json intact on disk, then relaunch lumapane.exe #2!
        let mut clean_relaunch_cfg = isolated_base_config();
        clean_relaunch_cfg.hover_toolbar.enabled = false;
        atomic_write_json(&config_path, &clean_relaunch_cfg)
            .expect("overwrite config.json with clean baseline before relaunch");
        assert!(
            ledger_path.is_file(),
            "recovery_ledger.json must remain intact before daemon #2 startup reconciliation"
        );

        let mut daemon2 =
            DaemonProcessGuard::spawn_isolated(crash_data_dir, crash_wv2_dir, None)
                .expect("relaunch real lumapane.exe #2 to reconcile crash ledger");

        let reconciled = wait_until(
            Duration::from_secs(4),
            Duration::from_millis(40),
            || ((query_window_ex_style(victim_hwnd) & WS_EX_TRANSPARENT.0) == 0).then_some(()),
        );
        assert!(
            reconciled.is_some(),
            "reconcile_crash_ledger_on_startup in lumapane.exe #2 must automatically strip WS_EX_TRANSPARENT"
        );

        // Prove 100% restored normal clickability with a real physical mouse click!
        assert!(activate_window_foreground(victim_hwnd));
        let btn = crash_target
            .button_screen_rect()
            .expect("victim button screen rect");
        assert_eq!(crash_target.click_count(), 0);

        send_physical_mouse_click(
            btn.left + btn.width() / 2,
            btn.top + btn.height() / 2,
            PhysicalMouseButton::Left,
        )
        .expect("send physical left-click onto recovered target button");

        let clicked_after_recovery = wait_until(
            Duration::from_secs(2),
            Duration::from_millis(30),
            || (crash_target.click_count() == 1).then_some(()),
        );
        assert!(
            clicked_after_recovery.is_some(),
            "recovered target window must accept normal physical mouse clicks (click_count == 1)"
        );

        let shot_path = screenshots_dir.join("10-crash-recovery-restored.png");
        let victim_bounds =
            get_extended_frame_bounds(victim_hwnd).expect("recovered target bounds");
        capture_and_save_desktop_png(expand_rect_clamped(victim_bounds, 20), &shot_path)
            .expect("save 10-crash-recovery-restored.png");

        daemon2
            .invoke_graceful_quit(Duration::from_secs(6))
            .expect("graceful lumapane.exe #2 --quit");
        log_e2e_line(&format!(
            "Scenario 10: SavedAppProfile auto-apply + UntopAll + TerminateProcess crash-ledger recovery (clicks=1) verified -> {}",
            shot_path.display()
        ));
    }
}

fn save_wgc_monitor_crop_png(
    crop_rect: RectI32,
    out_path: &std::path::Path,
) -> Result<(u32, u32, f32, f32, f32, usize), String> {
    use lumapane_overlay::d3d_pipeline::D3d11Context;
    use std::time::Instant;
    use windows::core::{factory, Interface};
    use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
    use windows::Graphics::DirectX::DirectXPixelFormat;
    use windows::Win32::Graphics::Direct3D11::{ID3D11Texture2D, D3D11_BOX, D3D11_TEXTURE2D_DESC};
    use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
    use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
    use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

    let d3d = D3d11Context::new().map_err(|e| format!("D3d11Context::new: {e}"))?;
    let hmon = unsafe {
        MonitorFromPoint(
            windows::Win32::Foundation::POINT {
                x: crop_rect.left.max(0),
                y: crop_rect.top.max(0),
            },
            MONITOR_DEFAULTTOPRIMARY,
        )
    };
    let interop: IGraphicsCaptureItemInterop =
        factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| format!("factory<IGraphicsCaptureItemInterop>: {e}"))?;
    let item: GraphicsCaptureItem = unsafe { interop.CreateForMonitor(hmon) }
        .map_err(|e| format!("CreateForMonitor: {e}"))?;
    let size = item.Size().map_err(|e| format!("item.Size: {e}"))?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        d3d.winrt_device(),
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        1,
        size,
    )
    .map_err(|e| format!("CreateFreeThreaded: {e}"))?;
    let session = pool
        .CreateCaptureSession(&item)
        .map_err(|e| format!("CreateCaptureSession: {e}"))?;
    let _ = session.SetIsBorderRequired(false);
    let _ = session.SetIsCursorCaptureEnabled(false);
    session
        .StartCapture()
        .map_err(|e| format!("StartCapture: {e}"))?;

    let mut captured_frame = None;
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if let Ok(frame) = pool.TryGetNextFrame() {
            captured_frame = Some(frame);
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let frame = captured_frame.ok_or_else(|| "WGC monitor frame timed out".to_string())?;
    let surf = frame.Surface().map_err(|e| format!("frame.Surface: {e}"))?;
    let access: IDirect3DDxgiInterfaceAccess =
        surf.cast().map_err(|e| format!("cast DXGI access: {e}"))?;
    let tex: ID3D11Texture2D = unsafe { access.GetInterface() }
        .map_err(|e| format!("GetInterface<ID3D11Texture2D>: {e}"))?;

    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { tex.GetDesc(&mut desc) };
    let mon_w = desc.Width as i32;
    let mon_h = desc.Height as i32;
    let cl = crop_rect.left.clamp(0, mon_w.saturating_sub(1));
    let ct = crop_rect.top.clamp(0, mon_h.saturating_sub(1));
    let cr = crop_rect.right.clamp(cl + 1, mon_w);
    let cb = crop_rect.bottom.clamp(ct + 1, mon_h);
    let cw = (cr - cl) as u32;
    let ch = (cb - ct) as u32;

    let crop_gpu = lumapane_overlay::d3d_pipeline::GpuTextureSurface::new(
        &d3d,
        lumapane_overlay::d2d::PixelSize {
            width: cw,
            height: ch,
        },
    )
    .map_err(|e| format!("GpuTextureSurface::new: {e}"))?;
    let src_box = D3D11_BOX {
        left: cl as u32,
        top: ct as u32,
        front: 0,
        right: cr as u32,
        bottom: cb as u32,
        back: 1,
    };
    unsafe {
        d3d.device_context()
            .CopySubresourceRegion(crop_gpu.texture(), 0, 0, 0, 0, &tex, 0, Some(&src_box));
    }
    let bgra = d3d
        .readback_texture_bgra(crop_gpu.texture())
        .map_err(|e| format!("readback_texture_bgra: {e}"))?;
    let _ = frame.Close();
    let _ = session.Close();
    let _ = pool.Close();

    let mut rgba = Vec::with_capacity(bgra.len());
    let mut sum_r = 0.0_f64;
    let mut sum_g = 0.0_f64;
    let mut sum_b = 0.0_f64;
    let mut non_black = 0_usize;
    for px in bgra.as_chunks::<4>().0 {
        let (b, g, r) = (px[0], px[1], px[2]);
        rgba.extend_from_slice(&[r, g, b, 255]);
        sum_r += f64::from(r);
        sum_g += f64::from(g);
        sum_b += f64::from(b);
        if r > 0 || g > 0 || b > 0 {
            non_black += 1;
        }
    }
    let n = ((cw * ch) as f64).max(1.0);
    let file = std::fs::File::create(out_path).map_err(|e| format!("create png: {e}"))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), cw, ch);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| format!("png header: {e}"))?;
    writer
        .write_image_data(&rgba)
        .map_err(|e| format!("png write: {e}"))?;

    Ok((
        cw,
        ch,
        (sum_r / n) as f32,
        (sum_g / n) as f32,
        (sum_b / n) as f32,
        non_black,
    ))
}

unsafe extern "system" fn visual_probe_colorful_bg_wnd_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::{COLORREF, LRESULT};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, SetBkMode,
        SetTextColor, DT_LEFT, DT_NOPREFIX, HGDIOBJ, PAINTSTRUCT, TRANSPARENT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, DestroyWindow, GetClientRect, PostQuitMessage, WM_APP, WM_ERASEBKGND,
        WM_NCDESTROY, WM_PAINT,
    };
    const WM_PROBE_CLOSE: u32 = WM_APP + 333;

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if !hdc.is_invalid() && !hdc.0.is_null() {
                let mut rc = windows::Win32::Foundation::RECT::default();
                let _ = unsafe { GetClientRect(hwnd, &mut rc) };
                let mid_x = (rc.left + rc.right) / 2;

                // Left half: dark VS Code-style panel (#181C24) with colorful syntax lines
                let dark_bg = unsafe { CreateSolidBrush(COLORREF(0x0024_1C18)) };
                let left_rc = windows::Win32::Foundation::RECT {
                    left: rc.left,
                    top: rc.top,
                    right: mid_x,
                    bottom: rc.bottom,
                };
                if !dark_bg.is_invalid() && !dark_bg.0.is_null() {
                    let _ = unsafe { FillRect(hdc, &left_rc, dark_bg) };
                    let _ = unsafe { DeleteObject(HGDIOBJ(dark_bg.0)) };
                }

                // Right half: broad vivid Win11-style color blooms so both luminous glow and
                // wide Gaussian blur diffusion (0px -> 6px -> 14px -> 32px -> 48px) show clearly.
                let colors = [
                    0x00F8_BD38_u32, // #38BDF8 sky blue
                    0x00F7_55A8_u32, // #A855F7 violet
                    0x000B_9EF5_u32, // #F59E0B amber
                    0x005E_3FF4_u32, // #F43F5E coral rose
                ];
                let stripe_w = 90;
                let mut x = mid_x;
                let mut idx = 0_usize;
                while x < rc.right {
                    let stripe_rc = windows::Win32::Foundation::RECT {
                        left: x,
                        top: rc.top,
                        right: (x + stripe_w).min(rc.right),
                        bottom: rc.bottom,
                    };
                    let b = unsafe { CreateSolidBrush(COLORREF(colors[idx % colors.len()])) };
                    if !b.is_invalid() && !b.0.is_null() {
                        let _ = unsafe { FillRect(hdc, &stripe_rc, b) };
                        let _ = unsafe { DeleteObject(HGDIOBJ(b.0)) };
                    }
                    idx += 1;
                    x += stripe_w;
                }

                // Draw crisp bright code lines on the dark left half to test blur sharpness clearly
                unsafe {
                    let _ = SetBkMode(hdc, TRANSPARENT);
                }
                let lines: [(&str, u32); 10] = [
                    ("pub enum WindowFilterKind {", 0x00FF_D27A),
                    ("    SmartDark,", 0x0099_F6A7),
                    ("    PaperTint,", 0x0099_F6A7),
                    ("    Monochrome,", 0x0099_F6A7),
                    ("    AcrylicBackdrop,", 0x00F8_BD38),
                    ("}", 0x00FF_D27A),
                    ("fn sync_acrylic(blur_px: u8) {", 0x00F7_A8F4),
                    ("    // 0px sharp -> 14px frost", 0x00B8_C4D4),
                    ("    host_backdrop.set_blur(blur);", 0x00FF_FFFF),
                    ("}", 0x00F7_A8F4),
                ];
                for (i, (line, color)) in lines.iter().enumerate() {
                    let mut wide: Vec<u16> = line.encode_utf16().collect();
                    let mut text_rc = windows::Win32::Foundation::RECT {
                        left: rc.left + 20,
                        top: rc.top + 28 + (i as i32) * 34,
                        right: mid_x - 10,
                        bottom: rc.top + 60 + (i as i32) * 34,
                    };
                    unsafe {
                        let _ = SetTextColor(hdc, COLORREF(*color));
                        let _ = DrawTextW(hdc, &mut wide, &mut text_rc, DT_LEFT | DT_NOPREFIX);
                    }
                }
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        WM_PROBE_CLOSE => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_NCDESTROY => {
            unsafe { PostQuitMessage(0) };
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[test]
#[ignore = "Interactive visual verification capturing real desktop PNG screenshots"]
fn visual_probe_acrylic_blur_and_smart_dark() {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, GetMessageW, PostMessageW, RegisterClassW, ShowWindow,
        TranslateMessage, CS_HREDRAW, CS_VREDRAW, MSG, SW_SHOWNOACTIVATE, WM_APP, WNDCLASSW,
        WS_POPUP,
    };
    const WM_PROBE_CLOSE: u32 = WM_APP + 333;

    let _suite_lock = DESKTOP_SUITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    ensure_per_monitor_v2_dpi();

    let _cursor_guard = CursorRestoreGuard::capture();
    let (scenario_dir, screenshots_dir) = prepare_scenario_dir("visual-probe-acrylic");

    let mut cfg = isolated_base_config();
    cfg.hover_toolbar.enabled = false;
    cfg.general.allow_screen_capture = true;
    cfg.filters.acrylic_opacity_percent = 55;
    cfg.filters.acrylic_blur_radius = 0;
    cfg.filters.acrylic_tone = lumapane_core::AcrylicTone::FrostedLight;

    let bg_bounds = RectI32::new(720, 220, 1440, 680);
    let fg_bounds = RectI32::new(830, 280, 1330, 620);

    // Spawn a vibrant split dark-code + colorful-stripes topmost background window on its own thread.
    let (bg_tx, bg_rx) = std::sync::mpsc::sync_channel::<HwndId>(1);
    let bg_thread = thread::spawn(move || {
        ensure_per_monitor_v2_dpi();
        let cls: Vec<u16> = "LumaPaneVisualProbeBg\0".encode_utf16().collect();
        let hinst = unsafe {
            let m = windows::Win32::System::LibraryLoader::GetModuleHandleW(windows::core::PCWSTR::null()).unwrap();
            windows::Win32::Foundation::HINSTANCE(m.0)
        };
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(visual_probe_colorful_bg_wnd_proc),
            hInstance: hinst,
            lpszClassName: windows::core::PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        unsafe { let _ = RegisterClassW(&wc); }
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST,
                windows::core::PCWSTR(cls.as_ptr()),
                windows::core::PCWSTR::null(),
                WS_POPUP,
                bg_bounds.left,
                bg_bounds.top,
                bg_bounds.width(),
                bg_bounds.height(),
                HWND::default(),
                None,
                hinst,
                None,
            )
            .expect("create colorful bg window")
        };
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = InvalidateRect(hwnd, None, BOOL(1));
            let _ = UpdateWindow(hwnd);
        }
        let _ = bg_tx.send(lumapane_win32::id_from_hwnd(hwnd));
        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) }.0 > 0 {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    });
    let bg_hwnd_id = bg_rx.recv().expect("bg hwnd");
    let bg_raw = lumapane_win32::hwnd_from_id(bg_hwnd_id);

    let target_fg = TargetProcessGuard::spawn(TargetSpawnSpec {
        title: "LumaPane-VisualProbe-Foreground".to_string(),
        bounds: fg_bounds,
        state_file: scenario_dir.join("fg.json"),
        pattern: TargetPatternMode::Standard,
    })
    .expect("spawn foreground target");

    unsafe {
        let _ = SetWindowPos(
            target_fg.raw_hwnd(),
            windows::Win32::UI::WindowsAndMessaging::HWND_TOPMOST,
            fg_bounds.left,
            fg_bounds.top,
            fg_bounds.width(),
            fg_bounds.height(),
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    sleep_pumping(Duration::from_millis(200));

    let hwnd_fg = target_fg.hwnd();
    let capture_rect = expand_rect_clamped(bg_bounds, 8);

    let harness = ScopedKernelSession::acquire(cfg.clone());

    harness
        .kernel()
        .act_on_window(
            hwnd_fg,
            WindowAction::SetWindowFilter(WindowFilterToggleKind::Acrylic, true),
        )
        .expect("enable Acrylic");

    let backdrop_hwnd = wait_until(Duration::from_secs(3), Duration::from_millis(40), || {
        harness
            .eval_overlay(move |mgr, _, _| mgr.acrylic().backdrop_hwnd_for(hwnd_fg))
            .filter(|&bh| is_window_visible(bh))
    })
    .expect("backdrop visible");

    unsafe {
        let _ = SetWindowPos(
            bg_raw,
            lumapane_win32::hwnd_from_id(backdrop_hwnd),
            0,
            0,
            0,
            0,
            windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                | SWP_NOACTIVATE,
        );
    }

    let cases: [(&str, lumapane_core::AcrylicTone, u8, u8); 10] = [
        ("verify-01-acrylic-blur0.png", lumapane_core::AcrylicTone::FrostedLight, 0, 58),
        ("verify-02-acrylic-blur6.png", lumapane_core::AcrylicTone::FrostedLight, 6, 58),
        ("verify-03-acrylic-blur14.png", lumapane_core::AcrylicTone::FrostedLight, 14, 58),
        ("verify-04-acrylic-blur32.png", lumapane_core::AcrylicTone::FrostedLight, 32, 58),
        ("verify-05-acrylic-blur48.png", lumapane_core::AcrylicTone::FrostedLight, 48, 58),
        ("verify-06-acrylic-aurora.png", lumapane_core::AcrylicTone::AuroraBlue, 14, 62),
        ("verify-07-acrylic-dark.png", lumapane_core::AcrylicTone::FrostedDark, 14, 62),
        ("verify-liquid-01-blur0.png", lumapane_core::AcrylicTone::LiquidGlass, 0, 48),
        ("verify-liquid-02-blur8.png", lumapane_core::AcrylicTone::LiquidGlass, 8, 52),
        ("verify-liquid-03-blur14.png", lumapane_core::AcrylicTone::LiquidGlass, 14, 56),
    ];

    for (file_name, tone, blur_px, opacity_pct) in cases {
        let mut next_cfg = cfg.clone();
        next_cfg.filters.acrylic_tone = tone;
        next_cfg.filters.acrylic_blur_radius = blur_px;
        next_cfg.filters.acrylic_opacity_percent = opacity_pct;
        harness
            .kernel()
            .update_config(Arc::new(next_cfg))
            .expect("update_config");
        sleep_pumping(Duration::from_millis(320));
        let path = screenshots_dir.join(file_name);
        let stats = save_wgc_monitor_crop_png(capture_rect, &path);
        log_e2e_line(&format!(
            "[VisualProbe-Live] {file_name}: stats={stats:?} -> {}",
            path.display()
        ));
    }

    // Restore foreground Acrylic and drop `target_fg` (which is HWND_TOPMOST) before spawning
    // `target_dark` so it doesn't occlude the SmartDark window.
    let _ = harness
        .kernel()
        .act_on_window(hwnd_fg, WindowAction::Restore);
    drop(target_fg);
    unsafe {
        let _ = PostMessageW(bg_raw, WM_PROBE_CLOSE, WPARAM(0), LPARAM(0));
    }
    let _ = bg_thread.join();
    sleep_pumping(Duration::from_millis(120));

    let dark_bounds = RectI32::new(780, 240, 1420, 660);
    let target_dark = TargetProcessGuard::spawn(TargetSpawnSpec {
        title: "LumaPane-VisualProbe-SmartDark".to_string(),
        bounds: dark_bounds,
        state_file: scenario_dir.join("smart_dark.json"),
        pattern: TargetPatternMode::Standard,
    })
    .expect("spawn SmartDark target");
    let hwnd_dark = target_dark.hwnd();
    harness
        .kernel()
        .act_on_window(hwnd_dark, WindowAction::SetTopmost(true))
        .expect("SetTopmost(true) on SmartDark target");
    sleep_pumping(Duration::from_millis(220));
    let dark_ext = get_extended_frame_bounds(hwnd_dark).unwrap_or(dark_bounds);
    let dark_before_path = screenshots_dir.join("verify-08a-smartdark-before.png");
    let before_stats = save_wgc_monitor_crop_png(dark_ext, &dark_before_path);
    log_e2e_line(&format!(
        "[VisualProbe-Live] verify-08a-smartdark-before.png: stats={before_stats:?} -> {}",
        dark_before_path.display()
    ));

    harness
        .kernel()
        .act_on_window(hwnd_dark, WindowAction::SetDark(true))
        .expect("SetDark(true)");
    let _filter_hwnd = wait_until(Duration::from_secs(3), Duration::from_millis(40), || {
        let fh = harness.eval_overlay(move |mgr, _, _| {
            mgr.filters()
                .and_then(|f| f.filter_overlay_hwnd_for(hwnd_dark))
        })?;
        is_window_visible(fh).then_some(fh)
    })
    .expect("FilterOverlay visible");

    let dark_after_path = screenshots_dir.join("verify-08b-smartdark-after.png");
    let dark_capture = wait_until(Duration::from_secs(4), Duration::from_millis(120), || {
        unsafe {
            let _ = InvalidateRect(target_dark.raw_hwnd(), None, BOOL(1));
            let _ = UpdateWindow(target_dark.raw_hwnd());
        }
        sleep_pumping(Duration::from_millis(90));
        let img = CapturedDesktopImage::capture_screen_rect(dark_ext).ok()?;
        let center = RectI32::new(
            dark_ext.left + 40,
            dark_ext.top + 80,
            dark_ext.left + 220,
            dark_ext.top + 200,
        );
        let stats = img.sample_sub_rect(center).ok()?;
        (stats.avg_luma_255 < 95.0).then_some((img, stats))
    })
    .expect("SmartDark overlay rendered dark frame");
    dark_capture
        .0
        .save_png(&dark_after_path)
        .expect("save verify-08b-smartdark-after.png");
    log_e2e_line(&format!(
        "[VisualProbe-Live] verify-08b-smartdark-after.png: center={:?} -> {}",
        dark_capture.1,
        dark_after_path.display()
    ));

    let _ = harness
        .kernel()
        .act_on_window(hwnd_dark, WindowAction::Restore);
}
