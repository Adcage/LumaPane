use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};

use lumapane_core::{AppConfig, CompiledAppRules, HwndId, NormalizedCropRect, RectI32};
use lumapane_overlay::{
    compute_aspect_locked_corner_resize, compute_crop_pixel_rect, compute_hover_zoom_rect,
    hit_test_pip_corner, AnchorCommand, AnchorOverlayManager, D2dContext, OverlayMouseButton,
    PipCommand, PipCorner, PipHostInputEvent, PipManager, PipMiniBarButton, PIP_GHOST_ALPHA,
    PIP_HOST_CLASS_NAME,
};
use lumapane_win32::{
    get_dpi_for_hwnd, get_virtual_screen_bounds, get_window_class_name, get_window_rect_raw,
    hwnd_from_id, id_from_hwnd, is_window_minimized, is_window_visible, scale_dip_to_px,
    WindowStateRegistry,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetUpdateRect, InvalidateRect,
    RedrawWindow, HGDIOBJ, HRGN, PAINTSTRUCT, RDW_INVALIDATE, RDW_UPDATENOW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetLayeredWindowAttributes,
    GetWindowDisplayAffinity, GetWindowLongPtrW, IsWindow, IsWindowVisible, PeekMessageW,
    RegisterClassW, SendMessageW, SetWindowPos, ShowWindow, TranslateMessage, UnregisterClassW,
    CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE, HWND_TOP, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA,
    MA_ACTIVATE, MA_NOACTIVATE, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_EX_STYLE, WM_CAPTURECHANGED, WM_CHAR,
    WM_IME_CHAR, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_OVERLAPPEDWINDOW,
};

static DPI_INIT: Once = Once::new();
static TEST_CLASS_SEQ: AtomicU64 = AtomicU64::new(1);
static PIP_TEST_LOCK: Mutex<()> = Mutex::new(());

fn ensure_dpi_aware() {
    DPI_INIT.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

const fn pack_signed_lparam_xy(x: i16, y: i16) -> LPARAM {
    let lo = (x as u16) as usize;
    let hi = ((y as u16) as usize) << 16;
    LPARAM((hi | lo) as isize)
}

const fn pack_wheel_wparam(delta: i16, key_flags: u16) -> WPARAM {
    let lo = key_flags as usize;
    let hi = ((delta as u16) as usize) << 16;
    WPARAM(hi | lo)
}

const fn rect_center(rect: RectI32) -> (i32, i32) {
    (
        rect.left + (rect.right - rect.left) / 2,
        rect.top + (rect.bottom - rect.top) / 2,
    )
}

unsafe extern "system" fn test_target_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_PAINT {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        if !hdc.is_invalid() && !hdc.0.is_null() {
            let brush = CreateSolidBrush(COLORREF(0x00D8_7824));
            if !brush.is_invalid() && !brush.0.is_null() {
                let rc = RECT {
                    left: 0,
                    top: 0,
                    right: 2048,
                    bottom: 2048,
                };
                let _ = FillRect(hdc, &rc, brush);
                let _ = DeleteObject(HGDIOBJ(brush.0));
            }
        }
        let _ = EndPaint(hwnd, &ps);
        return LRESULT(0);
    }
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

struct TestTargetWindow {
    hwnd: HWND,
    class_wide: Vec<u16>,
    hinstance: HINSTANCE,
}

impl TestTargetWindow {
    fn create(bounds: RectI32, title: &str) -> Self {
        ensure_dpi_aware();
        let seq = TEST_CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let class_name = format!("PipTargetTest_{}_{}", std::process::id(), seq);
        let class_wide = to_wide_null(&class_name);
        let title_wide = to_wide_null(title);

        let hinstance = unsafe {
            let module = GetModuleHandleW(PCWSTR::null()).expect("GetModuleHandleW");
            HINSTANCE(module.0)
        };

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(test_target_wnd_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_wide.as_ptr()),
            ..Default::default()
        };

        let atom = unsafe { RegisterClassW(&wc) };
        assert_ne!(atom, 0, "RegisterClassW failed for {class_name}");

        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_wide.as_ptr()),
                PCWSTR(title_wide.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                bounds.left,
                bounds.top,
                bounds.width(),
                bounds.height(),
                HWND::default(),
                None,
                hinstance,
                None,
            )
            .expect("CreateWindowExW")
        };

        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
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

    fn destroy_now(&self) {
        unsafe {
            if IsWindow(self.hwnd).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
        pump_messages();
    }
}

impl Drop for TestTargetWindow {
    fn drop(&mut self) {
        self.destroy_now();
        unsafe {
            let _ = UnregisterClassW(PCWSTR(self.class_wide.as_ptr()), self.hinstance);
        }
        pump_messages();
    }
}

fn send_left_click_screen(hwnd: HWND, window_top_left: (i32, i32), screen_pt: (i32, i32)) {
    let cx = (screen_pt.0 - window_top_left.0) as i16;
    let cy = (screen_pt.1 - window_top_left.1) as i16;
    let lparam = pack_signed_lparam_xy(cx, cy);
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, WPARAM(0), lparam);
        SendMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), lparam);
        SendMessageW(hwnd, WM_LBUTTONUP, WPARAM(0), lparam);
    }
}

fn send_right_click_screen(hwnd: HWND, window_top_left: (i32, i32), screen_pt: (i32, i32)) {
    let cx = (screen_pt.0 - window_top_left.0) as i16;
    let cy = (screen_pt.1 - window_top_left.1) as i16;
    let lparam = pack_signed_lparam_xy(cx, cy);
    unsafe {
        SendMessageW(hwnd, WM_MOUSEMOVE, WPARAM(0), lparam);
        SendMessageW(hwnd, WM_RBUTTONDOWN, WPARAM(2), lparam);
        SendMessageW(hwnd, WM_RBUTTONUP, WPARAM(0), lparam);
    }
}

#[test]
fn pure_geometry_crop_corner_resize_and_hover_zoom_invariants() {
    assert_eq!(
        compute_crop_pixel_rect(800, 600, None),
        RectI32::new(0, 0, 800, 600)
    );
    assert_eq!(
        compute_crop_pixel_rect(
            800,
            600,
            Some(NormalizedCropRect {
                x: 0.25,
                y: 0.10,
                width: 0.50,
                height: 0.80,
            }),
        ),
        RectI32::new(200, 60, 600, 540)
    );
    // Out-of-range and degenerate inputs still clamp to >= 1x1 inside [0..source_w, 0..source_h].
    let clamped = compute_crop_pixel_rect(
        100,
        80,
        Some(NormalizedCropRect {
            x: 0.999,
            y: -0.5,
            width: 0.0001,
            height: 5.0,
        }),
    );
    assert!(clamped.left >= 0 && clamped.right <= 100 && clamped.width() >= 1);
    assert!(clamped.top >= 0 && clamped.bottom <= 80 && clamped.height() >= 1);

    // 4-corner hit zones at 96 DPI (14px x 14px).
    assert_eq!(
        hit_test_pip_corner(240, 180, 4, 5, 96),
        Some(PipCorner::TopLeft)
    );
    assert_eq!(
        hit_test_pip_corner(240, 180, 235, 6, 96),
        Some(PipCorner::TopRight)
    );
    assert_eq!(
        hit_test_pip_corner(240, 180, 3, 172, 96),
        Some(PipCorner::BottomLeft)
    );
    assert_eq!(
        hit_test_pip_corner(240, 180, 230, 175, 96),
        Some(PipCorner::BottomRight)
    );
    assert_eq!(hit_test_pip_corner(240, 180, 120, 90, 96), None);

    // Aspect-locked resize across opposite-corner anchors.
    let base = RectI32::new(200, 200, 400, 350); // 200x150, aspect 4:3
    let aspect = 4.0 / 3.0;
    let br = compute_aspect_locked_corner_resize(
        base,
        PipCorner::BottomRight,
        520,
        440,
        aspect,
        140,
        900,
    );
    assert_eq!((br.left, br.top), (200, 200));
    assert_eq!((br.width(), br.height()), (320, 240));

    let tl =
        compute_aspect_locked_corner_resize(base, PipCorner::TopLeft, 120, 140, aspect, 140, 900);
    assert_eq!((tl.right, tl.bottom), (400, 350));
    assert_eq!((tl.width(), tl.height()), (280, 210));

    // Centered hover zoom clamped inside monitor work_rect.
    let work = RectI32::new(0, 0, 1920, 1040);
    let zoomed = compute_hover_zoom_rect(RectI32::new(1700, 860, 1900, 1020), 1.5, work);
    assert_eq!((zoomed.width(), zoomed.height()), (300, 240));
    assert!(zoomed.right <= work.right && zoomed.bottom <= work.bottom);
}

#[test]
fn dwm_thumbnail_keepalive_hide_and_exact_original_placement_restore() {
    let _guard = PIP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let initial_target_rect = RectI32::new(120, 140, 720, 540);
    let target_a = TestTargetWindow::create(initial_target_rect, "PiP KeepAlive Target A");
    let raw_before = get_window_rect_raw(target_a.id()).expect("raw rect before PiP");
    assert_eq!(raw_before, initial_target_rect);

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let mut pip_mgr = PipManager::new();

    let mut config = AppConfig::default();
    config.pip.hide_original_window = true;

    let entered = pip_mgr
        .toggle_pip(&mut d2d, target_a.id(), None, &config, &mut registry)
        .expect("toggle_pip enter");
    assert!(entered);
    assert_eq!(pip_mgr.active_pip_count(), 1);
    pump_messages();

    let snap = pip_mgr
        .pip_session_snapshot(target_a.id())
        .expect("active PiP snapshot");
    assert!(snap.hide_original_active);
    assert!(!snap.frozen);
    assert!(!snap.interact_enabled);

    let pip_raw = hwnd_from_id(snap.pip_hwnd);
    assert!(unsafe { IsWindow(pip_raw).as_bool() });
    assert!(unsafe { IsWindowVisible(pip_raw).as_bool() });
    assert_eq!(get_window_class_name(snap.pip_hwnd), PIP_HOST_CLASS_NAME);

    let ex_style = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(pip_raw, GWL_EXSTYLE) } as u32);
    let required_ex = WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
    assert_eq!(ex_style & required_ex, required_ex);

    let mut affinity: u32 = 0;
    unsafe { GetWindowDisplayAffinity(pip_raw, &mut affinity) }
        .expect("GetWindowDisplayAffinity on PipHost");
    assert_eq!(affinity, WDA_NONE.0);

    pip_mgr.set_exclude_from_capture(true);
    unsafe { GetWindowDisplayAffinity(pip_raw, &mut affinity) }
        .expect("GetWindowDisplayAffinity on PipHost after exclude");
    assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE.0);

    pip_mgr.set_exclude_from_capture(false);
    unsafe { GetWindowDisplayAffinity(pip_raw, &mut affinity) }
        .expect("GetWindowDisplayAffinity on PipHost after restore");
    assert_eq!(affinity, WDA_NONE.0);

    let ma = unsafe { SendMessageW(pip_raw, WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0)) };
    assert_eq!(ma.0, MA_NOACTIVATE as isize);

    // Source window A MUST remain IsWindowVisible == true (never SW_HIDE and never minimized!)
    // while moved to the 2x2 keep-alive virtual desktop corner in WindowStateRegistry.
    assert!(is_window_visible(target_a.id()));
    assert!(!is_window_minimized(target_a.id()));
    let reg_entry = registry
        .entry(target_a.id())
        .expect("target A tracked in registry");
    assert!(reg_entry.pip_hidden_active);
    assert_eq!(reg_entry.saved_rect, Some(initial_target_rect));

    let vscreen = get_virtual_screen_bounds();
    let hidden_raw = get_window_rect_raw(target_a.id()).expect("raw rect during PiP");
    assert_eq!(hidden_raw.left, vscreen.right - 2);
    assert_eq!(hidden_raw.top, vscreen.bottom - 2);

    // Live runtime override (`ToolbarCommand::SetPipHideOriginal(false)` -> `true`) restores & re-hides A on the fly.
    pip_mgr
        .set_hide_original_override(false, &mut registry)
        .expect("disable hide_original live");
    assert_eq!(
        get_window_rect_raw(target_a.id()).expect("live restored rect"),
        initial_target_rect
    );
    pip_mgr
        .set_hide_original_override(true, &mut registry)
        .expect("re-enable hide_original live");
    let rehidden_raw = get_window_rect_raw(target_a.id()).expect("re-hidden rect");
    assert_eq!(rehidden_raw.left, vscreen.right - 2);

    // Toggle PiP off -> PipHost is destroyed and A returns 100% to (120, 140, 720, 540) & baseline registry.
    let still_active = pip_mgr
        .toggle_pip(&mut d2d, target_a.id(), None, &config, &mut registry)
        .expect("toggle_pip exit");
    assert!(!still_active);
    assert_eq!(pip_mgr.active_pip_count(), 0);
    pump_messages();

    assert!(!unsafe { IsWindow(pip_raw).as_bool() });
    let restored_raw = get_window_rect_raw(target_a.id()).expect("restored raw rect");
    assert_eq!(restored_raw, initial_target_rect);
    assert!(registry.entry(target_a.id()).is_none());
    assert!(registry.is_empty());
}

#[test]
fn normalized_rc_source_crop_aspect_ratio_corner_resize_and_hover_zoom() {
    let _guard = PIP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestTargetWindow::create(RectI32::new(100, 120, 900, 720), "PiP Crop & Resize");
    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let mut pip_mgr = PipManager::new();

    let mut config = AppConfig::default();
    config.pip.hide_original_window = false;
    config.pip.hover_zoom_scale = 1.5;

    assert!(pip_mgr
        .toggle_pip(&mut d2d, target.id(), None, &config, &mut registry)
        .expect("enter PiP"));
    pump_messages();

    // Apply normalized crop (0.25, 0.10, 0.50, 0.80) and verify rcSource & aspect ratio update.
    let crop = NormalizedCropRect {
        x: 0.25,
        y: 0.10,
        width: 0.50,
        height: 0.80,
    };
    pip_mgr
        .set_crop_rect(target.id(), Some(crop.clone()))
        .expect("set_crop_rect");
    pump_messages();

    let snap_cropped = pip_mgr
        .pip_session_snapshot(target.id())
        .expect("cropped snapshot");
    let expected_crop_px = compute_crop_pixel_rect(
        snap_cropped.source_size.0,
        snap_cropped.source_size.1,
        Some(crop),
    );
    assert_eq!(snap_cropped.crop_pixel_rect, expected_crop_px);

    let expected_aspect =
        (expected_crop_px.width() as f32) / (expected_crop_px.height().max(1) as f32);
    let actual_base_h_for_w =
        ((snap_cropped.base_rect.width() as f32) / expected_aspect).round() as i32;
    assert!(
        (snap_cropped.base_rect.height() - actual_base_h_for_w).abs() <= 2,
        "cropped PiP base_rect {:?} should match expected aspect {:.4}",
        snap_cropped.base_rect,
        expected_aspect
    );

    // Simulate dragging bottom-right corner handle (+90px width) while cursor leaves outside.
    let pip_raw = hwnd_from_id(snap_cropped.pip_hwnd);
    let old_base = snap_cropped.base_rect;
    let grab_cx = (old_base.width() - 4) as i16;
    let grab_cy = (old_base.height() - 4) as i16;
    let drag_cx = grab_cx + 90;
    let drag_cy = grab_cy + ((90.0_f32 / expected_aspect).round() as i16);

    unsafe {
        let down_lp = pack_signed_lparam_xy(grab_cx, grab_cy);
        let move_lp = pack_signed_lparam_xy(drag_cx, drag_cy);
        SendMessageW(pip_raw, WM_LBUTTONDOWN, WPARAM(1), down_lp);
        SendMessageW(pip_raw, WM_MOUSEMOVE, WPARAM(1), move_lp);
        SendMessageW(pip_raw, WM_LBUTTONUP, WPARAM(0), move_lp);
    }
    let _ = pip_mgr
        .tick_with_cursor(&mut d2d, 100, (-500, -500), &config, &mut registry)
        .expect("tick after corner resize");
    pump_messages();

    let snap_resized = pip_mgr
        .pip_session_snapshot(target.id())
        .expect("resized snapshot");
    assert_eq!(snap_resized.base_rect.left, old_base.left);
    assert_eq!(snap_resized.base_rect.top, old_base.top);
    assert!(
        snap_resized.base_rect.width() > old_base.width() + 70,
        "expected resized width > {}, got {}",
        old_base.width() + 70,
        snap_resized.base_rect.width()
    );
    let expected_resized_h =
        ((snap_resized.base_rect.width() as f32) / expected_aspect).round() as i32;
    assert!(
        (snap_resized.base_rect.height() - expected_resized_h).abs() <= 2,
        "resized PiP {:?} must preserve cropped aspect ratio (expected height ~{})",
        snap_resized.base_rect,
        expected_resized_h
    );

    // Hover inside non-interact PiP with hover_zoom_scale = 1.5 -> displayed_rect scales ~1.5x.
    let inside_pt = rect_center(snap_resized.base_rect);
    let _ = pip_mgr
        .tick_with_cursor(&mut d2d, 200, inside_pt, &config, &mut registry)
        .expect("tick hover enter");
    pump_messages();

    let snap_zoomed = pip_mgr
        .pip_session_snapshot(target.id())
        .expect("zoomed snapshot");
    assert!(snap_zoomed.hover_zoomed);
    let expected_zoom_w = ((snap_resized.base_rect.width() as f32) * 1.5).round() as i32;
    let expected_zoom_h = ((snap_resized.base_rect.height() as f32) * 1.5).round() as i32;
    assert!((snap_zoomed.displayed_rect.width() - expected_zoom_w).abs() <= 2);
    assert!((snap_zoomed.displayed_rect.height() - expected_zoom_h).abs() <= 2);

    let win_zoomed = get_window_rect_raw(snap_zoomed.pip_hwnd).expect("zoomed PipHost rect");
    assert_eq!(win_zoomed.width(), snap_zoomed.displayed_rect.width());
    assert_eq!(win_zoomed.height(), snap_zoomed.displayed_rect.height());

    // Cursor leaves both PiP and mini-bar -> displayed_rect returns 100% to base_rect!
    let _ = pip_mgr
        .tick_with_cursor(&mut d2d, 300, (-500, -500), &config, &mut registry)
        .expect("tick hover leave");
    pump_messages();

    let snap_unzoomed = pip_mgr
        .pip_session_snapshot(target.id())
        .expect("unzoomed snapshot");
    assert!(!snap_unzoomed.hover_zoomed);
    assert_eq!(snap_unzoomed.displayed_rect, snap_resized.base_rect);

    pip_mgr.shutdown_all(&mut registry);
}

#[test]
fn freeze_mode_minibar_controls_interact_queue_and_drag_vs_click_exit() {
    let _guard = PIP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let initial_rect = RectI32::new(150, 160, 790, 620);
    let target = TestTargetWindow::create(initial_rect, "PiP MiniBar & Freeze Target");

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let mut pip_mgr = PipManager::new();

    let mut config = AppConfig::default();
    config.pip.hide_original_window = true;
    config.pip.hover_zoom_scale = 1.0;

    assert!(pip_mgr
        .toggle_pip(&mut d2d, target.id(), None, &config, &mut registry)
        .expect("enter PiP"));
    pump_messages();

    let snap0 = pip_mgr
        .pip_session_snapshot(target.id())
        .expect("initial snapshot");
    let hover_pt = rect_center(snap0.displayed_rect);

    // Hover PiP to reveal PipMiniBar.
    let cmds = pip_mgr
        .tick_with_cursor(&mut d2d, 100, hover_pt, &config, &mut registry)
        .expect("tick reveal minibar");
    assert!(cmds.is_empty());
    pump_messages();

    let snap_hover = pip_mgr
        .pip_session_snapshot(target.id())
        .expect("hovered snapshot");
    assert!(snap_hover.minibar_visible);
    let minibar_raw = hwnd_from_id(snap_hover.minibar_hwnd);
    assert!(unsafe { IsWindowVisible(minibar_raw).as_bool() });
    assert_eq!(
        get_window_class_name(snap_hover.minibar_hwnd),
        "LumaPane.PipMiniBar"
    );

    let minibar_rect = get_window_rect_raw(snap_hover.minibar_hwnd).expect("minibar rect");
    let minibar_origin = (minibar_rect.left, minibar_rect.top);
    let pip_raw = hwnd_from_id(snap_hover.pip_hwnd);

    // Exercise synchronous WM_PAINT on PipHost in live (`frozen = false`) backdrop state:
    // InvalidateRect marks an update region dirty, and RedrawWindow(RDW_UPDATENOW) runs PaintGuard
    // (`BeginPaint` / `EndPaint`) + `OwnedBrush` synchronously, validating the update region.
    unsafe {
        assert!(InvalidateRect(pip_raw, None, false).as_bool());
        assert!(GetUpdateRect(pip_raw, None, false).as_bool());
        assert!(RedrawWindow(
            pip_raw,
            None,
            HRGN::default(),
            RDW_INVALIDATE | RDW_UPDATENOW
        )
        .as_bool());
        assert!(!GetUpdateRect(pip_raw, None, false).as_bool());
    }

    // 1. Click Freeze on PipMiniBar -> snapshot.frozen == true, then exercise synchronous WM_PAINT
    //    over the zero-TLS-borrow `Rc<PremultipliedDibSurface>` `StretchBlt` path and surface replacement.
    let freeze_rect = pip_mgr
        .minibar_button_screen_rect(target.id(), PipMiniBarButton::Freeze)
        .expect("Freeze button rect");
    send_left_click_screen(minibar_raw, minibar_origin, rect_center(freeze_rect));
    let _ = pip_mgr
        .tick_with_cursor(
            &mut d2d,
            150,
            rect_center(freeze_rect),
            &config,
            &mut registry,
        )
        .expect("tick click Freeze");
    pump_messages();
    assert!(
        pip_mgr
            .pip_session_snapshot(target.id())
            .expect("after freeze")
            .frozen
    );
    unsafe {
        assert!(InvalidateRect(pip_raw, None, false).as_bool());
        assert!(GetUpdateRect(pip_raw, None, false).as_bool());
        assert!(RedrawWindow(
            pip_raw,
            None,
            HRGN::default(),
            RDW_INVALIDATE | RDW_UPDATENOW
        )
        .as_bool());
        assert!(!GetUpdateRect(pip_raw, None, false).as_bool());
    }
    assert!(pip_mgr
        .set_frozen(target.id(), true)
        .expect("re-capture frozen surface with outside-borrow drop"));
    unsafe {
        assert!(RedrawWindow(
            pip_raw,
            None,
            HRGN::default(),
            RDW_INVALIDATE | RDW_UPDATENOW
        )
        .as_bool());
        assert!(!GetUpdateRect(pip_raw, None, false).as_bool());
    }

    // 2. Click Interact on PipMiniBar -> snapshot.interact_enabled == true & events drain cleanly.
    let interact_rect = pip_mgr
        .minibar_button_screen_rect(target.id(), PipMiniBarButton::Interact)
        .expect("Interact button rect");
    send_left_click_screen(minibar_raw, minibar_origin, rect_center(interact_rect));
    let _ = pip_mgr
        .tick_with_cursor(
            &mut d2d,
            200,
            rect_center(interact_rect),
            &config,
            &mut registry,
        )
        .expect("tick click Interact");
    pump_messages();
    assert!(
        pip_mgr
            .pip_session_snapshot(target.id())
            .expect("after interact")
            .interact_enabled
    );

    // While interact_enabled == true, interior click + wheel + key events on PipHost do NOT exit PiP
    // and are drained via drain_interact_events!
    unsafe {
        let interior_lp = pack_signed_lparam_xy(60, 60);
        SendMessageW(pip_raw, WM_LBUTTONDOWN, WPARAM(1), interior_lp);
        SendMessageW(pip_raw, WM_LBUTTONUP, WPARAM(0), interior_lp);
        SendMessageW(
            pip_raw,
            WM_MOUSEWHEEL,
            pack_wheel_wparam(120, 0),
            pack_signed_lparam_xy(300, 300),
        );
        SendMessageW(pip_raw, WM_KEYDOWN, WPARAM(0x41), LPARAM(1));
        SendMessageW(pip_raw, WM_CHAR, WPARAM('a' as usize), LPARAM(1));
        SendMessageW(pip_raw, WM_KEYUP, WPARAM(0x41), LPARAM(1));
    }
    let _ = pip_mgr
        .tick_with_cursor(&mut d2d, 220, hover_pt, &config, &mut registry)
        .expect("tick with interact events");
    let interact_events = pip_mgr.drain_interact_events(target.id());
    assert!(interact_events.iter().any(|ev| matches!(
        ev,
        PipHostInputEvent::MouseDown {
            button: OverlayMouseButton::Left,
            x: 60,
            y: 60,
            ..
        }
    )));
    assert!(interact_events
        .iter()
        .any(|ev| matches!(ev, PipHostInputEvent::MouseWheel { delta: 120, .. })));
    assert!(interact_events
        .iter()
        .any(|ev| matches!(ev, PipHostInputEvent::Char { ch_utf16: 97, .. })));
    assert_eq!(pip_mgr.active_pip_count(), 1);

    // 3. Click Crop on PipMiniBar -> emits PipCommand::StartCrop(target).
    let crop_btn_rect = pip_mgr
        .minibar_button_screen_rect(target.id(), PipMiniBarButton::Crop)
        .expect("Crop button rect");
    send_left_click_screen(minibar_raw, minibar_origin, rect_center(crop_btn_rect));
    let crop_cmds = pip_mgr
        .tick_with_cursor(
            &mut d2d,
            250,
            rect_center(crop_btn_rect),
            &config,
            &mut registry,
        )
        .expect("tick click Crop");
    assert_eq!(crop_cmds, vec![PipCommand::StartCrop(target.id())]);

    // 4. Click GhostOpacity: left-click toggles PiP independent 70% <-> 100% alpha;
    //    right-click toggles WS_EX_TRANSPARENT click-through and top 36dp hover still rescues it!
    let ghost_rect = pip_mgr
        .minibar_button_screen_rect(target.id(), PipMiniBarButton::GhostOpacity)
        .expect("GhostOpacity button rect");
    send_left_click_screen(minibar_raw, minibar_origin, rect_center(ghost_rect));
    let _ = pip_mgr
        .tick_with_cursor(
            &mut d2d,
            300,
            rect_center(ghost_rect),
            &config,
            &mut registry,
        )
        .expect("tick left click GhostOpacity");
    let snap_ghost = pip_mgr
        .pip_session_snapshot(target.id())
        .expect("ghost alpha snapshot");
    assert_eq!(snap_ghost.pip_alpha, PIP_GHOST_ALPHA);

    let mut actual_alpha: u8 = 0;
    let mut lwa_flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
    unsafe {
        GetLayeredWindowAttributes(pip_raw, None, Some(&mut actual_alpha), Some(&mut lwa_flags))
    }
    .expect("GetLayeredWindowAttributes on PipHost");
    assert_eq!(actual_alpha, PIP_GHOST_ALPHA);
    assert_eq!(lwa_flags, LWA_ALPHA);

    // Right-click GhostOpacity -> enables per-PiP click-through (`WS_EX_TRANSPARENT`).
    send_right_click_screen(minibar_raw, minibar_origin, rect_center(ghost_rect));
    let _ = pip_mgr
        .tick_with_cursor(
            &mut d2d,
            350,
            rect_center(ghost_rect),
            &config,
            &mut registry,
        )
        .expect("tick right click GhostOpacity on");
    let snap_ct = pip_mgr
        .pip_session_snapshot(target.id())
        .expect("click-through snapshot");
    assert!(snap_ct.pip_click_through);
    let pip_ex_ct = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(pip_raw, GWL_EXSTYLE) } as u32);
    assert_ne!(pip_ex_ct & WS_EX_TRANSPARENT, WINDOW_EX_STYLE(0));

    // Move cursor outside -> PipMiniBar hides.
    let _ = pip_mgr
        .tick_with_cursor(&mut d2d, 400, (-500, -500), &config, &mut registry)
        .expect("tick leave click-through PiP");
    assert!(
        !pip_mgr
            .pip_session_snapshot(target.id())
            .expect("hidden minibar")
            .minibar_visible
    );

    // Hover top 36dp rescue zone of click-through PiP -> PipMiniBar reappears and right-click rescues click-through!
    let dpi = get_dpi_for_hwnd(snap_ct.pip_hwnd);
    let rescue_pt = (
        snap_ct.displayed_rect.left + snap_ct.displayed_rect.width() / 2,
        snap_ct.displayed_rect.top + scale_dip_to_px(12.0, dpi),
    );
    let _ = pip_mgr
        .tick_with_cursor(&mut d2d, 450, rescue_pt, &config, &mut registry)
        .expect("tick rescue top 36dp zone");
    assert!(
        pip_mgr
            .pip_session_snapshot(target.id())
            .expect("rescued minibar")
            .minibar_visible
    );

    let rescued_mb_rect = get_window_rect_raw(snap_hover.minibar_hwnd).expect("rescued mb rect");
    let rescued_ghost_rect = pip_mgr
        .minibar_button_screen_rect(target.id(), PipMiniBarButton::GhostOpacity)
        .expect("rescued GhostOpacity rect");
    send_right_click_screen(
        minibar_raw,
        (rescued_mb_rect.left, rescued_mb_rect.top),
        rect_center(rescued_ghost_rect),
    );
    let _ = pip_mgr
        .tick_with_cursor(
            &mut d2d,
            500,
            rect_center(rescued_ghost_rect),
            &config,
            &mut registry,
        )
        .expect("tick rescue click-through off");
    assert!(
        !pip_mgr
            .pip_session_snapshot(target.id())
            .expect("click-through off")
            .pip_click_through
    );

    // Reposition PiP via set_pip_window_position (Stage 5 Auto-Move entry point),
    // disable Interact mode via toggle_interact, then drag PiP interior by (+70, +45).
    pip_mgr
        .set_pip_window_position(target.id(), 300, 260)
        .expect("set_pip_window_position");
    let interact_now = pip_mgr
        .toggle_interact(&mut d2d, target.id())
        .expect("toggle_interact off");
    assert!(!interact_now);

    let before_drag = pip_mgr
        .pip_session_snapshot(target.id())
        .expect("before drag")
        .base_rect;
    assert_eq!((before_drag.left, before_drag.top), (300, 260));
    unsafe {
        let down_lp = pack_signed_lparam_xy(50, 60);
        let move_lp = pack_signed_lparam_xy(120, 105);
        SendMessageW(pip_raw, WM_LBUTTONDOWN, WPARAM(1), down_lp);
        SendMessageW(pip_raw, WM_MOUSEMOVE, WPARAM(1), move_lp);
        SendMessageW(pip_raw, WM_LBUTTONUP, WPARAM(0), move_lp);
    }
    let _ = pip_mgr
        .tick_with_cursor(&mut d2d, 550, (-500, -500), &config, &mut registry)
        .expect("tick interior drag");
    pump_messages();

    let after_drag = pip_mgr
        .pip_session_snapshot(target.id())
        .expect("after drag still active")
        .base_rect;
    assert_eq!(pip_mgr.active_pip_count(), 1);
    assert_eq!(after_drag.left, before_drag.left + 70);
    assert_eq!(after_drag.top, before_drag.top + 45);

    // Click PiP interior without dragging (< 5dp) -> exits PiP and restores target window A!
    unsafe {
        let click_lp = pack_signed_lparam_xy(60, 60);
        SendMessageW(pip_raw, WM_LBUTTONDOWN, WPARAM(1), click_lp);
        SendMessageW(pip_raw, WM_LBUTTONUP, WPARAM(0), click_lp);
    }
    let _ = pip_mgr
        .tick_with_cursor(
            &mut d2d,
            600,
            (after_drag.left + 60, after_drag.top + 60),
            &config,
            &mut registry,
        )
        .expect("tick click-to-exit");
    pump_messages();

    assert_eq!(pip_mgr.active_pip_count(), 0);
    assert!(!unsafe { IsWindow(pip_raw).as_bool() });
    assert_eq!(
        get_window_rect_raw(target.id()).expect("restored target rect"),
        initial_rect
    );
    assert!(registry.is_empty());

    // Re-enter PiP and verify MiniBar Close button + on_target_destroyed cleanup.
    assert!(pip_mgr
        .toggle_pip(&mut d2d, target.id(), None, &config, &mut registry)
        .expect("re-enter PiP for minibar close"));
    let snap_re = pip_mgr
        .pip_session_snapshot(target.id())
        .expect("re-entered snapshot");
    let _ = pip_mgr
        .tick_with_cursor(
            &mut d2d,
            650,
            rect_center(snap_re.displayed_rect),
            &config,
            &mut registry,
        )
        .expect("reveal minibar for close");
    let mb_raw_re = hwnd_from_id(snap_re.minibar_hwnd);
    let mb_rc_re = get_window_rect_raw(snap_re.minibar_hwnd).expect("mb rect re");
    let close_btn_rc = pip_mgr
        .minibar_button_screen_rect(target.id(), PipMiniBarButton::Close)
        .expect("Close button rect");
    send_left_click_screen(
        mb_raw_re,
        (mb_rc_re.left, mb_rc_re.top),
        rect_center(close_btn_rc),
    );
    let _ = pip_mgr
        .tick_with_cursor(
            &mut d2d,
            700,
            rect_center(close_btn_rc),
            &config,
            &mut registry,
        )
        .expect("click Close button");
    pump_messages();
    assert_eq!(pip_mgr.active_pip_count(), 0);
    assert_eq!(
        get_window_rect_raw(target.id()).expect("restored after minibar Close"),
        initial_rect
    );

    // Verify on_target_destroyed purges session & registry cleanly when target window dies.
    assert!(pip_mgr
        .toggle_pip(&mut d2d, target.id(), None, &config, &mut registry)
        .expect("enter PiP before target destroy"));
    let orphan_pip_raw = hwnd_from_id(
        pip_mgr
            .pip_session_snapshot(target.id())
            .expect("orphan snap")
            .pip_hwnd,
    );
    let dead_id = target.id();
    target.destroy_now();
    pip_mgr.on_target_destroyed(dead_id, &mut registry);
    pump_messages();
    assert_eq!(pip_mgr.active_pip_count(), 0);
    assert!(!unsafe { IsWindow(orphan_pip_raw).as_bool() });
    assert!(registry.is_empty());
}

#[test]
fn batch_macros_shrink_all_minimize_to_anchors_restore_and_exit_all() {
    let _guard = PIP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let rect_a = RectI32::new(100, 120, 660, 500);
    let rect_b = RectI32::new(260, 220, 840, 620);
    let target_a = TestTargetWindow::create(rect_a, "Batch PiP Window A");
    let target_b = TestTargetWindow::create(rect_b, "Batch PiP Window B");

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let mut anchors = AnchorOverlayManager::new();
    let mut pip_mgr = PipManager::new();

    let mut config = AppConfig::default();
    config.pip.hide_original_window = true;
    let rules = CompiledAppRules::compile(&config.app_rules).expect("compile rules");

    let candidates = [target_a.id(), target_b.id()];
    let shrunk = pip_mgr
        .shrink_all_non_minimized(
            &mut d2d,
            Some(&candidates),
            None,
            &config,
            &rules,
            &mut registry,
        )
        .expect("shrink_all_non_minimized");
    assert_eq!(shrunk, 2);
    assert_eq!(pip_mgr.active_pip_count(), 2);
    pump_messages();

    let pip_a_hwnd = hwnd_from_id(
        pip_mgr
            .pip_session_snapshot(target_a.id())
            .expect("snap A")
            .pip_hwnd,
    );
    let pip_b_hwnd = hwnd_from_id(
        pip_mgr
            .pip_session_snapshot(target_b.id())
            .expect("snap B")
            .pip_hwnd,
    );
    assert!(unsafe { IsWindowVisible(pip_a_hwnd).as_bool() });
    assert!(unsafe { IsWindowVisible(pip_b_hwnd).as_bool() });

    // MinimizeAllPip hides active PiP windows and registers PiP badges on AnchorOverlayManager.
    let minimized = pip_mgr
        .minimize_all_pip_to_anchors(&mut anchors)
        .expect("minimize_all_pip_to_anchors");
    assert_eq!(minimized, 2);
    pump_messages();

    assert!(!unsafe { IsWindowVisible(pip_a_hwnd).as_bool() });
    assert!(!unsafe { IsWindowVisible(pip_b_hwnd).as_bool() });
    assert!(
        pip_mgr
            .pip_session_snapshot(target_a.id())
            .expect("min A")
            .minimized_to_anchor
    );

    anchors
        .refresh_layout(&mut d2d, Some(&candidates), None, &config, &rules)
        .expect("anchors refresh_layout");
    pump_messages();

    let spec_a = anchors
        .anchor_visual_spec(target_a.id())
        .expect("anchor visual spec A");
    let spec_b = anchors
        .anchor_visual_spec(target_b.id())
        .expect("anchor visual spec B");
    assert!(spec_a.has_pip_badge);
    assert!(spec_b.has_pip_badge);

    // Clicking anchor A emits AnchorCommand::RestorePip(A) -> restore_minimized_pip brings A's PiP back!
    let anchor_a_hwnd = hwnd_from_id(anchors.anchor_hwnd_for(target_a.id()).expect("anchor A"));
    let anchor_a_rect = anchors
        .anchor_screen_rect(target_a.id())
        .expect("anchor A screen rect");
    send_left_click_screen(
        anchor_a_hwnd,
        (anchor_a_rect.left, anchor_a_rect.top),
        rect_center(anchor_a_rect),
    );
    let anchor_cmds = anchors
        .tick(&mut d2d, 100, Some(&candidates), None, &config, &rules)
        .expect("anchors tick");
    assert_eq!(anchor_cmds, vec![AnchorCommand::RestorePip(target_a.id())]);

    let restored_a = pip_mgr
        .restore_minimized_pip(&mut d2d, target_a.id(), &mut anchors)
        .expect("restore_minimized_pip A");
    assert!(restored_a);
    pump_messages();
    assert!(unsafe { IsWindowVisible(pip_a_hwnd).as_bool() });
    assert!(!unsafe { IsWindowVisible(pip_b_hwnd).as_bool() });

    // ExitAllPip destroys all PiP windows (active + minimized) and restores both A and B to original rects!
    let exited = pip_mgr
        .exit_all_pip(&mut registry, Some(&mut anchors))
        .expect("exit_all_pip");
    assert_eq!(exited, 2);
    assert_eq!(pip_mgr.active_pip_count(), 0);
    pump_messages();

    assert!(!unsafe { IsWindow(pip_a_hwnd).as_bool() });
    assert!(!unsafe { IsWindow(pip_b_hwnd).as_bool() });
    assert_eq!(
        get_window_rect_raw(target_a.id()).expect("restored A rect"),
        rect_a
    );
    assert_eq!(
        get_window_rect_raw(target_b.id()).expect("restored B rect"),
        rect_b
    );
    assert!(registry.is_empty());
}

#[test]
fn pip_interact_mode_enables_keyboard_activation_ime_char_and_hover_zoom_corner_resize_uses_base_rect() {
    let _guard = PIP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestTargetWindow::create(
        RectI32::new(160, 120, 760, 520),
        "PiP Interact Keyboard & Zoom Resize",
    );
    let mut d2d = D2dContext::new().expect("D2dContext");
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let mut config = AppConfig::default();
    config.pip.hover_zoom_scale = 1.5;

    let mut pip_mgr = PipManager::new();
    let active = pip_mgr
        .toggle_pip(&mut d2d, target.id(), None, &config, &mut registry)
        .expect("enter PiP");
    assert!(active);

    let snap = pip_mgr.pip_session_snapshot(target.id()).expect("snap");
    let pip_raw = hwnd_from_id(snap.pip_hwnd);
    let base_rect = snap.base_rect;

    // 1. Read-only mode must remain strictly MA_NOACTIVATE.
    let ma_readonly = unsafe { SendMessageW(pip_raw, WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0)) };
    assert_eq!(ma_readonly.0, MA_NOACTIVATE as isize);

    // 2. Hover-zoom to 1.5x, then grab bottom-right corner to resize -> base_rect must NOT jump to 1.5x!
    pip_mgr
        .tick_with_cursor(&mut d2d, 20, rect_center(base_rect), &config, &mut registry)
        .expect("hover zoom tick");
    let zoomed = pip_mgr.pip_session_snapshot(target.id()).expect("zoomed snap");
    assert!(zoomed.hover_zoomed);
    assert!(zoomed.displayed_rect.width() > base_rect.width() + 20);

    let corner_cx = (zoomed.displayed_rect.width() - 3) as i16;
    let corner_cy = (zoomed.displayed_rect.height() - 3) as i16;
    unsafe {
        let _ = SendMessageW(
            pip_raw,
            WM_LBUTTONDOWN,
            WPARAM(0),
            pack_signed_lparam_xy(corner_cx, corner_cy),
        );
        // Lose capture before moving: base_rect must stay at unzoomed base_rect, never 1.5x!
        let _ = SendMessageW(pip_raw, WM_CAPTURECHANGED, WPARAM(0), LPARAM(0));
    }
    pip_mgr
        .tick_with_cursor(&mut d2d, 40, (10, 10), &config, &mut registry)
        .expect("after corner press & capture lost");
    let after_corner = pip_mgr.pip_session_snapshot(target.id()).expect("after corner");
    assert!(!after_corner.hover_zoomed);
    assert_eq!(
        after_corner.base_rect, base_rect,
        "starting a corner resize from hover-zoomed PiP must anchor to base_rect, not 1.5x zoomed rect"
    );

    // 3. Enabling Interact mode allows on-demand keyboard activation and forwards WM_IME_CHAR.
    pip_mgr
        .set_interact(target.id(), true)
        .expect("enable interact");
    let ma_interact = unsafe { SendMessageW(pip_raw, WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0)) };
    assert_eq!(
        ma_interact.0, MA_ACTIVATE as isize,
        "Interact mode must return MA_ACTIVATE on non-corner clicks so real keyboard input reaches PipHost"
    );

    // WM_KILLFOCUS restores WS_EX_NOACTIVATE cleanly.
    unsafe {
        let _ = SendMessageW(pip_raw, WM_KILLFOCUS, WPARAM(0), LPARAM(0));
    }
    let ex_after_blur = unsafe { GetWindowLongPtrW(pip_raw, GWL_EXSTYLE) } as u32;
    assert_ne!(
        ex_after_blur & WS_EX_NOACTIVATE.0,
        0,
        "WM_KILLFOCUS must restore WS_EX_NOACTIVATE on PipHost"
    );

    // WM_IME_CHAR enqueues a PipHostInputEvent::Char with the Chinese UTF-16 code unit ('中' = 0x4E2D).
    unsafe {
        let _ = SendMessageW(pip_raw, WM_IME_CHAR, WPARAM(0x4E2D), LPARAM(1));
    }
    pip_mgr
        .tick_with_cursor(&mut d2d, 60, (10, 10), &config, &mut registry)
        .expect("tick IME char");
    let interact_events = pip_mgr.drain_interact_events(target.id());
    assert!(
        interact_events.iter().any(|ev| matches!(
            ev,
            PipHostInputEvent::Char { ch_utf16: 0x4E2D, .. }
        )),
        "WM_IME_CHAR must be queued for interact forwarding, got {interact_events:?}"
    );

    // Disabling Interact mode restores MA_NOACTIVATE and WS_EX_NOACTIVATE.
    pip_mgr
        .set_interact(target.id(), false)
        .expect("disable interact");
    let ma_after_disable = unsafe { SendMessageW(pip_raw, WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0)) };
    assert_eq!(ma_after_disable.0, MA_NOACTIVATE as isize);

    pip_mgr.shutdown_all(&mut registry);
}

#[test]
fn hovering_pip_minibar_ghost_button_displays_left_right_click_tooltip() {
    let _guard = PIP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestTargetWindow::create(
        RectI32::new(160, 120, 760, 520),
        "PiP MiniBar Tooltip Target",
    );
    let mut d2d = D2dContext::new().expect("D2dContext");
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let config = AppConfig::default();

    let mut pip_mgr = PipManager::new();
    pip_mgr
        .toggle_pip(&mut d2d, target.id(), None, &config, &mut registry)
        .expect("enter PiP");
    let snap = pip_mgr.pip_session_snapshot(target.id()).expect("snap");

    // First hover over PiP body so mini-bar appears.
    pip_mgr
        .tick_with_cursor(&mut d2d, 100, rect_center(snap.base_rect), &config, &mut registry)
        .expect("reveal minibar");
    let ghost_btn = pip_mgr
        .minibar_button_screen_rect(target.id(), PipMiniBarButton::GhostOpacity)
        .expect("GhostOpacity button rect");
    let ghost_pt = rect_center(ghost_btn);

    // At t=200 (0ms hover on GhostOpacity) -> tooltip not visible yet.
    pip_mgr
        .tick_with_cursor(&mut d2d, 200, ghost_pt, &config, &mut registry)
        .expect("hover ghost start");
    assert_eq!(pip_mgr.active_tooltip_text(), None);

    // At t=500 (300ms >= 260ms) -> tooltip explains both left-click and right-click actions!
    pip_mgr
        .tick_with_cursor(&mut d2d, 500, ghost_pt, &config, &mut registry)
        .expect("hover ghost tooltip");
    assert_eq!(
        pip_mgr.active_tooltip_text(),
        Some("左键半透明 · 右键点击穿透")
    );
    assert!(pip_mgr.tooltip_screen_rect().is_some());

    // Moving away hides tooltip immediately.
    pip_mgr
        .tick_with_cursor(&mut d2d, 550, (10, 10), &config, &mut registry)
        .expect("leave minibar");
    assert_eq!(pip_mgr.active_tooltip_text(), None);

    pip_mgr.shutdown_all(&mut registry);
}
