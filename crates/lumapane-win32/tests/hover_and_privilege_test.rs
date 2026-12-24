use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Once;
use std::time::{SystemTime, UNIX_EPOCH};

use lumapane_core::{CoreError, HwndId, IpcError, RecoveryLedgerStore, RectI32};
use lumapane_win32::dpi::id_from_hwnd;
use lumapane_win32::error::Win32Error;
use lumapane_win32::hover_timer::{
    HoverOpacityAnimator, HOVER_ANIM_INTERVAL_MS, HOVER_POLL_INTERVAL_MS,
};
use lumapane_win32::privilege::{
    build_admin_autostart_task_xml, build_elevated_relaunch_params,
    format_registry_autostart_command, get_hkcu_run_entry, is_current_process_elevated,
    parse_startup_cli_flags, remove_hkcu_run_entry, set_hkcu_run_entry, sync_system_autostart,
    wait_for_process_exit, StartupCliFlags,
};
use lumapane_win32::registry::WindowStateRegistry;
use lumapane_win32::window::get_extended_frame_bounds;
use windows::core::{BSTR, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, HINSTANCE, HWND, LPARAM, LRESULT, S_FALSE,
    S_OK, WPARAM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyW, RegDeleteTreeW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
};
use windows::Win32::System::TaskScheduler::{ITaskService, TaskScheduler};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetLayeredWindowAttributes,
    PeekMessageW, RegisterClassW, SetWindowPos, ShowWindow, TranslateMessage, UnregisterClassW,
    CS_HREDRAW, CS_VREDRAW, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, MSG, PM_REMOVE,
    SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW,
};

static DPI_INIT: Once = Once::new();
static CLASS_SEQ: AtomicU64 = AtomicU64::new(1);
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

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
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn pump_messages() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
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
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lumapane_win32_hover_{prefix}_{}_{}_{}",
            std::process::id(),
            nanos,
            seq
        ));
        fs::create_dir_all(&path).expect("create temporary test directory");
        Self { path }
    }

    fn ledger_store(&self) -> RecoveryLedgerStore {
        RecoveryLedgerStore::new(self.path.join("recovery_ledger.json"))
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct TempHkcuSubkeyGuard {
    subkey: String,
}

impl TempHkcuSubkeyGuard {
    fn new(tag: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let subkey = format!(
            r"Software\LumaPaneTestTemp_{}_{}_{}",
            std::process::id(),
            seq,
            tag
        );
        Self { subkey }
    }

    fn subkey(&self) -> &str {
        &self.subkey
    }
}

impl Drop for TempHkcuSubkeyGuard {
    fn drop(&mut self) {
        let wide = to_wide_null(&self.subkey);
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(wide.as_ptr()));
            let _ = RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(wide.as_ptr()));
        }
    }
}

struct TestWindow {
    hwnd: HWND,
    class_wide: Vec<u16>,
    hinstance: HINSTANCE,
}

impl TestWindow {
    fn create_overlapped(title: &str, bounds: RectI32) -> Self {
        Self::create(
            "LumaPaneHoverTest",
            title,
            WS_OVERLAPPEDWINDOW,
            WS_EX_NOACTIVATE | windows::Win32::UI::WindowsAndMessaging::WS_EX_TOPMOST,
            bounds,
        )
    }

    fn create(
        class_prefix: &str,
        title: &str,
        style: WINDOW_STYLE,
        ex_style: WINDOW_EX_STYLE,
        bounds: RectI32,
    ) -> Self {
        ensure_dpi_aware();
        let seq = CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let class_name = format!("{class_prefix}_{}_{}", std::process::id(), seq);
        let class_wide = to_wide_null(&class_name);
        let title_wide = to_wide_null(title);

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
        pump_messages();

        Self {
            hwnd,
            class_wide,
            hinstance,
        }
    }

    fn id(&self) -> HwndId {
        id_from_hwnd(self.hwnd)
    }

    fn layered_alpha(&self) -> Option<u8> {
        let mut cr_key = COLORREF(0);
        let mut alpha: u8 = 0;
        let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        let res = unsafe {
            GetLayeredWindowAttributes(
                self.hwnd,
                Some(&mut cr_key),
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
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            pump_messages();
            let _ = UnregisterClassW(PCWSTR(self.class_wide.as_ptr()), self.hinstance);
        }
    }
}

#[test]
fn hover_animator_needs_polling_only_when_enabled_and_semi_transparent_window_exists() {
    assert_eq!(HOVER_POLL_INTERVAL_MS, 40);
    assert_eq!(HOVER_ANIM_INTERVAL_MS, 16);

    let temp = TempDirGuard::new("needs_polling");
    let mut registry = WindowStateRegistry::new(temp.ledger_store()).expect("init registry");
    let win =
        TestWindow::create_overlapped("HoverEligibilityWindow", RectI32::new(80, 80, 480, 360));

    assert!(!HoverOpacityAnimator::needs_polling_timer(&registry, false));
    assert!(!HoverOpacityAnimator::needs_polling_timer(&registry, true));

    registry
        .set_topmost(win.id(), true, true)
        .expect("enable topmost without opacity");
    assert!(!HoverOpacityAnimator::needs_polling_timer(&registry, true));

    registry
        .set_opacity_alpha(win.id(), 150)
        .expect("apply ~59% opacity");
    assert!(!HoverOpacityAnimator::needs_polling_timer(&registry, false));
    assert!(HoverOpacityAnimator::needs_polling_timer(&registry, true));

    registry
        .set_opacity_alpha(win.id(), 255)
        .expect("restore full opacity");
    assert!(!HoverOpacityAnimator::needs_polling_timer(&registry, true));
}

#[test]
fn hover_animator_smoothly_fades_real_win32_window_alpha_and_resets_immediately() {
    let temp = TempDirGuard::new("hover_fade");
    let mut registry = WindowStateRegistry::new(temp.ledger_store()).expect("init registry");
    let win = TestWindow::create_overlapped("HoverFadeWindow", RectI32::new(120, 120, 520, 420));

    registry
        .set_opacity_alpha(win.id(), 150)
        .expect("set semi-transparent target alpha");
    assert_eq!(win.layered_alpha(), Some(150));

    let bounds = get_extended_frame_bounds(win.id()).expect("query extended frame bounds");
    let inside_cursor = (
        bounds.left + bounds.width() / 2,
        bounds.top + bounds.height() / 2,
    );
    let outside_cursor = (bounds.left - 250, bounds.top - 250);

    let mut animator = HoverOpacityAnimator::default();
    let _ = HoverOpacityAnimator::get_cursor_screen_pos();

    // Outside bounds: no animation starts, alpha remains 150.
    animator.poll_with_cursor(outside_cursor, 900, 150, &mut registry);
    assert!(!animator.has_active_animations());
    assert_eq!(win.layered_alpha(), Some(150));

    // Cursor enters window bounds at t = 1000ms (fade_duration_ms = 150).
    animator.poll_with_cursor(inside_cursor, 1000, 150, &mut registry);
    assert!(animator.has_active_animations());

    // Mid-transition tick at t = 1075ms must interpolate real Win32 layered alpha smoothly.
    animator.tick_animations(1075, &mut registry);
    assert!(animator.has_active_animations());
    let mid_enter_alpha = win.layered_alpha().expect("layered alpha at t=1075ms");
    assert!(
        (151..=254).contains(&mid_enter_alpha),
        "expected intermediate alpha in 151..=254 at t=1075ms, got {mid_enter_alpha}"
    );

    // Completion tick at t = 1160ms reaches 255 and stops the 16ms frame timer.
    animator.tick_animations(1160, &mut registry);
    assert_eq!(win.layered_alpha(), Some(255));
    assert!(!animator.has_active_animations());
    assert!(
        registry
            .entry(win.id())
            .expect("managed entry")
            .hover_restored
    );

    // Cursor leaves window bounds at t = 2000ms.
    animator.poll_with_cursor(outside_cursor, 2000, 150, &mut registry);
    assert!(animator.has_active_animations());

    animator.tick_animations(2075, &mut registry);
    let mid_leave_alpha = win.layered_alpha().expect("layered alpha at t=2075ms");
    assert!(
        (151..=254).contains(&mid_leave_alpha),
        "expected intermediate fade-out alpha in 151..=254 at t=2075ms, got {mid_leave_alpha}"
    );

    animator.tick_animations(2160, &mut registry);
    assert_eq!(win.layered_alpha(), Some(150));
    assert!(!animator.has_active_animations());
    assert!(
        !registry
            .entry(win.id())
            .expect("managed entry")
            .hover_restored
    );

    // Re-enter to 255, then verify reset_all_hover_restores immediately snaps back to 150.
    animator.poll_with_cursor(inside_cursor, 3000, 150, &mut registry);
    animator.tick_animations(3160, &mut registry);
    assert_eq!(win.layered_alpha(), Some(255));

    animator.reset_all_hover_restores(&mut registry);
    assert!(!animator.has_active_animations());
    assert_eq!(win.layered_alpha(), Some(150));
    assert!(
        !registry
            .entry(win.id())
            .expect("managed entry")
            .hover_restored
    );
}

#[test]
fn privilege_token_cli_flags_and_wait_for_process_exit_round_trip() {
    let _is_elevated = is_current_process_elevated();

    let params_with_settings = build_elevated_relaunch_params(4242, true);
    assert_eq!(
        params_with_settings,
        "--elevated-relaunch --wait-pid=4242 --open-settings"
    );

    let parsed = parse_startup_cli_flags(params_with_settings.split_whitespace());
    assert_eq!(
        parsed,
        StartupCliFlags {
            elevated_relaunch: true,
            wait_pid: Some(4242),
            open_settings: true,
        }
    );

    let parsed_split_arg =
        parse_startup_cli_flags(["lumapane.exe", "--elevated-relaunch", "--wait-pid", "9001"]);
    assert_eq!(
        parsed_split_arg,
        StartupCliFlags {
            elevated_relaunch: true,
            wait_pid: Some(9001),
            open_settings: false,
        }
    );

    assert!(wait_for_process_exit(u32::MAX, 10));
}

#[test]
fn isolated_hkcu_registry_autostart_round_trip_and_raii_cleanup() {
    let exe_path = Path::new(r"C:\Program Files\LumaPane\lumapane.exe");
    let expected_cmd = format_registry_autostart_command(exe_path);
    assert_eq!(expected_cmd, r#""C:\Program Files\LumaPane\lumapane.exe""#);

    let subkey_snapshot: String;
    {
        let reg_guard = TempHkcuSubkeyGuard::new("autostart");
        subkey_snapshot = reg_guard.subkey().to_string();

        assert_eq!(
            get_hkcu_run_entry(reg_guard.subkey(), "LumaPane").expect("initial get"),
            None
        );

        set_hkcu_run_entry(reg_guard.subkey(), "LumaPane", exe_path).expect("set run entry");
        assert_eq!(
            get_hkcu_run_entry(reg_guard.subkey(), "LumaPane").expect("query after set"),
            Some(expected_cmd)
        );

        remove_hkcu_run_entry(reg_guard.subkey(), "LumaPane").expect("remove run entry");
        assert_eq!(
            get_hkcu_run_entry(reg_guard.subkey(), "LumaPane").expect("query after remove"),
            None
        );

        // Second removal must be idempotent Ok(()).
        remove_hkcu_run_entry(reg_guard.subkey(), "LumaPane")
            .expect("second idempotent remove run entry");
    }

    // Confirm TempHkcuSubkeyGuard removed the temporary subkey completely.
    let wide = to_wide_null(&subkey_snapshot);
    let mut hkey = HKEY::default();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wide.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
    };
    if status.is_ok() {
        unsafe {
            let _ = RegCloseKey(hkey);
        }
    }
    assert_eq!(status, ERROR_FILE_NOT_FOUND);
}

#[test]
fn admin_autostart_task_xml_escapes_entities_and_validates_schema() {
    let tricky_path = Path::new(r"C:\Apps\R&D's <Suite>\LumaPane\lumapane.exe");
    let xml = build_admin_autostart_task_xml(tricky_path);

    assert!(xml.contains("<LogonTrigger>"));
    assert!(xml.contains("<Enabled>true</Enabled>"));
    assert!(xml.contains("<LogonType>InteractiveToken</LogonType>"));
    assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
    assert!(xml.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
    assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
    assert!(xml.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
    assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
    assert!(xml.contains("<AllowHardTerminate>true</AllowHardTerminate>"));
    assert!(xml.contains("<StartWhenAvailable>true</StartWhenAvailable>"));
    assert!(xml.contains(
        "<Command>C:\\Apps\\R&amp;D&apos;s &lt;Suite&gt;\\LumaPane\\lumapane.exe</Command>"
    ));

    // In-memory COM Task Scheduler XSD validation without registering or modifying any live task.
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let should_uninit = hr == S_OK || hr == S_FALSE;
    if let Ok(service) =
        unsafe { CoCreateInstance::<_, ITaskService>(&TaskScheduler, None, CLSCTX_INPROC_SERVER) }
    {
        if let Ok(task_def) = unsafe { service.NewTask(0) } {
            unsafe {
                task_def
                    .SetXmlText(&BSTR::from(xml.as_str()))
                    .expect("Task Scheduler v1.2 XSD must accept generated XML");
            }
        }
    }
    if should_uninit {
        unsafe {
            CoUninitialize();
        }
    }
}

#[test]
fn win32_error_uac_cancelled_and_autostart_guard_map_to_ipc_error() {
    let uac_ipc = Win32Error::UacCancelled.to_ipc_error();
    assert_eq!(uac_ipc.code, "UAC_CANCELLED");
    assert_eq!(
        uac_ipc.message,
        "已取消管理员权限授权，当前继续以普通权限运行"
    );

    let err = sync_system_autostart(true, true, false, Path::new(r"C:\LumaPane\lumapane.exe"))
        .expect_err("unprivileged admin autostart must fail fast without touching system");
    let denied_ipc = err.to_ipc_error();
    assert_eq!(denied_ipc.code, "UIPI_ACCESS_DENIED");

    let invalid_ipc = Win32Error::InvalidWindow(HwndId::from_raw(99)).to_ipc_error();
    assert_eq!(invalid_ipc.code, "INVALID_WINDOW");

    let core_ipc = Win32Error::Core(CoreError::Validation {
        field: "opacity.hoverFadeDurationMs",
        message: "渐变时长超出范围".into(),
    })
    .to_ipc_error();
    assert_eq!(core_ipc.code, "VALIDATION_ERROR");

    let winapi_err = Win32Error::WinApi {
        context: "RegSetValueExW",
        source: windows::core::Error::from(ERROR_ACCESS_DENIED.to_hresult()),
    };
    assert_eq!(winapi_err.to_ipc_error().code, "WIN32_API_ERROR");
    assert_eq!(
        IpcError::from(Win32Error::UacCancelled).code,
        "UAC_CANCELLED"
    );
}

#[test]
fn hover_animator_supports_zero_duration_mid_fade_reversal_and_zero_ledger_disk_writes() {
    let temp = TempDirGuard::new("hover_edge_cases");
    let ledger_path = temp.path.join("recovery_ledger.json");
    let mut registry = WindowStateRegistry::new(temp.ledger_store()).expect("init registry");
    let win = TestWindow::create_overlapped("HoverEdgeWindow", RectI32::new(140, 140, 500, 400));

    registry
        .set_opacity_alpha(win.id(), 140)
        .expect("set target alpha 140");
    let ledger_before = fs::read_to_string(&ledger_path).expect("read initial ledger");

    let bounds = get_extended_frame_bounds(win.id()).expect("bounds");
    let inside = (bounds.left + 40, bounds.top + 40);
    let outside = (bounds.left - 120, bounds.top - 120);

    let mut animator = HoverOpacityAnimator::new();

    // Instant fade (fade_duration_ms == 0) snaps without leaving active tracks.
    animator.poll_with_cursor(inside, 500, 0, &mut registry);
    assert!(!animator.has_active_animations());
    assert_eq!(win.layered_alpha(), Some(255));

    animator.poll_with_cursor(outside, 540, 0, &mut registry);
    assert!(!animator.has_active_animations());
    assert_eq!(win.layered_alpha(), Some(140));

    // Mid-fade reversal: enter at t=1000, reverse out at t=1050 before reaching 255.
    animator.poll_with_cursor(inside, 1000, 150, &mut registry);
    animator.tick_animations(1050, &mut registry);
    let mid_alpha = win.layered_alpha().expect("mid alpha");
    assert!((141..=254).contains(&mid_alpha));

    animator.poll_with_cursor(outside, 1050, 150, &mut registry);
    assert!(animator.has_active_animations());
    assert_eq!(win.layered_alpha(), Some(mid_alpha));

    animator.tick_animations(1210, &mut registry);
    assert!(!animator.has_active_animations());
    assert_eq!(win.layered_alpha(), Some(140));

    // Verify zero disk writes occurred during hover ticks.
    let ledger_after = fs::read_to_string(&ledger_path).expect("read ledger after hover ticks");
    assert_eq!(ledger_before, ledger_after);

    // Turning off semi-transparency while a track is active prunes the track automatically.
    animator.poll_with_cursor(inside, 2000, 150, &mut registry);
    assert!(animator.has_active_animations());
    registry
        .set_opacity_alpha(win.id(), 255)
        .expect("disable opacity override");
    animator.poll_with_cursor(inside, 2040, 150, &mut registry);
    assert!(!animator.has_active_animations());
}

#[test]
fn hover_opacity_ignores_click_through_ghost_window_and_restores_target_alpha() {
    let temp = TempDirGuard::new("hover_click_through");
    let mut registry = WindowStateRegistry::new(temp.ledger_store()).expect("init registry");
    let win = TestWindow::create_overlapped("HoverGhostWindow", RectI32::new(150, 150, 510, 410));

    registry
        .set_opacity_alpha(win.id(), 145)
        .expect("set target alpha");
    let bounds = get_extended_frame_bounds(win.id()).expect("bounds");
    let inside = (bounds.left + 60, bounds.top + 60);

    let mut animator = HoverOpacityAnimator::new();
    // Hover before click-through restores alpha to 255.
    animator.poll_with_cursor(inside, 100, 0, &mut registry);
    assert_eq!(win.layered_alpha(), Some(255));

    // Enabling click-through must exempt the ghost window and immediately restore target_alpha (145).
    registry
        .set_click_through(win.id(), true)
        .expect("enable click-through");
    animator.poll_with_cursor(inside, 140, 0, &mut registry);
    assert_eq!(win.layered_alpha(), Some(145));
    assert!(!animator.has_active_animations());
    assert!(
        !HoverOpacityAnimator::needs_polling_timer(&registry, true),
        "polling timer should stop once click-through ghost window has returned to target_alpha"
    );

    let _ = registry.restore_all_windows();
}

#[test]
fn hover_opacity_suppresses_window_while_opacity_slider_preview_is_active() {
    let temp = TempDirGuard::new("hover_suppressed");
    let mut registry = WindowStateRegistry::new(temp.ledger_store()).expect("init registry");
    let win = TestWindow::create_overlapped("HoverSliderWindow", RectI32::new(160, 160, 520, 420));

    registry
        .set_opacity_alpha(win.id(), 130)
        .expect("set target alpha");
    let bounds = get_extended_frame_bounds(win.id()).expect("bounds");
    let inside = (bounds.left + 50, bounds.top + 50);

    let mut animator = HoverOpacityAnimator::new();
    // First hover restores to 255 when unsuppressed.
    animator.poll_with_cursor_and_suppression(inside, 100, 0, None, &mut registry);
    assert_eq!(win.layered_alpha(), Some(255));

    // Once the Opacity sub-panel suppresses this HWND, alpha immediately previews target_alpha (130)
    // and stays at updated slider values even while cursor remains inside bounds.
    animator.poll_with_cursor_and_suppression(inside, 140, 0, Some(win.id()), &mut registry);
    assert_eq!(win.layered_alpha(), Some(130));

    registry
        .set_opacity_alpha(win.id(), 175)
        .expect("simulate slider drag to 175");
    animator.poll_with_cursor_and_suppression(inside, 180, 150, Some(win.id()), &mut registry);
    assert_eq!(win.layered_alpha(), Some(175));
    assert!(!animator.has_active_animations());

    let _ = registry.restore_all_windows();
}

#[test]
fn hover_opacity_ignores_window_occluded_by_another_top_level_window() {
    let temp = TempDirGuard::new("hover_occluded");
    let mut registry = WindowStateRegistry::new(temp.ledger_store()).expect("init registry");

    let back_win =
        TestWindow::create_overlapped("HoverBackWindow", RectI32::new(120, 120, 560, 460));
    let front_win =
        TestWindow::create_overlapped("HoverFrontOccluding", RectI32::new(220, 200, 520, 420));

    // Ensure front_win sits strictly above back_win in Z-order.
    unsafe {
        let _ = SetWindowPos(
            front_win.hwnd,
            windows::Win32::UI::WindowsAndMessaging::HWND_TOPMOST,
            0,
            0,
            0,
            0,
            windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                | SWP_NOACTIVATE,
        );
    }
    pump_messages();

    registry
        .set_opacity_alpha(back_win.id(), 140)
        .expect("set target alpha on back window");

    let back_bounds = get_extended_frame_bounds(back_win.id()).expect("back bounds");
    let front_bounds = get_extended_frame_bounds(front_win.id()).expect("front bounds");
    let occluded_pt = (front_bounds.left + 40, front_bounds.top + 40);
    let exposed_pt = (back_bounds.left + 20, back_bounds.top + 20);

    let mut animator = HoverOpacityAnimator::new();

    // Point covered by front_win must NOT trigger hover restore on back_win.
    animator.poll_with_cursor(occluded_pt, 100, 0, &mut registry);
    assert_eq!(back_win.layered_alpha(), Some(140));

    // Exposed point on back_win triggers hover restore to 255.
    animator.poll_with_cursor(exposed_pt, 140, 0, &mut registry);
    assert_eq!(back_win.layered_alpha(), Some(255));

    let _ = registry.restore_all_windows();
}
