use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Once;

use base64::Engine as _;
use lumapane_core::{HwndId, RectI32};
use lumapane_win32::apps::{
    enumerate_running_apps, extract_window_or_exe_icon_data_url,
    extract_window_or_exe_icon_premultiplied_bgra32,
};
use lumapane_win32::dpi::{
    get_dpi_for_hwnd, get_monitor_bounds_for_hwnd, get_virtual_screen_bounds, hwnd_from_id,
    id_from_hwnd, scale_dip_to_px, scale_dip_to_px_f32, BASE_DPI,
};
use lumapane_win32::error::Win32Error;
use lumapane_win32::window::{
    enumerate_visible_top_level_windows, get_caption_minimize_rect, get_extended_frame_bounds,
    get_window_class_name, get_window_process_info, get_window_rect_raw, get_window_title,
    is_eligible_target_window, is_eligible_target_window_with_pid_policy,
    is_screenshot_capture_signature, is_shell_or_system_blacklisted_class, is_valid_window,
    is_window_cloaked, is_window_fullscreen, is_window_maximized, is_window_minimized,
    is_window_visible, is_windows_11_or_newer, query_window_corner_kind, WindowCornerKind,
    LUMAPANE_OVERLAY_CLASS_PREFIX,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW, RegisterClassW,
    SetWindowPos, ShowWindow, TranslateMessage, UnregisterClassW, CS_HREDRAW, CS_VREDRAW, HWND_TOP,
    MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE,
    WINDOW_STYLE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW, WS_POPUP,
};

static DPI_INIT: Once = Once::new();
static CLASS_SEQ: AtomicU64 = AtomicU64::new(1);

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

struct TestWindow {
    hwnd: HWND,
    class_wide: Vec<u16>,
    hinstance: HINSTANCE,
}

impl TestWindow {
    fn create(
        class_prefix: &str,
        title: &str,
        style: WINDOW_STYLE,
        ex_style: WINDOW_EX_STYLE,
        bounds: RectI32,
        show: bool,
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

        if show {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            pump_messages();
        }

        Self {
            hwnd,
            class_wide,
            hinstance,
        }
    }

    fn id(&self) -> HwndId {
        id_from_hwnd(self.hwnd)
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
fn dpi_monitor_and_extended_bounds_work_on_real_window() {
    let win = TestWindow::create(
        "LumaPaneInspectNormal",
        "LumaPane Bounds Test Window",
        WS_OVERLAPPEDWINDOW,
        WS_EX_NOACTIVATE,
        RectI32::new(120, 120, 760, 540),
        true,
    );
    let id = win.id();

    assert_eq!(hwnd_from_id(id), win.hwnd);
    assert!(is_valid_window(id));
    assert!(is_window_visible(id));
    assert!(!is_window_minimized(id));
    assert!(!is_window_maximized(id));
    assert!(!is_window_cloaked(id));

    let dpi = get_dpi_for_hwnd(id);
    assert!(dpi >= BASE_DPI, "expected dpi >= 96, got {dpi}");
    assert_eq!(scale_dip_to_px(100.0, BASE_DPI), 100);
    assert_eq!(scale_dip_to_px(100.0, 144), 150);
    assert!((scale_dip_to_px_f32(8.0, 144) - 12.0).abs() < 0.01);

    let raw = get_window_rect_raw(id).expect("raw rect should succeed");
    let bounds = get_extended_frame_bounds(id).expect("extended bounds should succeed");
    assert!(raw.width() > 0 && raw.height() > 0);
    assert!(bounds.width() > 0 && bounds.height() > 0);
    assert!(
        bounds.width() <= raw.width(),
        "extended frame width ({}) should not exceed raw width ({})",
        bounds.width(),
        raw.width()
    );

    let mon = get_monitor_bounds_for_hwnd(id).expect("monitor bounds should succeed");
    assert!(mon.monitor_rect.width() > 0 && mon.monitor_rect.height() > 0);
    assert!(mon.work_rect.width() > 0 && mon.work_rect.height() > 0);

    let virtual_screen = get_virtual_screen_bounds();
    assert!(virtual_screen.width() >= mon.monitor_rect.width());
    assert!(virtual_screen.height() >= mon.monitor_rect.height());

    assert!(matches!(
        get_window_rect_raw(HwndId::from_raw(0)),
        Err(Win32Error::InvalidWindow(_))
    ));
}

#[test]
fn eligibility_filters_pid_toolwindow_overlay_class_and_hidden_windows() {
    let normal = TestWindow::create(
        "LumaPaneInspectEligible",
        "LumaPane Eligible Window",
        WS_OVERLAPPEDWINDOW,
        WS_EX_NOACTIVATE,
        RectI32::new(140, 140, 660, 500),
        true,
    );
    let current_pid = std::process::id();

    assert!(
        !is_eligible_target_window(normal.id(), current_pid),
        "own-process window must be excluded when current_pid is filtered"
    );
    assert!(
        is_eligible_target_window_with_pid_policy(normal.id(), None),
        "visible overlapped window should be eligible when excluded_pid is None"
    );

    let visible_windows = enumerate_visible_top_level_windows(None);
    assert!(
        visible_windows.contains(&normal.id()),
        "enumerate_visible_top_level_windows(None) should include visible normal test window"
    );

    let tool = TestWindow::create(
        "LumaPaneInspectTool",
        "LumaPane Tool Window",
        WS_OVERLAPPEDWINDOW,
        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        RectI32::new(160, 160, 560, 460),
        true,
    );
    assert!(
        !is_eligible_target_window_with_pid_policy(tool.id(), None),
        "WS_EX_TOOLWINDOW without WS_EX_APPWINDOW must be excluded"
    );

    let overlay_class = format!("{LUMAPANE_OVERLAY_CLASS_PREFIX}TestOverlay");
    let overlay = TestWindow::create(
        &overlay_class,
        "LumaPane Overlay Class Window",
        WS_OVERLAPPEDWINDOW,
        WS_EX_NOACTIVATE,
        RectI32::new(180, 180, 580, 480),
        true,
    );
    assert!(is_shell_or_system_blacklisted_class(
        &get_window_class_name(overlay.id())
    ));
    assert!(
        !is_eligible_target_window_with_pid_policy(overlay.id(), None),
        "LumaPane.* overlay class must be excluded"
    );

    let hidden = TestWindow::create(
        "LumaPaneInspectHidden",
        "LumaPane Hidden Window",
        WS_OVERLAPPEDWINDOW,
        WS_EX_NOACTIVATE,
        RectI32::new(200, 200, 600, 500),
        false,
    );
    unsafe {
        let _ = ShowWindow(hidden.hwnd, SW_HIDE);
    }
    pump_messages();
    assert!(!is_window_visible(hidden.id()));
    assert!(
        !is_eligible_target_window_with_pid_policy(hidden.id(), None),
        "hidden window must be excluded"
    );
}

#[test]
fn caption_minimize_rect_and_corner_kind_match_window_geometry() {
    let win = TestWindow::create(
        "LumaPaneInspectCaption",
        "LumaPane Caption & Corner Test",
        WS_OVERLAPPEDWINDOW,
        WS_EX_NOACTIVATE,
        RectI32::new(150, 150, 830, 610),
        true,
    );
    let id = win.id();
    let bounds = get_extended_frame_bounds(id).expect("extended frame bounds");
    let min_rect = get_caption_minimize_rect(id).expect("caption minimize rect");

    assert!(min_rect.width() > 0 && min_rect.height() > 0);
    let center_x = (min_rect.left + min_rect.right) / 2;
    let window_mid_x = (bounds.left + bounds.right) / 2;
    assert!(
        center_x > window_mid_x && min_rect.right <= bounds.right + 16,
        "minimize rect {min_rect:?} should lie near top-right of window {bounds:?}"
    );
    assert!(
        min_rect.top >= bounds.top - 16 && min_rect.top <= bounds.top + 80,
        "minimize rect top ({}) should lie near window top ({})",
        min_rect.top,
        bounds.top
    );

    assert_eq!(
        query_window_corner_kind(id, false),
        WindowCornerKind::Square
    );
    assert_eq!(WindowCornerKind::Square.radius_px(96), 0.0);
    assert!((WindowCornerKind::RoundSmall.radius_px(96) - 4.0).abs() < 0.01);
    assert!((WindowCornerKind::RoundDefault.radius_px(192) - 16.0).abs() < 0.01);

    if is_windows_11_or_newer() {
        assert_ne!(query_window_corner_kind(id, true), WindowCornerKind::Square);
    } else {
        assert_eq!(query_window_corner_kind(id, true), WindowCornerKind::Square);
    }
}

#[test]
fn fullscreen_detection_distinguishes_normal_and_borderless_monitor_window() {
    let normal = TestWindow::create(
        "LumaPaneInspectNonFs",
        "LumaPane Normal Window",
        WS_OVERLAPPEDWINDOW,
        WS_EX_NOACTIVATE,
        RectI32::new(160, 160, 660, 510),
        true,
    );
    assert!(!is_window_fullscreen(normal.id()));

    let mon = get_monitor_bounds_for_hwnd(normal.id()).expect("monitor bounds");
    let fs = TestWindow::create(
        "LumaPaneInspectFs",
        "LumaPane Fullscreen Popup",
        WS_POPUP,
        WS_EX_NOACTIVATE,
        mon.monitor_rect,
        true,
    );

    unsafe {
        let _ = SetWindowPos(
            fs.hwnd,
            HWND_TOP,
            mon.monitor_rect.left,
            mon.monitor_rect.top,
            mon.monitor_rect.width(),
            mon.monitor_rect.height(),
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    pump_messages();

    assert!(
        is_window_fullscreen(fs.id()),
        "borderless WS_POPUP sized to monitor_rect {:?} should be detected as fullscreen",
        mon.monitor_rect
    );
    assert!(is_screenshot_capture_signature("ScreenClippingHost", ""));
    assert!(is_screenshot_capture_signature("Qt5QWindowIcon", "Snipaste.exe"));
    assert!(!is_screenshot_capture_signature("Notepad", "notepad.exe"));
}

#[test]
fn enumerate_running_apps_finds_test_window_with_valid_png_icon() {
    let unique_title = format!("LumaPane Enumerate Test {}", std::process::id());
    let win = TestWindow::create(
        "LumaPaneInspectApps",
        &unique_title,
        WS_OVERLAPPEDWINDOW,
        WS_EX_NOACTIVATE,
        RectI32::new(180, 180, 720, 540),
        true,
    );
    let id = win.id();

    assert_eq!(get_window_title(id), unique_title);
    let proc_info = get_window_process_info(id).expect("process info should be available");
    assert_eq!(proc_info.pid, std::process::id());
    assert!(proc_info.exe_name.ends_with(".exe"));
    assert!(!proc_info.exe_path.is_empty());

    let direct_icon = extract_window_or_exe_icon_data_url(id, &proc_info.exe_path)
        .expect("icon data URL should be extracted");
    assert!(direct_icon.starts_with("data:image/png;base64,"));

    let premul_bgra = extract_window_or_exe_icon_premultiplied_bgra32(id, &proc_info.exe_path)
        .expect("premultiplied 32x32 BGRA icon bytes should be extracted");
    assert_eq!(premul_bgra.len(), 32 * 32 * 4);
    assert!(
        premul_bgra.as_chunks::<4>().0.iter().any(|px| px[3] > 0),
        "extracted 32x32 BGRA icon must contain visible non-zero alpha pixels"
    );
    for px in premul_bgra.as_chunks::<4>().0 {
        let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
        assert!(
            b <= a && g <= a && r <= a,
            "premultiplied BGRA pixel [{b}, {g}, {r}, {a}] must satisfy B,G,R <= A"
        );
    }

    let apps = enumerate_running_apps(None);
    let found = apps
        .iter()
        .find(|app| app.hwnd == id)
        .expect("visible titled test window should appear in enumerate_running_apps(None)");

    assert_eq!(found.pid, std::process::id());
    assert_eq!(found.title, unique_title);
    assert_eq!(found.exe_name, proc_info.exe_name);
    assert!(!found.class_name.is_empty());

    let icon_url = found
        .icon_data_url
        .as_deref()
        .expect("test window should produce a PNG icon data URL");
    let encoded = icon_url
        .strip_prefix("data:image/png;base64,")
        .expect("icon URL must start with data:image/png;base64,");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .expect("icon payload must be valid base64");
    assert!(
        bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "decoded icon bytes must start with PNG magic signature"
    );
}
