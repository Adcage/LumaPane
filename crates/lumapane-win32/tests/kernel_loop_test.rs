use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Once};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lumapane_core::{
    normalize_exe_name, AppConfig, BatchMacroAction, ForegroundAction, GpuAdapterInfo, HwndId,
    KernelCommand, OverlayConfigMutation, RecoveryLedgerStore, RectI32, RuleFilterMode,
    SavedAppProfile, SpotlightScope, SpotlightShape, WindowAction, WindowFilterToggleKind,
    WindowShaderEffects, ACRYLIC_OPACITY_MAX_PERCENT, PAPER_WARMTH_MAX,
    SPOTLIGHT_CIRCLE_RADIUS_MIN_PX, SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
};
use lumapane_win32::dpi::{hwnd_from_id, id_from_hwnd};
use lumapane_win32::error::Win32Error;
use lumapane_win32::kernel::{
    find_click_through_window_at_point, KernelHandle, KernelSpawnOptions, OverlayController,
    PipOverlayAction, ToggleOrSet,
};
use lumapane_win32::registry::{percent_to_alpha, WindowStateRegistry};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetLayeredWindowAttributes, GetMessageW, GetWindowLongPtrW, PostQuitMessage, RegisterClassW,
    SendMessageW, SetWindowPos, ShowWindow, TranslateMessage, UnregisterClassW, CS_HREDRAW,
    CS_VREDRAW, GWL_EXSTYLE, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, MSG, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP,
    WM_NCDESTROY, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_OVERLAPPEDWINDOW,
};

static DPI_INIT: Once = Once::new();
static CLASS_SEQ: AtomicU64 = AtomicU64::new(1);
static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

const WM_TEST_SHOW_NOACTIVATE: u32 = WM_APP + 100;
const WM_TEST_MOVE_TO: u32 = WM_APP + 101;
const WM_TEST_DESTROY: u32 = WM_APP + 102;

const _: fn() = || {
    fn assert_clone_send_sync<T: Clone + Send + Sync + 'static>() {}
    assert_clone_send_sync::<KernelHandle>();
};

fn ensure_dpi_aware() {
    DPI_INIT.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn test_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TEST_SHOW_NOACTIVATE => {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            LRESULT(0)
        }
        WM_TEST_MOVE_TO => {
            let x = wparam.0 as i32;
            let y = lparam.0 as i32;
            let _ = SetWindowPos(
                hwnd,
                HWND::default(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            LRESULT(0)
        }
        WM_TEST_DESTROY => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            PostQuitMessage(0);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lumapane_win32_kernel_{prefix}_{}_{}_{}",
            std::process::id(),
            nanos,
            seq
        ));
        fs::create_dir_all(&path).expect("create temporary kernel test directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn ledger_store(&self) -> RecoveryLedgerStore {
        RecoveryLedgerStore::new(self.path().join("recovery_ledger.json"))
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Real Win32 `WS_OVERLAPPEDWINDOW` hosted on its own dedicated GUI message-pump thread,
/// accurately mirroring an external desktop application window.
struct TestWindow {
    hwnd_id: HwndId,
    gui_thread: Option<thread::JoinHandle<()>>,
}

impl TestWindow {
    fn create_overlapped(title: &str, bounds: RectI32, show: bool) -> Self {
        Self::create(
            "LumaPaneKernelTest",
            title,
            WS_OVERLAPPEDWINDOW,
            WS_EX_NOACTIVATE,
            bounds,
            show,
        )
    }

    fn create(
        class_prefix: &str,
        title: &str,
        style: WINDOW_STYLE,
        ex_style: WINDOW_EX_STYLE,
        bounds: RectI32,
        show: bool,
    ) -> Self {
        ensure_dpi_aware();
        let class_prefix_owned = class_prefix.to_string();
        let title_owned = title.to_string();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<HwndId>(1);

        let gui_thread = thread::Builder::new()
            .name("lumapane-test-target-gui".to_string())
            .spawn(move || {
                let seq = CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
                let class_name = format!("{class_prefix_owned}_{}_{}", std::process::id(), seq);
                let class_wide = to_wide_null(&class_name);
                let title_wide = to_wide_null(&title_owned);

                let hinstance = unsafe {
                    let module = GetModuleHandleW(PCWSTR::null()).expect("GetModuleHandleW failed");
                    HINSTANCE(module.0)
                };

                let wc = WNDCLASSW {
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(test_wnd_proc),
                    hInstance: hinstance,
                    lpszClassName: PCWSTR(class_wide.as_ptr()),
                    ..Default::default()
                };

                let atom = unsafe { RegisterClassW(&wc) };
                assert_ne!(atom, 0, "RegisterClassW failed for class {class_name}");

                let hwnd = unsafe {
                    CreateWindowExW(
                        ex_style,
                        PCWSTR(class_wide.as_ptr()),
                        PCWSTR(title_wide.as_ptr()),
                        style,
                        bounds.left,
                        bounds.top,
                        bounds.width(),
                        bounds.height(),
                        HWND::default(),
                        None,
                        hinstance,
                        None,
                    )
                    .expect("CreateWindowExW failed")
                };

                if show {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        let _ = SetWindowPos(
                            hwnd,
                            HWND::default(),
                            bounds.left,
                            bounds.top,
                            bounds.width(),
                            bounds.height(),
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }

                ready_tx
                    .send(id_from_hwnd(hwnd))
                    .expect("send created TestWindow HwndId");

                unsafe {
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    let _ = UnregisterClassW(PCWSTR(class_wide.as_ptr()), hinstance);
                }
            })
            .expect("spawn test target GUI thread");

        let hwnd_id = ready_rx.recv().expect("receive created TestWindow HwndId");
        Self {
            hwnd_id,
            gui_thread: Some(gui_thread),
        }
    }

    fn id(&self) -> HwndId {
        self.hwnd_id
    }

    fn raw_hwnd(&self) -> HWND {
        hwnd_from_id(self.hwnd_id)
    }

    fn show_no_activate(&self) {
        unsafe {
            SendMessageW(
                self.raw_hwnd(),
                WM_TEST_SHOW_NOACTIVATE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    fn move_to(&self, x: i32, y: i32) {
        unsafe {
            SendMessageW(
                self.raw_hwnd(),
                WM_TEST_MOVE_TO,
                WPARAM(x as usize),
                LPARAM(y as isize),
            );
        }
    }

    fn destroy_now(&mut self) {
        if let Some(handle) = self.gui_thread.take() {
            unsafe {
                SendMessageW(self.raw_hwnd(), WM_TEST_DESTROY, WPARAM(0), LPARAM(0));
            }
            let _ = handle.join();
        }
    }

    fn ex_style(&self) -> u32 {
        (unsafe { GetWindowLongPtrW(self.raw_hwnd(), GWL_EXSTYLE) }) as u32
    }

    fn has_ex_flag(&self, flag: WINDOW_EX_STYLE) -> bool {
        (self.ex_style() & flag.0) != 0
    }

    fn layered_alpha(&self) -> Option<u8> {
        if !self.has_ex_flag(WS_EX_LAYERED) {
            return None;
        }
        let mut cr = COLORREF(0);
        let mut alpha = 0u8;
        let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        let res = unsafe {
            GetLayeredWindowAttributes(
                self.raw_hwnd(),
                Some(&mut cr),
                Some(&mut alpha),
                Some(&mut flags),
            )
        };
        if res.is_ok() && (flags.0 & LWA_ALPHA.0) != 0 {
            Some(alpha)
        } else {
            None
        }
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        self.destroy_now();
    }
}

fn current_test_exe_name() -> String {
    let exe_path = std::env::current_exe().expect("resolve current test binary path");
    normalize_exe_name(&exe_path.to_string_lossy())
}

fn recv_matching_event(rx: &mpsc::Receiver<String>, expected: &str, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(25)) {
            Ok(msg) if msg == expected => return true,
            Ok(_) => continue,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => return false,
        }
    }
    false
}

#[test]
fn kernel_lifecycle_command_roundtrip_and_clean_shutdown() {
    let temp = TempDirGuard::new("lifecycle");
    let win = TestWindow::create_overlapped(
        "KernelLifecycleTarget",
        RectI32::new(120, 120, 520, 420),
        true,
    );
    assert!(!win.has_ex_flag(WS_EX_TOPMOST));

    let options = KernelSpawnOptions {
        initial_config: Arc::new(AppConfig::default()),
        ledger_store: temp.ledger_store(),
        excluded_pid: None,
        reconcile_crash_ledger: true,
        on_overlay_config_mutation: None,
        on_remembered_app_state_changed: None,
    };

    let kernel =
        KernelHandle::spawn_with_noop_overlay(options).expect("spawn kernel with noop overlay");

    kernel
        .act_on_window(win.id(), WindowAction::ToggleTopmost)
        .expect("send ToggleTopmost");

    let stats = kernel.query_stats().expect("query runtime stats");
    assert!(win.has_ex_flag(WS_EX_TOPMOST));
    assert_eq!(stats.managed_window_count, 1);
    assert_eq!(stats.topmost_window_count, 1);

    kernel
        .send(KernelCommand::UntopAllWindows)
        .expect("send UntopAllWindows");

    let stats_after_untop = kernel.query_stats().expect("query stats after untop");
    assert!(!win.has_ex_flag(WS_EX_TOPMOST));
    assert_eq!(stats_after_untop.managed_window_count, 0);
    assert_eq!(stats_after_untop.topmost_window_count, 0);

    kernel
        .act_on_window(win.id(), WindowAction::SetOpacityAlpha(180))
        .expect("set opacity alpha");
    let stats_opaque = kernel.query_stats().expect("query stats after opacity");
    assert_eq!(stats_opaque.managed_window_count, 1);
    assert_eq!(stats_opaque.opaque_modified_count, 1);
    assert_eq!(win.layered_alpha(), Some(180));

    let restored = kernel.restore_all_windows().expect("restore all windows");
    assert_eq!(restored, 1);
    assert!(!win.has_ex_flag(WS_EX_LAYERED));

    let cloned = kernel.clone();
    kernel.shutdown().expect("clean shutdown");
    cloned.shutdown().expect("idempotent second shutdown");
}

struct RecordingOverlayController {
    target_hwnd: HwndId,
    tx: mpsc::Sender<String>,
    gpu_info: GpuAdapterInfo,
}

impl OverlayController for RecordingOverlayController {
    fn on_config_updated(&mut self, config: &AppConfig, _registry: &mut WindowStateRegistry) {
        let _ = self.tx.send(format!(
            "on_config_updated:width={}",
            config.topmost.border_width
        ));
    }

    fn sync_topmost_border(&mut self, hwnd: HwndId, visible: bool, _config: &AppConfig) {
        if hwnd == self.target_hwnd {
            let _ = self
                .tx
                .send(format!("sync_topmost_border:{}:{visible}", hwnd.raw()));
        }
    }

    fn on_window_location_changed(
        &mut self,
        hwnd: HwndId,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) {
        if hwnd == self.target_hwnd {
            let _ = self
                .tx
                .send(format!("on_window_location_changed:{}", hwnd.raw()));
        }
    }

    fn on_window_destroyed(
        &mut self,
        hwnd: HwndId,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) {
        if hwnd == self.target_hwnd {
            let _ = self.tx.send(format!("on_window_destroyed:{}", hwnd.raw()));
        }
    }

    fn query_gpu_adapter(&self) -> Option<GpuAdapterInfo> {
        Some(self.gpu_info.clone())
    }

    fn shutdown_all(&mut self, _registry: &mut WindowStateRegistry) {
        let _ = self.tx.send("shutdown_all".to_string());
    }
}

#[test]
fn lock_free_config_hotswap_and_overlay_winevent_notifications() {
    let temp = TempDirGuard::new("overlay_events");
    let mut win = TestWindow::create_overlapped(
        "KernelOverlayEventTarget",
        RectI32::new(150, 150, 560, 440),
        true,
    );
    let target_hwnd = win.id();

    let (tx, rx) = mpsc::channel::<String>();
    let expected_gpu = GpuAdapterInfo {
        name: "Test D3D11 Adapter".to_string(),
        vendor_id: 0x10DE,
        device_id: 0x2684,
        dedicated_video_memory_mb: 8192,
        wgc_supported: true,
        d3d11_supported: true,
    };
    let factory_gpu = expected_gpu.clone();

    let options = KernelSpawnOptions {
        initial_config: Arc::new(AppConfig::default()),
        ledger_store: temp.ledger_store(),
        excluded_pid: None,
        reconcile_crash_ledger: true,
        on_overlay_config_mutation: None,
        on_remembered_app_state_changed: None,
    };

    let kernel = KernelHandle::spawn(options, move |_cfg| {
        Ok(RecordingOverlayController {
            target_hwnd,
            tx,
            gpu_info: factory_gpu,
        })
    })
    .expect("spawn kernel with recording overlay controller");

    assert_eq!(kernel.gpu_adapter(), Some(&expected_gpu));

    let mut next_cfg = AppConfig::default();
    next_cfg.topmost.border_width = 6;
    kernel
        .update_config(Arc::new(next_cfg))
        .expect("hot-swap config");
    assert!(
        recv_matching_event(&rx, "on_config_updated:width=6", Duration::from_secs(2)),
        "expected on_config_updated notification after UpdateConfig"
    );

    kernel
        .act_on_window(target_hwnd, WindowAction::ToggleTopmost)
        .expect("toggle topmost");
    assert!(
        recv_matching_event(
            &rx,
            &format!("sync_topmost_border:{}:true", target_hwnd.raw()),
            Duration::from_secs(2),
        ),
        "expected sync_topmost_border(hwnd, true) after ToggleTopmost"
    );
    assert!(win.has_ex_flag(WS_EX_TOPMOST));

    win.move_to(240, 260);
    assert!(
        recv_matching_event(
            &rx,
            &format!("on_window_location_changed:{}", target_hwnd.raw()),
            Duration::from_secs(2),
        ),
        "expected SetWinEventHook EVENT_OBJECT_LOCATIONCHANGE to trigger on_window_location_changed"
    );

    win.destroy_now();
    assert!(
        recv_matching_event(
            &rx,
            &format!("on_window_destroyed:{}", target_hwnd.raw()),
            Duration::from_secs(2),
        ),
        "expected SetWinEventHook EVENT_OBJECT_DESTROY to trigger on_window_destroyed"
    );

    let stats_after_destroy = kernel.query_stats().expect("query stats after destroy");
    assert_eq!(stats_after_destroy.managed_window_count, 0);
    assert_eq!(stats_after_destroy.topmost_window_count, 0);

    kernel.shutdown().expect("clean shutdown");
    assert!(
        recv_matching_event(&rx, "shutdown_all", Duration::from_secs(1)),
        "expected shutdown_all on OverlayController during Shutdown"
    );
}

#[test]
fn saved_app_profile_auto_apply_on_show_and_blacklist_silencing() {
    let temp = TempDirGuard::new("autorule");
    let exe_name = current_test_exe_name();

    let mut cfg = AppConfig::default();
    cfg.app_rules.filter_mode = RuleFilterMode::Blacklist;
    cfg.app_rules.blacklist.clear();
    cfg.app_rules.saved_profiles.push(SavedAppProfile {
        id: "test-auto-profile".to_string(),
        enabled: true,
        exe_name: exe_name.clone(),
        class_pattern: None,
        title_regex: Some("^AutoRuleTarget.*".to_string()),
        topmost: Some(true),
        opacity_percent: Some(80),
        click_through: None,
        shader_effects: WindowShaderEffects::default(),
        acrylic_mode: None,
        spotlight_enabled: None,
        pip_crop_norm: None,
    });

    let options = KernelSpawnOptions {
        initial_config: Arc::new(cfg.clone()),
        ledger_store: temp.ledger_store(),
        excluded_pid: None,
        reconcile_crash_ledger: true,
        on_overlay_config_mutation: None,
        on_remembered_app_state_changed: None,
    };

    let kernel = KernelHandle::spawn_with_noop_overlay(options).expect("spawn kernel");

    let target_win = TestWindow::create_overlapped(
        "AutoRuleTarget Window",
        RectI32::new(180, 180, 580, 460),
        false,
    );
    assert!(!target_win.has_ex_flag(WS_EX_TOPMOST));
    assert!(!target_win.has_ex_flag(WS_EX_LAYERED));

    target_win.show_no_activate();

    let expected_alpha = percent_to_alpha(80);
    let deadline = Instant::now() + Duration::from_millis(400);
    while Instant::now() < deadline {
        if target_win.has_ex_flag(WS_EX_TOPMOST)
            && target_win.layered_alpha() == Some(expected_alpha)
        {
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }

    assert!(
        target_win.has_ex_flag(WS_EX_TOPMOST),
        "expected SavedAppProfile to auto-apply WS_EX_TOPMOST after EVENT_OBJECT_SHOW"
    );
    assert_eq!(
        target_win.layered_alpha(),
        Some(expected_alpha),
        "expected SavedAppProfile to auto-apply ~80% opacity after EVENT_OBJECT_SHOW"
    );

    let mut blacklisted_cfg = cfg;
    blacklisted_cfg.app_rules.blacklist.push(exe_name);
    kernel
        .update_config(Arc::new(blacklisted_cfg))
        .expect("update config with blacklisted exe");
    let _ = kernel.query_stats().expect("barrier after config update");

    let silenced_win = TestWindow::create_overlapped(
        "AutoRuleTarget Silenced Window",
        RectI32::new(220, 220, 620, 500),
        false,
    );
    silenced_win.show_no_activate();

    thread::sleep(Duration::from_millis(240));

    assert!(
        !silenced_win.has_ex_flag(WS_EX_TOPMOST),
        "blacklisted executable must not receive SavedAppProfile auto-apply"
    );
    assert!(
        !silenced_win.has_ex_flag(WS_EX_LAYERED),
        "blacklisted executable must not receive opacity auto-apply"
    );

    kernel
        .act_on_window(silenced_win.id(), WindowAction::ToggleTopmost)
        .expect("send ToggleTopmost on blacklisted window");
    let _ = kernel
        .query_stats()
        .expect("barrier after blacklisted action");
    assert!(
        !silenced_win.has_ex_flag(WS_EX_TOPMOST),
        "blacklisted executable must silence unmanaged window actions"
    );

    kernel
        .shutdown()
        .expect("shutdown restores auto-applied window");
    assert!(!target_win.has_ex_flag(WS_EX_TOPMOST));
    assert!(!target_win.has_ex_flag(WS_EX_LAYERED));
}

struct PeriodicActionOverlay {
    pending_target: Option<HwndId>,
}

impl OverlayController for PeriodicActionOverlay {
    fn needs_periodic_ui_tick(&self, _config: &AppConfig, _registry: &WindowStateRegistry) -> bool {
        self.pending_target.is_some()
    }

    fn on_periodic_ui_tick(
        &mut self,
        _now_ms: u64,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) -> Vec<(HwndId, WindowAction)> {
        self.pending_target
            .take()
            .map(|hwnd| vec![(hwnd, WindowAction::ToggleTopmost)])
            .unwrap_or_default()
    }
}

#[test]
fn periodic_ui_tick_executes_returned_actions_and_factory_error_propagates() {
    let temp = TempDirGuard::new("periodic_and_err");

    let fail_options = KernelSpawnOptions {
        initial_config: Arc::new(AppConfig::default()),
        ledger_store: temp.ledger_store(),
        excluded_pid: None,
        reconcile_crash_ledger: false,
        on_overlay_config_mutation: None,
        on_remembered_app_state_changed: None,
    };
    let err_res = KernelHandle::spawn(fail_options, |_cfg| -> Result<PeriodicActionOverlay, _> {
        Err(Win32Error::InvalidWindow(HwndId::from_raw(999)))
    });
    assert!(
        matches!(err_res, Err(Win32Error::InvalidWindow(id)) if id.raw() == 999),
        "expected startup overlay_factory error to propagate cleanly"
    );

    let win =
        TestWindow::create_overlapped("PeriodicTickTarget", RectI32::new(140, 140, 500, 400), true);
    let target_id = win.id();

    let ok_options = KernelSpawnOptions {
        initial_config: Arc::new(AppConfig::default()),
        ledger_store: temp.ledger_store(),
        excluded_pid: None,
        reconcile_crash_ledger: false,
        on_overlay_config_mutation: None,
        on_remembered_app_state_changed: None,
    };
    let kernel = KernelHandle::spawn(ok_options, move |_cfg| {
        Ok(PeriodicActionOverlay {
            pending_target: Some(target_id),
        })
    })
    .expect("spawn periodic overlay kernel");

    let deadline = Instant::now() + Duration::from_millis(400);
    while Instant::now() < deadline && !win.has_ex_flag(WS_EX_TOPMOST) {
        thread::sleep(Duration::from_millis(15));
    }
    assert!(
        win.has_ex_flag(WS_EX_TOPMOST),
        "expected on_periodic_ui_tick WindowAction::ToggleTopmost to apply WS_EX_TOPMOST"
    );

    kernel.shutdown().expect("shutdown periodic kernel");
    assert!(!win.has_ex_flag(WS_EX_TOPMOST));
}

#[test]
fn startup_crash_ledger_reconciles_and_batch_macro_untops_all() {
    let temp = TempDirGuard::new("crash_and_batch");
    let store = temp.ledger_store();

    let win = TestWindow::create_overlapped(
        "CrashAndBatchTarget",
        RectI32::new(160, 160, 540, 440),
        true,
    );

    {
        let mut crashed_registry =
            WindowStateRegistry::new(store.clone()).expect("init pre-crash registry");
        crashed_registry
            .set_opacity_alpha(win.id(), 160)
            .expect("mutate opacity before simulated crash");
        assert_eq!(win.layered_alpha(), Some(160));
    }

    let options = KernelSpawnOptions {
        initial_config: Arc::new(AppConfig::default()),
        ledger_store: store.clone(),
        excluded_pid: None,
        reconcile_crash_ledger: true,
        on_overlay_config_mutation: None,
        on_remembered_app_state_changed: None,
    };
    let kernel =
        KernelHandle::spawn_with_noop_overlay(options).expect("spawn kernel with crash reconcile");

    assert!(
        !win.has_ex_flag(WS_EX_LAYERED),
        "expected startup crash-ledger reconciliation to restore pre-crash layered style"
    );
    assert!(
        store
            .load_or_empty()
            .expect("load cleared ledger")
            .is_empty(),
        "expected crash ledger on disk to be cleared after startup reconciliation"
    );

    kernel
        .act_on_window(win.id(), WindowAction::SetTopmost(true))
        .expect("set topmost");
    let stats_pinned = kernel.query_stats().expect("query stats after pin");
    assert_eq!(stats_pinned.topmost_window_count, 1);
    assert!(win.has_ex_flag(WS_EX_TOPMOST));

    kernel
        .run_batch_macro(lumapane_core::BatchMacroAction::UntopAll)
        .expect("run UntopAll batch macro");
    let stats_untopped = kernel.query_stats().expect("query stats after batch untop");
    assert_eq!(stats_untopped.topmost_window_count, 0);
    assert_eq!(stats_untopped.managed_window_count, 0);
    assert!(!win.has_ex_flag(WS_EX_TOPMOST));

    kernel.shutdown().expect("clean shutdown");
}

#[test]
fn concurrent_shutdown_calls_from_multiple_threads_all_succeed() {
    for _ in 0..8 {
        let temp = TempDirGuard::new("concurrent_shutdown");
        let options = KernelSpawnOptions {
            initial_config: Arc::new(AppConfig::default()),
            ledger_store: temp.ledger_store(),
            excluded_pid: None,
            reconcile_crash_ledger: false,
            on_overlay_config_mutation: None,
            on_remembered_app_state_changed: None,
        };

        let kernel =
            KernelHandle::spawn_with_noop_overlay(options).expect("spawn kernel for shutdown race");
        let barrier = Arc::new(std::sync::Barrier::new(4));
        let mut workers = Vec::with_capacity(4);

        for _ in 0..4 {
            let handle = kernel.clone();
            let sync_barrier = Arc::clone(&barrier);
            workers.push(thread::spawn(move || {
                sync_barrier.wait();
                handle.shutdown()
            }));
        }

        for worker in workers {
            let res = worker.join().expect("join concurrent shutdown thread");
            assert!(
                res.is_ok(),
                "expected concurrent KernelHandle::shutdown() to succeed, got {res:?}"
            );
        }
    }
}

#[test]
fn hotkey_toggle_click_through_rescues_ghost_window_under_cursor_instead_of_foreground() {
    let temp = TempDirGuard::new("rescue_ghost");
    let non_topmost_ghost =
        TestWindow::create_overlapped("GhostNormal", RectI32::new(100, 100, 420, 340), true);
    let topmost_ghost =
        TestWindow::create_overlapped("GhostTopmost", RectI32::new(140, 140, 460, 380), true);

    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    registry
        .set_click_through(non_topmost_ghost.id(), true)
        .expect("enable click-through on normal window");
    registry
        .set_topmost(topmost_ghost.id(), true, false)
        .expect("pin topmost ghost");
    registry
        .set_click_through(topmost_ghost.id(), true)
        .expect("enable click-through on topmost ghost");

    // Overlapping point must prioritize the effectively topmost click-through window.
    assert_eq!(
        find_click_through_window_at_point(&registry, (220, 220)),
        Some(topmost_ghost.id())
    );
    // Point inside only the non-topmost ghost resolves that window.
    assert_eq!(
        find_click_through_window_at_point(&registry, (115, 115)),
        Some(non_topmost_ghost.id())
    );
    // Point outside both ghost windows returns None.
    assert_eq!(
        find_click_through_window_at_point(&registry, (900, 900)),
        None
    );

    let _ = registry.restore_all_windows();

    // When the desktop cursor is readable, verify end-to-end rescue via KernelHandle::act_on_foreground.
    let mut live_pt = POINT::default();
    if unsafe { GetCursorPos(&mut live_pt) }.is_ok() {
        let live_ghost = TestWindow::create_overlapped(
            "GhostUnderCursor",
            RectI32::new(
                live_pt.x.saturating_sub(120),
                live_pt.y.saturating_sub(90),
                live_pt.x.saturating_add(120),
                live_pt.y.saturating_add(90),
            ),
            true,
        );

        let options = KernelSpawnOptions {
            initial_config: Arc::new(AppConfig::default()),
            ledger_store: temp.ledger_store(),
            excluded_pid: None,
            reconcile_crash_ledger: false,
            on_overlay_config_mutation: None,
            on_remembered_app_state_changed: None,
        };
        let kernel =
            KernelHandle::spawn_with_noop_overlay(options).expect("spawn ghost rescue kernel");
        kernel
            .act_on_window(live_ghost.id(), WindowAction::SetClickThrough(true))
            .expect("enable click-through");
        let _ = kernel.query_stats().expect("sync click-through enable");
        assert!(live_ghost.has_ex_flag(WS_EX_TRANSPARENT));

        kernel
            .act_on_foreground(ForegroundAction::ToggleClickThrough)
            .expect("dispatch foreground ToggleClickThrough");
        let _ = kernel.query_stats().expect("sync kernel queue");

        assert!(
            !live_ghost.has_ex_flag(WS_EX_TRANSPARENT),
            "expected ToggleClickThrough hotkey to rescue click-through window under cursor"
        );
        kernel.shutdown().expect("shutdown ghost rescue kernel");
    }
}

struct SmartTargetOverlay {
    pip_target: HwndId,
    tx: mpsc::Sender<(HwndId, PipOverlayAction)>,
}

impl OverlayController for SmartTargetOverlay {
    fn resolve_hotkey_target_override(
        &self,
        action: ForegroundAction,
        _cursor: (i32, i32),
    ) -> Option<HwndId> {
        if action == ForegroundAction::TogglePipInteract {
            Some(self.pip_target)
        } else {
            None
        }
    }

    fn handle_pip_action(
        &mut self,
        hwnd: HwndId,
        action: PipOverlayAction,
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) -> lumapane_win32::Win32Result<()> {
        let _ = self.tx.send((hwnd, action));
        Ok(())
    }
}

#[test]
fn hotkey_toggle_pip_interact_targets_active_pip_when_not_foreground() {
    let temp = TempDirGuard::new("pip_interact_override");
    let win = TestWindow::create_overlapped(
        "PipInteractOverrideTarget",
        RectI32::new(160, 160, 520, 420),
        true,
    );
    let target_id = win.id();
    let (tx, rx) = mpsc::channel();

    let options = KernelSpawnOptions {
        initial_config: Arc::new(AppConfig::default()),
        ledger_store: temp.ledger_store(),
        excluded_pid: None,
        reconcile_crash_ledger: false,
        on_overlay_config_mutation: None,
        on_remembered_app_state_changed: None,
    };
    let kernel = KernelHandle::spawn(options, move |_cfg| {
        Ok(SmartTargetOverlay {
            pip_target: target_id,
            tx,
        })
    })
    .expect("spawn smart target kernel");

    kernel
        .act_on_foreground(ForegroundAction::TogglePipInteract)
        .expect("dispatch foreground TogglePipInteract");
    let _ = kernel.query_stats().expect("sync kernel queue");

    let received = rx
        .recv_timeout(Duration::from_millis(500))
        .expect("expected SmartTargetOverlay to receive ToggleInteract even when unfocused");
    assert_eq!(received, (target_id, PipOverlayAction::ToggleInteract));

    kernel.shutdown().expect("shutdown smart target kernel");
}

struct FiltersAndFocusOverlay {
    events_tx: mpsc::Sender<String>,
    pending_mutations: Vec<OverlayConfigMutation>,
    high_freq_enabled: bool,
    high_freq_ticks_sent: usize,
}

impl OverlayController for FiltersAndFocusOverlay {
    fn on_config_updated(&mut self, config: &AppConfig, _registry: &mut WindowStateRegistry) {
        let _ = self.events_tx.send(format!(
            "config_updated:radius={}:dim={}:scope={:?}:shape={:?}:warmth={}:acrylic={}:auto_dim={}",
            config.spotlight.circle_radius_px,
            config.spotlight.dim_opacity_percent,
            config.spotlight.default_scope,
            config.spotlight.default_shape,
            config.filters.paper_warmth,
            config.filters.acrylic_opacity_percent,
            config.spotlight.auto_dim_inactive_enabled,
        ));
    }

    fn needs_high_freq_ui_tick(&self) -> bool {
        self.high_freq_enabled
    }

    fn on_high_freq_cursor_tick(
        &mut self,
        _now_ms: u64,
        _cursor: (i32, i32),
        _config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) {
        if self.high_freq_ticks_sent == 0 {
            self.high_freq_ticks_sent += 1;
            let _ = self.events_tx.send("high_freq_cursor_tick".to_string());
        }
        self.high_freq_enabled = false;
    }

    fn drain_config_mutations(&mut self) -> Vec<OverlayConfigMutation> {
        std::mem::take(&mut self.pending_mutations)
    }

    fn handle_window_filter_action(
        &mut self,
        hwnd: HwndId,
        kind: WindowFilterToggleKind,
        mode: ToggleOrSet,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> lumapane_win32::Win32Result<()> {
        if kind == WindowFilterToggleKind::Acrylic {
            let next = mode.resolve(registry.is_acrylic_mode(hwnd));
            registry.set_acrylic_mode(hwnd, next, config.filters.acrylic_opacity_percent)?;
        } else {
            let mut effects = registry.shader_effects(hwnd);
            let next = mode.resolve(effects.get(kind));
            effects.set(kind, next);
            registry.set_shader_effects(hwnd, effects)?;
        }
        let _ = self
            .events_tx
            .send(format!("filter:{}:{kind:?}:{mode:?}", hwnd.raw()));
        Ok(())
    }

    fn handle_set_shader_effects(
        &mut self,
        hwnd: HwndId,
        effects: WindowShaderEffects,
        _config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> lumapane_win32::Win32Result<()> {
        registry.set_shader_effects(hwnd, effects)?;
        let _ = self.events_tx.send(format!(
            "shader_effects:{}:{}",
            hwnd.raw(),
            effects.is_any_active()
        ));
        Ok(())
    }

    fn handle_spotlight_action(
        &mut self,
        hwnd: HwndId,
        mode: ToggleOrSet,
        _config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> lumapane_win32::Win32Result<()> {
        let next = mode.resolve(registry.is_spotlight_enabled(hwnd));
        registry.set_spotlight_enabled(hwnd, next)?;
        let _ = self
            .events_tx
            .send(format!("spotlight:{}:{next}", hwnd.raw()));
        Ok(())
    }

    fn handle_batch_macro(
        &mut self,
        action: BatchMacroAction,
        config: &AppConfig,
        _registry: &mut WindowStateRegistry,
    ) -> lumapane_win32::Win32Result<()> {
        let _ = self.events_tx.send(format!(
            "batch:{action:?}:auto_dim={}",
            config.spotlight.auto_dim_inactive_enabled
        ));
        Ok(())
    }
}

#[test]
fn kernel_dispatches_new_filters_spotlight_high_freq_tick_and_config_mutations() {
    let temp = TempDirGuard::new("filters_and_focus");
    let win = TestWindow::create_overlapped(
        "FiltersAndFocusTarget",
        RectI32::new(140, 140, 540, 440),
        true,
    );
    let target_id = win.id();

    let (ev_tx, ev_rx) = mpsc::channel::<String>();
    let (mut_tx, mut_rx) = mpsc::channel::<OverlayConfigMutation>();

    let options = KernelSpawnOptions {
        initial_config: Arc::new(AppConfig::default()),
        ledger_store: temp.ledger_store(),
        excluded_pid: None,
        reconcile_crash_ledger: false,
        on_overlay_config_mutation: Some(Arc::new(move |m| {
            let _ = mut_tx.send(m);
        })),
        on_remembered_app_state_changed: None,
    };

    let queued_mutations = vec![
        OverlayConfigMutation::SetPipHideOriginal(false),
        OverlayConfigMutation::SetSpotlightCircleRadius(10),
        OverlayConfigMutation::SetSpotlightDimOpacity(200),
        OverlayConfigMutation::SetSpotlightScope(SpotlightScope::Desktop),
        OverlayConfigMutation::SetSpotlightShape(SpotlightShape::ReadingRuler),
        OverlayConfigMutation::SetPaperWarmth(250),
        OverlayConfigMutation::SetAcrylicOpacity(250),
    ];

    let kernel = KernelHandle::spawn(options, move |_cfg| {
        Ok(FiltersAndFocusOverlay {
            events_tx: ev_tx,
            pending_mutations: queued_mutations,
            high_freq_enabled: true,
            high_freq_ticks_sent: 0,
        })
    })
    .expect("spawn filters and focus kernel");

    // High-freq tick fires and drains clamped OverlayConfigMutations
    assert!(
        recv_matching_event(&ev_rx, "high_freq_cursor_tick", Duration::from_secs(2)),
        "expected 16ms high-freq cursor tick to invoke on_high_freq_cursor_tick"
    );
    assert!(
        recv_matching_event(
            &ev_rx,
            &format!(
                "config_updated:radius={}:dim={}:scope=Desktop:shape=ReadingRuler:warmth={}:acrylic={}:auto_dim=false",
                SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
                SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
                PAPER_WARMTH_MAX,
                ACRYLIC_OPACITY_MAX_PERCENT,
            ),
            Duration::from_secs(2),
        ),
        "expected clamped OverlayConfigMutation batch to update kernel config and notify controller"
    );
    let mut forwarded_count = 0_usize;
    while mut_rx.recv_timeout(Duration::from_millis(100)).is_ok() {
        forwarded_count += 1;
    }
    assert_eq!(forwarded_count, 7);

    // Desktop-level ForegroundActions dispatch directly to batch macros without foreground focus
    kernel
        .act_on_foreground(ForegroundAction::ToggleDesktopSpotlight)
        .unwrap();
    kernel
        .act_on_foreground(ForegroundAction::TriggerSpotlightPulse)
        .unwrap();
    kernel
        .run_batch_macro(BatchMacroAction::ToggleAutoDimInactive)
        .unwrap();

    assert!(recv_matching_event(
        &ev_rx,
        "batch:ToggleDesktopSpotlight:auto_dim=false",
        Duration::from_secs(2)
    ));
    assert!(recv_matching_event(
        &ev_rx,
        "batch:TriggerSpotlightPulse:auto_dim=false",
        Duration::from_secs(2)
    ));
    assert!(recv_matching_event(
        &ev_rx,
        "batch:ToggleAutoDimInactive:auto_dim=true",
        Duration::from_secs(2)
    ));

    // Per-window shader effects + spotlight + QueryManagedProfiles + Restore
    let stacked = WindowShaderEffects {
        smart_dark: true,
        paper_tint: true,
        ..Default::default()
    };
    kernel
        .act_on_window(target_id, WindowAction::SetWindowShaderEffects(stacked))
        .unwrap();
    kernel
        .act_on_window(target_id, WindowAction::SetSpotlight(true))
        .unwrap();

    let profiles = kernel.query_managed_profiles().unwrap();
    let snap = profiles.get(&target_id).expect("managed profile snapshot");
    assert_eq!(snap.shader_effects, stacked);
    assert!(!snap.acrylic_mode);
    assert!(snap.spotlight_enabled);

    // Acrylic takes over from shader effects and applies live host alpha (clamped to 95%)
    kernel
        .act_on_window(
            target_id,
            WindowAction::SetWindowFilter(WindowFilterToggleKind::Acrylic, true),
        )
        .unwrap();
    let acrylic_profiles = kernel.query_managed_profiles().unwrap();
    let acrylic_snap = acrylic_profiles.get(&target_id).expect("acrylic profile");
    assert_eq!(acrylic_snap.shader_effects, WindowShaderEffects::default());
    assert!(acrylic_snap.acrylic_mode);
    assert_eq!(
        win.layered_alpha(),
        Some(percent_to_alpha(ACRYLIC_OPACITY_MAX_PERCENT))
    );

    // Restore clears shader effects, acrylic, and spotlight
    kernel
        .act_on_window(target_id, WindowAction::Restore)
        .unwrap();
    let _ = kernel.query_stats().unwrap();
    assert!(!win.has_ex_flag(WS_EX_LAYERED));
    assert!(kernel.query_managed_profiles().unwrap().is_empty());

    kernel.shutdown().expect("shutdown filters and focus kernel");
}

#[test]
fn remembered_app_state_auto_restore_skips_click_through_and_opacity_steps_hit_3_percent_floor() {
    let temp = TempDirGuard::new("remembered_auto_restore");
    let exe_name = current_test_exe_name();
    let (remembered_tx, remembered_rx) = mpsc::channel::<lumapane_core::RememberedAppState>();

    let mut cfg = AppConfig::default();
    cfg.app_rules.filter_mode = RuleFilterMode::Blacklist;
    cfg.app_rules.blacklist.clear();
    cfg.app_rules.auto_remember_last_state = true;
    cfg.app_rules.auto_apply_remembered_on_launch = true;
    cfg.app_rules.skip_click_through_on_auto_restore = true;

    let options = KernelSpawnOptions {
        initial_config: Arc::new(cfg),
        ledger_store: temp.ledger_store(),
        excluded_pid: None,
        reconcile_crash_ledger: false,
        on_overlay_config_mutation: None,
        on_remembered_app_state_changed: Some(Arc::new(move |record| {
            let _ = remembered_tx.send(record);
        })),
    };

    let kernel = KernelHandle::spawn_with_noop_overlay(options).expect("spawn remembered kernel");

    // 1. Mutate first window: topmost + 5% opacity + click-through
    let first_win = TestWindow::create_overlapped(
        "RememberedFirstWindow",
        RectI32::new(140, 140, 520, 420),
        true,
    );
    kernel
        .act_on_window(first_win.id(), WindowAction::SetTopmost(true))
        .expect("set topmost on first window");
    kernel
        .act_on_window(
            first_win.id(),
            WindowAction::SetOpacityAlpha(percent_to_alpha(5)),
        )
        .expect("set 5% opacity on first window");
    kernel
        .act_on_window(first_win.id(), WindowAction::SetClickThrough(true))
        .expect("set click-through on first window");
    let _ = kernel.query_stats().expect("sync first window mutations");

    assert!(first_win.has_ex_flag(WS_EX_TOPMOST));
    assert_eq!(first_win.layered_alpha(), Some(percent_to_alpha(5)));
    assert!(first_win.has_ex_flag(WS_EX_TRANSPARENT));

    // Verify persistence callback received the latest captured WindowStateBundle for this exe
    let mut latest_record = None;
    while let Ok(record) = remembered_rx.recv_timeout(Duration::from_millis(120)) {
        if record.exe_name == exe_name {
            latest_record = Some(record);
        }
    }
    let rec = latest_record.expect("remembered app state must be recorded for current test exe");
    assert_eq!(
        rec.state
            .get_typed::<lumapane_core::TopmostModuleState>(lumapane_core::MODULE_TOPMOST)
            .map(|m| m.enabled),
        Some(true)
    );
    assert_eq!(
        rec.state
            .get_typed::<lumapane_core::OpacityModuleState>(lumapane_core::MODULE_OPACITY)
            .map(|m| m.percent),
        Some(5)
    );
    assert_eq!(
        rec.state
            .get_typed::<lumapane_core::ClickThroughModuleState>(
                lumapane_core::MODULE_CLICK_THROUGH
            )
            .map(|m| m.enabled),
        Some(true)
    );

    // 2. Open a brand-new window of the same app -> auto-restores topmost + 5% opacity, skips click-through
    let second_win = TestWindow::create_overlapped(
        "RememberedSecondWindow",
        RectI32::new(200, 180, 580, 460),
        false,
    );
    second_win.show_no_activate();

    let expected_alpha = percent_to_alpha(5);
    let deadline = Instant::now() + Duration::from_millis(600);
    while Instant::now() < deadline {
        if second_win.has_ex_flag(WS_EX_TOPMOST) && second_win.layered_alpha() == Some(expected_alpha)
        {
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }
    assert!(
        second_win.has_ex_flag(WS_EX_TOPMOST),
        "new window of remembered app must auto-restore topmost"
    );
    assert_eq!(
        second_win.layered_alpha(),
        Some(expected_alpha),
        "new window of remembered app must auto-restore 5% opacity"
    );
    assert!(
        !second_win.has_ex_flag(WS_EX_TRANSPARENT),
        "auto-restore must skip click-through by default when skip_click_through_on_auto_restore=true"
    );

    // 3. Step opacity down to 3% floor, fine step up +2% to 5%, and reset to 100%
    kernel
        .act_on_window(second_win.id(), WindowAction::AdjustOpacityPercent(-10))
        .expect("coarse step down to 3% floor");
    let _ = kernel.query_stats().expect("sync coarse down");
    assert_eq!(second_win.layered_alpha(), Some(percent_to_alpha(3)));

    kernel
        .act_on_window(second_win.id(), WindowAction::AdjustOpacityPercent(2))
        .expect("fine step up +2%");
    let _ = kernel.query_stats().expect("sync fine up");
    assert_eq!(second_win.layered_alpha(), Some(percent_to_alpha(5)));

    kernel
        .act_on_window(second_win.id(), WindowAction::ResetOpacity)
        .expect("reset opacity to 100%");
    let _ = kernel.query_stats().expect("sync reset opacity");
    assert!(!second_win.has_ex_flag(WS_EX_LAYERED));

    kernel
        .shutdown()
        .expect("shutdown remembered app state kernel");
}
