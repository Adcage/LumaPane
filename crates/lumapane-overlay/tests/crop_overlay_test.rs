use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};

use lumapane_core::{AppConfig, HwndId, NormalizedCropRect, RectI32};
use lumapane_overlay::{
    apply_eight_handle_resize, compute_crop_pixel_rect, filter_and_sort_candidate_blocks,
    find_smallest_enclosing_block, normalized_crop_to_screen_rect,
    screen_selection_to_normalized_crop, snap_coordinate_to_edges, CropActionButton, CropHandle,
    CropInteractionPhase, CropOutcome, CropSelectorOverlay, D2dContext, PipManager,
    CROP_HOTKEY_ID_CANCEL, CROP_HOTKEY_ID_CONFIRM,
};
use lumapane_win32::{
    get_extended_frame_bounds, get_virtual_screen_bounds, get_window_class_name,
    get_window_rect_raw, hwnd_from_id, id_from_hwnd, WindowStateRegistry,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, HGDIOBJ, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetWindowDisplayAffinity, GetWindowLongPtrW, IsWindow, IsWindowVisible, PeekMessageW,
    RegisterClassW, SendMessageW, SetWindowPos, ShowWindow, TranslateMessage, UnregisterClassW,
    CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE, HWND_TOP, MA_NOACTIVATE, MSG, PM_REMOVE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_EX_STYLE,
    WM_CAPTURECHANGED, WM_HOTKEY, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSW, WS_CHILD, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

static DPI_INIT: Once = Once::new();
static TEST_CLASS_SEQ: AtomicU64 = AtomicU64::new(1);
static CROP_TEST_LOCK: Mutex<()> = Mutex::new(());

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

const fn rect_center(rect: RectI32) -> (i32, i32) {
    (
        rect.left + (rect.right - rect.left) / 2,
        rect.top + (rect.bottom - rect.top) / 2,
    )
}

fn rects_approx_eq(a: RectI32, b: RectI32, tol_px: i32) -> bool {
    (a.left - b.left).abs() <= tol_px
        && (a.top - b.top).abs() <= tol_px
        && (a.right - b.right).abs() <= tol_px
        && (a.bottom - b.bottom).abs() <= tol_px
}

unsafe extern "system" fn test_panel_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_PAINT {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        if !hdc.is_invalid() && !hdc.0.is_null() {
            let brush = CreateSolidBrush(COLORREF(0x0044_3022));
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

struct TestCompositeWindow {
    hwnd: HWND,
    children: Vec<HWND>,
    class_wide: Vec<u16>,
    hinstance: HINSTANCE,
}

impl TestCompositeWindow {
    fn create(bounds: RectI32, title: &str) -> Self {
        ensure_dpi_aware();
        let seq = TEST_CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let class_name = format!("CropTargetTest_{}_{}", std::process::id(), seq);
        let class_wide = to_wide_null(&class_name);
        let title_wide = to_wide_null(title);

        let hinstance = unsafe {
            let module = GetModuleHandleW(PCWSTR::null()).expect("GetModuleHandleW");
            HINSTANCE(module.0)
        };

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(test_panel_wnd_proc),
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
            .expect("CreateWindowExW parent")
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
            children: Vec::new(),
            class_wide,
            hinstance,
        }
    }

    fn add_child_panel(&mut self, client_rect: RectI32, label: &str) -> HwndId {
        let label_wide = to_wide_null(label);
        let child = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(self.class_wide.as_ptr()),
                PCWSTR(label_wide.as_ptr()),
                WS_CHILD | WS_VISIBLE,
                client_rect.left,
                client_rect.top,
                client_rect.width(),
                client_rect.height(),
                self.hwnd,
                None,
                self.hinstance,
                None,
            )
            .expect("CreateWindowExW child panel")
        };
        pump_messages();
        self.children.push(child);
        id_from_hwnd(child)
    }

    fn client_size(&self) -> (i32, i32) {
        let mut rc = RECT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut rc).expect("GetClientRect");
        }
        (rc.right - rc.left, rc.bottom - rc.top)
    }

    fn id(&self) -> HwndId {
        id_from_hwnd(self.hwnd)
    }

    fn destroy_now(&mut self) {
        for child in self.children.drain(..) {
            unsafe {
                if IsWindow(child).as_bool() {
                    let _ = DestroyWindow(child);
                }
            }
        }
        unsafe {
            if IsWindow(self.hwnd).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
        pump_messages();
    }
}

impl Drop for TestCompositeWindow {
    fn drop(&mut self) {
        self.destroy_now();
        unsafe {
            let _ = UnregisterClassW(PCWSTR(self.class_wide.as_ptr()), self.hinstance);
        }
        pump_messages();
    }
}

fn send_left_click_screen(overlay_hwnd: HWND, overlay_origin: (i32, i32), screen_pt: (i32, i32)) {
    let cx = (screen_pt.0 - overlay_origin.0) as i16;
    let cy = (screen_pt.1 - overlay_origin.1) as i16;
    let lparam = pack_signed_lparam_xy(cx, cy);
    unsafe {
        SendMessageW(overlay_hwnd, WM_MOUSEMOVE, WPARAM(0), lparam);
        SendMessageW(overlay_hwnd, WM_LBUTTONDOWN, WPARAM(1), lparam);
        SendMessageW(overlay_hwnd, WM_LBUTTONUP, WPARAM(0), lparam);
    }
}

fn send_left_drag_screen(
    overlay_hwnd: HWND,
    overlay_origin: (i32, i32),
    from_screen: (i32, i32),
    to_screen: (i32, i32),
) {
    let down_lp = pack_signed_lparam_xy(
        (from_screen.0 - overlay_origin.0) as i16,
        (from_screen.1 - overlay_origin.1) as i16,
    );
    let mid_lp = pack_signed_lparam_xy(
        ((from_screen.0 + to_screen.0) / 2 - overlay_origin.0) as i16,
        ((from_screen.1 + to_screen.1) / 2 - overlay_origin.1) as i16,
    );
    let up_lp = pack_signed_lparam_xy(
        (to_screen.0 - overlay_origin.0) as i16,
        (to_screen.1 - overlay_origin.1) as i16,
    );
    unsafe {
        SendMessageW(overlay_hwnd, WM_MOUSEMOVE, WPARAM(0), down_lp);
        SendMessageW(overlay_hwnd, WM_LBUTTONDOWN, WPARAM(1), down_lp);
        SendMessageW(overlay_hwnd, WM_MOUSEMOVE, WPARAM(1), mid_lp);
        SendMessageW(overlay_hwnd, WM_MOUSEMOVE, WPARAM(1), up_lp);
        SendMessageW(overlay_hwnd, WM_LBUTTONUP, WPARAM(0), up_lp);
    }
}

fn send_right_click_screen(overlay_hwnd: HWND, overlay_origin: (i32, i32), screen_pt: (i32, i32)) {
    let cx = (screen_pt.0 - overlay_origin.0) as i16;
    let cy = (screen_pt.1 - overlay_origin.1) as i16;
    let lparam = pack_signed_lparam_xy(cx, cy);
    unsafe {
        SendMessageW(overlay_hwnd, WM_MOUSEMOVE, WPARAM(0), lparam);
        SendMessageW(overlay_hwnd, WM_RBUTTONDOWN, WPARAM(2), lparam);
        SendMessageW(overlay_hwnd, WM_RBUTTONUP, WPARAM(0), lparam);
    }
}

#[test]
fn normalized_crop_roundtrip_clamping_magnetic_snap_and_all_eight_resize_handles() {
    // 1. DWM shadow offset round-trip (raw includes 7px left/right/bottom resize shadow).
    let raw_dwm = RectI32::new(93, 100, 907, 707);
    let visible_dwm = RectI32::new(100, 100, 900, 700);
    let sel_dwm = RectI32::new(260, 148, 640, 408);

    let norm_dwm =
        screen_selection_to_normalized_crop(sel_dwm, raw_dwm).expect("valid DWM selection");
    let rc_source =
        compute_crop_pixel_rect(raw_dwm.width(), raw_dwm.height(), Some(norm_dwm.clone()));
    let expected_rel = RectI32::new(
        sel_dwm.left - raw_dwm.left,
        sel_dwm.top - raw_dwm.top,
        sel_dwm.right - raw_dwm.left,
        sel_dwm.bottom - raw_dwm.top,
    );
    assert!(
        rects_approx_eq(rc_source, expected_rel, 1),
        "rc_source {:?} must match relative selection {:?} within <= 1px",
        rc_source,
        expected_rel
    );
    let back_screen = normalized_crop_to_screen_rect(norm_dwm, raw_dwm, visible_dwm);
    assert!(
        rects_approx_eq(back_screen, sel_dwm, 1),
        "round-trip screen rect {:?} must match {:?} within <= 1px",
        back_screen,
        sel_dwm
    );

    // 2. Negative multi-monitor coordinates round-trip.
    let raw_neg = RectI32::new(-1927, -240, -633, 567);
    let vis_neg = RectI32::new(-1920, -240, -640, 560);
    let sel_neg = RectI32::new(-1700, -180, -920, 410);
    let norm_neg =
        screen_selection_to_normalized_crop(sel_neg, raw_neg).expect("negative monitor selection");
    let rc_neg = compute_crop_pixel_rect(raw_neg.width(), raw_neg.height(), Some(norm_neg.clone()));
    assert!((rc_neg.width() - sel_neg.width()).abs() <= 1);
    assert!((rc_neg.height() - sel_neg.height()).abs() <= 1);
    let back_neg = normalized_crop_to_screen_rect(norm_neg, raw_neg, vis_neg);
    assert!(rects_approx_eq(back_neg, sel_neg, 1));

    // 3. Partially out-of-bounds selection clamps cleanly; disjoint/empty returns None; tiny clamps to 5%.
    let partial_oob = RectI32::new(50, 60, 400, 300);
    let norm_oob = screen_selection_to_normalized_crop(partial_oob, raw_dwm)
        .expect("partially out-of-bounds selection should clamp to intersection");
    assert!((norm_oob.x - 0.0).abs() < 1e-4);
    assert!((norm_oob.y - 0.0).abs() < 1e-4);

    assert!(
        screen_selection_to_normalized_crop(RectI32::new(2000, 2000, 2400, 2300), raw_dwm)
            .is_none()
    );
    assert!(
        screen_selection_to_normalized_crop(RectI32::new(200, 200, 200, 300), raw_dwm).is_none()
    );
    assert!(
        screen_selection_to_normalized_crop(sel_dwm, RectI32::new(100, 100, 100, 100)).is_none()
    );

    let tiny_corner = RectI32::new(902, 702, 906, 706);
    let norm_tiny =
        screen_selection_to_normalized_crop(tiny_corner, raw_dwm).expect("tiny selection clamps");
    assert!(norm_tiny.x <= 0.95 + 1e-5);
    assert!(norm_tiny.y <= 0.95 + 1e-5);
    assert!((norm_tiny.width - 0.05).abs() < 1e-4);
    assert!((norm_tiny.height - 0.05).abs() < 1e-4);

    // 4. Candidate block filtering, deduplication (<= 2px), sorting ascending by area, and smallest block hit-test.
    let bounds = RectI32::new(100, 100, 900, 700); // 800x600, area = 480_000
    let raw_candidates = vec![
        RectI32::new(100, 100, 900, 695), // ~99.1% wrapper -> discarded (>= 97%)
        RectI32::new(110, 110, 128, 200), // 18px wide -> discarded (< 24px)
        RectI32::new(260, 140, 880, 660), // large outer pane (620x520)
        RectI32::new(261, 141, 879, 661), // near-duplicate within <= 2px -> deduplicated
        RectI32::new(300, 180, 680, 440), // nested video player (380x260)
        RectI32::new(108, 140, 252, 660), // left sidebar (144x520)
    ];
    let filtered = filter_and_sort_candidate_blocks(&raw_candidates, bounds, 24);
    assert_eq!(filtered.len(), 3);
    assert!(filtered[0].area() <= filtered[1].area() && filtered[1].area() <= filtered[2].area());

    // Point inside nested video player hits the video player (smallest enclosing block), NOT the outer pane!
    assert_eq!(
        find_smallest_enclosing_block((420, 260), &filtered),
        Some(RectI32::new(300, 180, 680, 440))
    );
    // Point inside outer pane but outside nested video player hits the outer pane!
    assert_eq!(
        find_smallest_enclosing_block((820, 600), &filtered),
        Some(RectI32::new(260, 140, 880, 660))
    );

    // 5. Magnetic coordinate edge snapping & all 8 resize handles.
    let edges_x = [100, 260, 680, 900];
    let edges_y = [100, 180, 440, 700];
    assert_eq!(snap_coordinate_to_edges(266, &edges_x, 8), 260);
    assert_eq!(snap_coordinate_to_edges(272, &edges_x, 8), 272);

    let init = RectI32::new(300, 200, 600, 450);

    // TopLeft (with magnetic snap on x: 265 -> 260, y: 185 -> 180)
    assert_eq!(
        apply_eight_handle_resize(
            init,
            CropHandle::TopLeft,
            265,
            185,
            bounds,
            24,
            &edges_x,
            &edges_y,
            8
        ),
        RectI32::new(260, 180, 600, 450)
    );
    // Top
    assert_eq!(
        apply_eight_handle_resize(
            init,
            CropHandle::Top,
            999,
            150,
            bounds,
            24,
            &edges_x,
            &edges_y,
            8
        ),
        RectI32::new(300, 150, 600, 450)
    );
    // TopRight
    assert_eq!(
        apply_eight_handle_resize(
            init,
            CropHandle::TopRight,
            675,
            183,
            bounds,
            24,
            &edges_x,
            &edges_y,
            8
        ),
        RectI32::new(300, 180, 680, 450)
    );
    // Right
    assert_eq!(
        apply_eight_handle_resize(
            init,
            CropHandle::Right,
            560,
            999,
            bounds,
            24,
            &edges_x,
            &edges_y,
            8
        ),
        RectI32::new(300, 200, 560, 450)
    );
    // BottomRight
    assert_eq!(
        apply_eight_handle_resize(
            init,
            CropHandle::BottomRight,
            677,
            500,
            bounds,
            24,
            &edges_x,
            &edges_y,
            8
        ),
        RectI32::new(300, 200, 680, 500)
    );
    // Bottom
    assert_eq!(
        apply_eight_handle_resize(
            init,
            CropHandle::Bottom,
            120,
            435,
            bounds,
            24,
            &edges_x,
            &edges_y,
            8
        ),
        RectI32::new(300, 200, 600, 440)
    );
    // BottomLeft
    assert_eq!(
        apply_eight_handle_resize(
            init,
            CropHandle::BottomLeft,
            220,
            520,
            bounds,
            24,
            &edges_x,
            &edges_y,
            8
        ),
        RectI32::new(220, 200, 600, 520)
    );
    // Left (clamped to min_size_px = 24 when dragged past right edge!)
    assert_eq!(
        apply_eight_handle_resize(
            init,
            CropHandle::Left,
            850,
            250,
            bounds,
            24,
            &edges_x,
            &edges_y,
            8
        ),
        RectI32::new(576, 200, 600, 450)
    );
}

#[test]
fn child_hwnd_magnetic_block_discovery_hover_snap_eight_handle_finetune_and_confirm_into_live_pip()
{
    let _guard = CROP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let mut parent =
        TestCompositeWindow::create(RectI32::new(140, 120, 820, 620), "Crop Magnetic Host");
    let (cw, ch) = parent.client_size();

    // Add tiny noise child (12x12) and near-100% wrapper child to verify filtering on real HWNDs,
    // plus 2 distinct semantic visual panels: left sidebar (160x360) and main content panel (380x260).
    let _noise_child = parent.add_child_panel(RectI32::new(4, 4, 16, 16), "TinyNoise");
    let _wrapper_child = parent.add_child_panel(RectI32::new(0, 0, cw, ch), "FullClientWrapper");
    let sidebar_id = parent.add_child_panel(RectI32::new(16, 24, 176, 384), "LeftSidebar");
    let content_id = parent.add_child_panel(RectI32::new(196, 24, 576, 284), "VideoContent");

    let sidebar_screen = get_window_rect_raw(sidebar_id).expect("sidebar screen rect");
    let content_screen = get_window_rect_raw(content_id).expect("content screen rect");
    let visible_bounds = get_extended_frame_bounds(parent.id()).expect("parent visible bounds");
    let raw_parent_rect = get_window_rect_raw(parent.id()).expect("parent raw rect");

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let mut pip_mgr = PipManager::new();
    let mut crop_overlay = CropSelectorOverlay::new();
    let mut config = AppConfig::default();
    config.pip.hide_original_window = false;

    crop_overlay
        .start_for_window(&mut d2d, parent.id(), None, &mut registry)
        .expect("start_for_window");
    pump_messages();

    assert!(crop_overlay.is_active());
    assert_eq!(crop_overlay.active_target_hwnd(), Some(parent.id()));
    assert_eq!(crop_overlay.phase(), Some(CropInteractionPhase::HoverSnap));

    let overlay_id = crop_overlay.overlay_hwnd().expect("active overlay hwnd");
    let overlay_raw = hwnd_from_id(overlay_id);
    assert!(unsafe { IsWindow(overlay_raw).as_bool() });
    assert!(unsafe { IsWindowVisible(overlay_raw).as_bool() });
    assert_eq!(get_window_class_name(overlay_id), "LumaPane.CropSelector");

    // Non-activating interactive layered surface contract + WDA_EXCLUDEFROMCAPTURE.
    let ex_style = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(overlay_raw, GWL_EXSTYLE) } as u32);
    let required_ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
    assert_eq!(ex_style & required_ex, required_ex);
    assert_eq!(ex_style & WS_EX_TRANSPARENT, WINDOW_EX_STYLE(0));
    let ma = unsafe { SendMessageW(overlay_raw, WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0)) };
    assert_eq!(ma.0 as u32, MA_NOACTIVATE);
    let mut affinity: u32 = 0;
    unsafe {
        GetWindowDisplayAffinity(overlay_raw, &mut affinity).expect("GetWindowDisplayAffinity");
    }
    assert_eq!(affinity, WDA_NONE.0);

    crop_overlay.set_exclude_from_capture(true);
    unsafe {
        GetWindowDisplayAffinity(overlay_raw, &mut affinity)
            .expect("GetWindowDisplayAffinity after exclude");
    }
    assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE.0);

    crop_overlay.set_exclude_from_capture(false);
    unsafe {
        GetWindowDisplayAffinity(overlay_raw, &mut affinity)
            .expect("GetWindowDisplayAffinity after restore");
    }
    assert_eq!(affinity, WDA_NONE.0);

    // Candidate blocks must discover both semantic child panels and exclude tiny noise.
    let candidates = crop_overlay.candidate_blocks().to_vec();
    assert!(
        candidates
            .iter()
            .any(|r| rects_approx_eq(*r, sidebar_screen, 2)),
        "candidates {:?} must contain sidebar {:?}",
        candidates,
        sidebar_screen
    );
    assert!(
        candidates
            .iter()
            .any(|r| rects_approx_eq(*r, content_screen, 2)),
        "candidates {:?} must contain content panel {:?}",
        candidates,
        content_screen
    );
    assert!(candidates
        .iter()
        .all(|r| r.width() >= 24 && r.height() >= 24));

    // Move cursor inside the main content panel -> magnetically snaps to content_screen!
    let content_center = rect_center(content_screen);
    let outcome = crop_overlay
        .tick_with_cursor(
            &mut d2d,
            content_center,
            &config,
            &mut pip_mgr,
            &mut registry,
        )
        .expect("tick hover snap");
    assert_eq!(outcome, None);
    let snapped_rect = crop_overlay
        .current_selection_screen_rect()
        .expect("snapped selection");
    assert!(
        rects_approx_eq(snapped_rect, content_screen, 2),
        "expected magnetic snap {:?}, got {:?}",
        content_screen,
        snapped_rect
    );

    // Click (< 5dp movement) on snapped block -> locks into FineTune mode!
    let overlay_origin = (visible_bounds.left, visible_bounds.top);
    send_left_click_screen(overlay_raw, overlay_origin, content_center);
    let outcome = crop_overlay
        .tick_with_cursor(
            &mut d2d,
            content_center,
            &config,
            &mut pip_mgr,
            &mut registry,
        )
        .expect("tick click lock");
    assert_eq!(outcome, None);
    assert_eq!(crop_overlay.phase(), Some(CropInteractionPhase::FineTune));

    // Drag the Right resize handle by -40px.
    let locked_before_resize = crop_overlay
        .current_selection_screen_rect()
        .expect("locked selection");
    let right_handle_pt = crop_overlay
        .handle_screen_center(CropHandle::Right)
        .expect("Right handle center in FineTune");
    let resized_target_pt = (right_handle_pt.0 - 40, right_handle_pt.1);
    send_left_drag_screen(
        overlay_raw,
        overlay_origin,
        right_handle_pt,
        resized_target_pt,
    );
    let outcome = crop_overlay
        .tick_with_cursor(
            &mut d2d,
            resized_target_pt,
            &config,
            &mut pip_mgr,
            &mut registry,
        )
        .expect("tick after Right handle drag");
    assert_eq!(outcome, None);

    let resized_sel = crop_overlay
        .current_selection_screen_rect()
        .expect("resized selection");
    let expected_sel = RectI32::new(
        locked_before_resize.left,
        locked_before_resize.top,
        locked_before_resize.right - 40,
        locked_before_resize.bottom,
    );
    assert_eq!(resized_sel, expected_sel);

    // All 3 floating action buttons must be 100% inside visible_bounds.
    for btn in CropActionButton::ALL {
        let btn_rc = crop_overlay
            .action_button_screen_rect(btn)
            .expect("action button rect");
        assert_eq!(btn_rc.intersect(&visible_bounds), Some(btn_rc));
    }

    // Click CropActionButton::Confirm -> closes overlay, opens live cropped PiP session, emits Confirmed!
    let confirm_rect = crop_overlay
        .action_button_screen_rect(CropActionButton::Confirm)
        .expect("Confirm button rect");
    let confirm_center = rect_center(confirm_rect);
    send_left_click_screen(overlay_raw, overlay_origin, confirm_center);
    let outcome = crop_overlay
        .tick_with_cursor(
            &mut d2d,
            confirm_center,
            &config,
            &mut pip_mgr,
            &mut registry,
        )
        .expect("tick confirm");
    pump_messages();

    let expected_norm = screen_selection_to_normalized_crop(expected_sel, raw_parent_rect)
        .expect("expected normalized crop");
    match outcome {
        Some(CropOutcome::Confirmed { target_hwnd, crop }) => {
            assert_eq!(target_hwnd, parent.id());
            assert!((crop.x - expected_norm.x).abs() < 1e-4);
            assert!((crop.y - expected_norm.y).abs() < 1e-4);
            assert!((crop.width - expected_norm.width).abs() < 1e-4);
            assert!((crop.height - expected_norm.height).abs() < 1e-4);
        }
        other => panic!("expected CropOutcome::Confirmed, got {:?}", other),
    }

    assert!(!crop_overlay.is_active());
    assert_eq!(crop_overlay.overlay_hwnd(), None);
    assert!(pip_mgr.has_pip(parent.id()));

    let pip_snap = pip_mgr
        .pip_session_snapshot(parent.id())
        .expect("opened PiP session snapshot");
    let pip_crop = pip_snap
        .crop_rect
        .expect("PiP session must carry confirmed crop");
    assert!((pip_crop.x - expected_norm.x).abs() < 1e-4);
    assert!((pip_crop.y - expected_norm.y).abs() < 1e-4);
    assert!((pip_crop.width - expected_norm.width).abs() < 1e-4);
    assert!((pip_crop.height - expected_norm.height).abs() < 1e-4);

    pip_mgr.shutdown_all(&mut registry);
}

#[test]
fn recrop_keepalive_hidden_pip_window_temporarily_reveals_and_right_click_cancel_rehides() {
    let _guard = CROP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let initial_rect = RectI32::new(150, 140, 790, 560);
    let target_a = TestCompositeWindow::create(initial_rect, "PiP Recrop KeepAlive Target");
    let raw_before_pip = get_window_rect_raw(target_a.id()).expect("raw rect before PiP");

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let mut pip_mgr = PipManager::new();
    let mut crop_overlay = CropSelectorOverlay::new();
    let mut config = AppConfig::default();
    config.pip.hide_original_window = true;

    let initial_crop = NormalizedCropRect {
        x: 0.20,
        y: 0.15,
        width: 0.55,
        height: 0.60,
    };

    // Enter PiP with hide_original_window = true -> moves target_a to keep-alive virtual screen corner.
    let entered = pip_mgr
        .toggle_pip(
            &mut d2d,
            target_a.id(),
            Some(initial_crop.clone()),
            &config,
            &mut registry,
        )
        .expect("enter PiP");
    assert!(entered);
    pump_messages();

    assert!(
        registry
            .entry(target_a.id())
            .is_some_and(|e| e.pip_hidden_active),
        "target_a must be keep-alive hidden before re-cropping"
    );
    let vscreen = get_virtual_screen_bounds();
    let hidden_rect = get_window_rect_raw(target_a.id()).expect("hidden rect");
    assert_eq!(hidden_rect.left, vscreen.right - 2);
    assert_eq!(hidden_rect.top, vscreen.bottom - 2);

    // Start re-cropping with existing PiP crop_rect -> temporarily restores target_a on-screen in FineTune!
    let existing_crop = pip_mgr
        .pip_session_snapshot(target_a.id())
        .and_then(|s| s.crop_rect);
    crop_overlay
        .start_for_window(
            &mut d2d,
            target_a.id(),
            existing_crop.clone(),
            &mut registry,
        )
        .expect("start_for_window re-crop");
    pump_messages();

    assert!(
        !registry
            .entry(target_a.id())
            .is_some_and(|e| e.pip_hidden_active),
        "target_a must be temporarily revealed on-screen while cropping"
    );
    let revealed_raw = get_window_rect_raw(target_a.id()).expect("revealed raw rect");
    assert_eq!(revealed_raw, raw_before_pip);
    assert_eq!(crop_overlay.phase(), Some(CropInteractionPhase::FineTune));

    let visible_bounds = get_extended_frame_bounds(target_a.id()).expect("revealed visible bounds");
    let expected_prepopulated =
        normalized_crop_to_screen_rect(initial_crop.clone(), revealed_raw, visible_bounds);
    let current_sel = crop_overlay
        .current_selection_screen_rect()
        .expect("pre-populated selection");
    assert!(rects_approx_eq(current_sel, expected_prepopulated, 1));

    // Pan interior slightly, then right-click anywhere on overlay to cancel!
    let overlay_id = crop_overlay.overlay_hwnd().expect("overlay hwnd");
    let overlay_raw = hwnd_from_id(overlay_id);
    let overlay_origin = (visible_bounds.left, visible_bounds.top);
    let sel_center = rect_center(current_sel);
    send_left_drag_screen(
        overlay_raw,
        overlay_origin,
        sel_center,
        (sel_center.0 + 25, sel_center.1 + 15),
    );
    let _ = crop_overlay
        .tick_with_cursor(
            &mut d2d,
            (sel_center.0 + 25, sel_center.1 + 15),
            &config,
            &mut pip_mgr,
            &mut registry,
        )
        .expect("tick interior pan");

    send_right_click_screen(
        overlay_raw,
        overlay_origin,
        (visible_bounds.left + 30, visible_bounds.top + 30),
    );
    let outcome = crop_overlay
        .tick_with_cursor(
            &mut d2d,
            (visible_bounds.left + 30, visible_bounds.top + 30),
            &config,
            &mut pip_mgr,
            &mut registry,
        )
        .expect("tick right-click cancel");
    pump_messages();

    assert_eq!(
        outcome,
        Some(CropOutcome::Cancelled {
            target_hwnd: target_a.id(),
        })
    );
    assert!(!crop_overlay.is_active());

    // Existing PiP crop must remain untouched AND target_a must be re-hidden back to the keep-alive corner!
    let snap_after = pip_mgr
        .pip_session_snapshot(target_a.id())
        .expect("PiP session still active");
    assert_eq!(snap_after.crop_rect, Some(initial_crop));
    assert!(
        registry
            .entry(target_a.id())
            .is_some_and(|e| e.pip_hidden_active),
        "target_a must be seamlessly re-hidden after right-click cancel"
    );
    let rehidden_rect = get_window_rect_raw(target_a.id()).expect("rehidden rect");
    assert_eq!(rehidden_rect.left, vscreen.right - 2);
    assert_eq!(rehidden_rect.top, vscreen.bottom - 2);

    pip_mgr.shutdown_all(&mut registry);
}

#[test]
fn freehand_drag_bottom_edge_action_bar_flip_and_reset_full_clears_active_pip_crop() {
    let _guard = CROP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestCompositeWindow::create(RectI32::new(160, 140, 760, 560), "Freehand & Reset");
    let visible_bounds = get_extended_frame_bounds(target.id()).expect("visible bounds");

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let mut pip_mgr = PipManager::new();
    let mut crop_overlay = CropSelectorOverlay::new();
    let mut config = AppConfig::default();
    config.pip.hide_original_window = true;

    // 1. Freehand drag near bottom-right edge -> action bar flips inside/above to remain 100% clickable,
    //    and ResetFull when not yet in PiP resets selection to full visible_bounds.
    crop_overlay
        .start_for_window(&mut d2d, target.id(), None, &mut registry)
        .expect("start_for_window");
    let overlay_raw = hwnd_from_id(crop_overlay.overlay_hwnd().expect("overlay hwnd"));
    let overlay_origin = (visible_bounds.left, visible_bounds.top);

    let drag_start = (visible_bounds.right - 240, visible_bounds.bottom - 140);
    let drag_end = (visible_bounds.right - 6, visible_bounds.bottom - 4);
    send_left_drag_screen(overlay_raw, overlay_origin, drag_start, drag_end);
    let _ = crop_overlay
        .tick_with_cursor(&mut d2d, drag_end, &config, &mut pip_mgr, &mut registry)
        .expect("tick freehand drag");

    assert_eq!(crop_overlay.phase(), Some(CropInteractionPhase::FineTune));
    let dragged_sel = crop_overlay
        .current_selection_screen_rect()
        .expect("freehand dragged selection");
    // Magnetic 8dp edge snap snaps right/bottom directly to visible_bounds.right / visible_bounds.bottom!
    assert_eq!(dragged_sel.right, visible_bounds.right);
    assert_eq!(dragged_sel.bottom, visible_bounds.bottom);

    for btn in CropActionButton::ALL {
        let btn_rc = crop_overlay
            .action_button_screen_rect(btn)
            .expect("flipped action button rect");
        assert_eq!(
            btn_rc.intersect(&visible_bounds),
            Some(btn_rc),
            "button {:?} rect {:?} must stay 100% inside visible_bounds {:?}",
            btn,
            btn_rc,
            visible_bounds
        );
    }

    // Click ResetFull when NOT in PiP -> resets selection to full visible_bounds.
    let reset_center = rect_center(
        crop_overlay
            .action_button_screen_rect(CropActionButton::ResetFull)
            .expect("ResetFull rect"),
    );
    send_left_click_screen(overlay_raw, overlay_origin, reset_center);
    let outcome = crop_overlay
        .tick_with_cursor(&mut d2d, reset_center, &config, &mut pip_mgr, &mut registry)
        .expect("tick ResetFull without PiP");
    assert_eq!(outcome, None);
    assert_eq!(
        crop_overlay.current_selection_screen_rect(),
        Some(visible_bounds)
    );

    // Confirm cropped PiP first, then re-open crop and click ResetFull on active PiP -> clears crop to None!
    let sub_crop = NormalizedCropRect {
        x: 0.25,
        y: 0.25,
        width: 0.45,
        height: 0.45,
    };
    let _ = crop_overlay
        .cancel_active(&mut registry)
        .expect("cancel before entering PiP");
    let _ = pip_mgr
        .toggle_pip(
            &mut d2d,
            target.id(),
            Some(sub_crop.clone()),
            &config,
            &mut registry,
        )
        .expect("enter cropped PiP");

    crop_overlay
        .start_for_window(&mut d2d, target.id(), Some(sub_crop), &mut registry)
        .expect("start_for_window on active PiP");
    let overlay_raw_2 = hwnd_from_id(crop_overlay.overlay_hwnd().expect("overlay hwnd 2"));
    let reset_center_2 = rect_center(
        crop_overlay
            .action_button_screen_rect(CropActionButton::ResetFull)
            .expect("ResetFull rect 2"),
    );
    send_left_click_screen(overlay_raw_2, overlay_origin, reset_center_2);
    let outcome_2 = crop_overlay
        .tick_with_cursor(
            &mut d2d,
            reset_center_2,
            &config,
            &mut pip_mgr,
            &mut registry,
        )
        .expect("tick ResetFull on active PiP");
    pump_messages();

    assert_eq!(
        outcome_2,
        Some(CropOutcome::ResetFull {
            target_hwnd: target.id(),
        })
    );
    assert!(!crop_overlay.is_active());
    assert_eq!(
        pip_mgr
            .pip_session_snapshot(target.id())
            .and_then(|s| s.crop_rect),
        None
    );
    assert!(
        registry
            .entry(target.id())
            .is_some_and(|e| e.pip_hidden_active),
        "target must be re-hidden after ResetFull on active keep-alive PiP"
    );

    pip_mgr.shutdown_all(&mut registry);
}

#[test]
fn recrop_confirm_updates_existing_pip_and_lifecycle_cleanup_on_destroy_or_shutdown() {
    let _guard = CROP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let mut target_a =
        TestCompositeWindow::create(RectI32::new(180, 160, 780, 560), "Recrop Confirm & Cleanup");
    let target_b = TestCompositeWindow::create(RectI32::new(220, 200, 700, 520), "Shutdown Target");

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let mut pip_mgr = PipManager::new();
    let mut crop_overlay = CropSelectorOverlay::new();
    let mut config = AppConfig::default();
    config.pip.hide_original_window = true;

    let first_crop = NormalizedCropRect {
        x: 0.10,
        y: 0.10,
        width: 0.80,
        height: 0.80,
    };
    let _ = pip_mgr
        .toggle_pip(
            &mut d2d,
            target_a.id(),
            Some(first_crop.clone()),
            &config,
            &mut registry,
        )
        .expect("enter PiP");
    let pip_hwnd_before = pip_mgr
        .pip_session_snapshot(target_a.id())
        .expect("snap before")
        .pip_hwnd;

    // Re-crop target_a, shrink BottomRight handle by (-80, -60), and confirm via confirm_active!
    crop_overlay
        .start_for_window(&mut d2d, target_a.id(), Some(first_crop), &mut registry)
        .expect("start re-crop");
    let visible_a = get_extended_frame_bounds(target_a.id()).expect("visible_a");
    let raw_a = get_window_rect_raw(target_a.id()).expect("raw_a");
    let overlay_raw = hwnd_from_id(crop_overlay.overlay_hwnd().expect("overlay hwnd"));
    let br_pt = crop_overlay
        .handle_screen_center(CropHandle::BottomRight)
        .expect("BottomRight handle");
    send_left_drag_screen(
        overlay_raw,
        (visible_a.left, visible_a.top),
        br_pt,
        (br_pt.0 - 80, br_pt.1 - 60),
    );
    let _ = crop_overlay
        .tick(&mut d2d, &config, &mut pip_mgr, &mut registry)
        .expect("live tick");
    let resized_sel = crop_overlay
        .current_selection_screen_rect()
        .expect("resized sel");
    let expected_updated_crop =
        screen_selection_to_normalized_crop(resized_sel, raw_a).expect("updated norm");

    let confirmed = crop_overlay
        .confirm_active(&mut d2d, &config, &mut pip_mgr, &mut registry)
        .expect("confirm_active");
    match confirmed {
        Some(CropOutcome::Confirmed { target_hwnd, crop }) => {
            assert_eq!(target_hwnd, target_a.id());
            assert!((crop.width - expected_updated_crop.width).abs() < 1e-4);
            assert!((crop.height - expected_updated_crop.height).abs() < 1e-4);
        }
        other => panic!("expected Confirmed, got {:?}", other),
    }

    // Existing PipHost HWND was updated in-place and target_a was seamlessly re-hidden!
    let snap_updated = pip_mgr
        .pip_session_snapshot(target_a.id())
        .expect("snap updated");
    assert_eq!(snap_updated.pip_hwnd, pip_hwnd_before);
    let live_crop = snap_updated.crop_rect.expect("live updated crop");
    assert!((live_crop.width - expected_updated_crop.width).abs() < 1e-4);
    assert!(registry
        .entry(target_a.id())
        .is_some_and(|e| e.pip_hidden_active));

    // shutdown_all while cropping target_a closes overlay and re-hides keep-alive source!
    crop_overlay
        .start_for_window(&mut d2d, target_a.id(), Some(live_crop), &mut registry)
        .expect("start before shutdown");
    assert!(!registry
        .entry(target_a.id())
        .is_some_and(|e| e.pip_hidden_active));
    crop_overlay.shutdown_all(&mut registry);
    assert!(!crop_overlay.is_active());
    assert!(registry
        .entry(target_a.id())
        .is_some_and(|e| e.pip_hidden_active));

    // Destroying target window while crop overlay is active tears down overlay HWND cleanly!
    crop_overlay
        .start_for_window(&mut d2d, target_b.id(), None, &mut registry)
        .expect("start target_b");
    let overlay_b_raw = hwnd_from_id(crop_overlay.overlay_hwnd().expect("overlay_b"));
    assert!(unsafe { IsWindow(overlay_b_raw).as_bool() });
    crop_overlay.on_target_destroyed(target_b.id());
    assert!(!crop_overlay.is_active());
    assert!(!unsafe { IsWindow(overlay_b_raw).as_bool() });

    target_a.destroy_now();
    pip_mgr.shutdown_all(&mut registry);
}

#[test]
fn crop_drag_releases_cleanly_on_capture_lost_outside_bounds() {
    let _guard = CROP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestCompositeWindow::create(
        RectI32::new(180, 140, 740, 520),
        "Crop Capture Target",
    );
    let mut d2d = D2dContext::new().expect("D2dContext");
    let config = AppConfig::default();
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let mut pip_mgr = PipManager::new();
    let mut crop = CropSelectorOverlay::new();

    crop.start_for_window(&mut d2d, target.id(), None, &mut registry)
        .expect("start crop");
    let overlay_hwnd = hwnd_from_id(crop.overlay_hwnd().expect("overlay hwnd"));
    let bounds = get_extended_frame_bounds(target.id()).expect("bounds");

    // Drag inside, then receive WM_CAPTURECHANGED (as if mouse-up happened outside window).
    unsafe {
        let _ = SendMessageW(
            overlay_hwnd,
            WM_LBUTTONDOWN,
            WPARAM(0),
            pack_signed_lparam_xy(60, 60),
        );
        let _ = SendMessageW(
            overlay_hwnd,
            WM_MOUSEMOVE,
            WPARAM(0),
            pack_signed_lparam_xy(220, 180),
        );
        let _ = SendMessageW(overlay_hwnd, WM_CAPTURECHANGED, WPARAM(0), LPARAM(0));
    }
    crop.tick_with_cursor(
        &mut d2d,
        (bounds.left + 220, bounds.top + 180),
        &config,
        &mut pip_mgr,
        &mut registry,
    )
    .expect("tick after capture lost");
    assert_eq!(crop.phase(), Some(CropInteractionPhase::FineTune));
    let sel_after_lost = crop
        .current_selection_screen_rect()
        .expect("selection locked");

    // Moving cursor afterwards must NOT keep resizing the selection!
    crop.tick_with_cursor(
        &mut d2d,
        (bounds.left + 400, bounds.top + 300),
        &config,
        &mut pip_mgr,
        &mut registry,
    )
    .expect("tick plain cursor move");
    assert_eq!(
        crop.current_selection_screen_rect(),
        Some(sel_after_lost),
        "crop selection must not stay glued to cursor after WM_CAPTURECHANGED"
    );

    crop.shutdown_all(&mut registry);
    pip_mgr.shutdown_all(&mut registry);
}

#[test]
fn crop_session_registers_and_cleans_up_enter_escape_hotkeys_on_confirm_and_cancel() {
    let _guard = CROP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let target = TestCompositeWindow::create(
        RectI32::new(180, 140, 740, 520),
        "Crop Scoped Hotkey Target",
    );
    let mut d2d = D2dContext::new().expect("D2dContext");
    let config = AppConfig::default();
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let mut pip_mgr = PipManager::new();
    let mut crop = CropSelectorOverlay::new();

    // 1. Start crop -> WM_HOTKEY(CANCEL) cancels cleanly and unregisters Enter/Escape.
    crop.start_for_window(&mut d2d, target.id(), None, &mut registry)
        .expect("start crop for cancel");
    let overlay_hwnd = hwnd_from_id(crop.overlay_hwnd().expect("overlay hwnd"));
    let bounds = get_extended_frame_bounds(target.id()).expect("bounds");

    unsafe {
        let _ = SendMessageW(
            overlay_hwnd,
            WM_HOTKEY,
            WPARAM(CROP_HOTKEY_ID_CANCEL as usize),
            LPARAM(0),
        );
    }
    let cancel_out = crop
        .tick_with_cursor(
            &mut d2d,
            (bounds.left + 100, bounds.top + 100),
            &config,
            &mut pip_mgr,
            &mut registry,
        )
        .expect("tick after cancel hotkey");
    assert_eq!(
        cancel_out,
        Some(CropOutcome::Cancelled {
            target_hwnd: target.id()
        })
    );
    assert!(!crop.is_active());

    // After cancel cleanup, another caller must be able to register VK_RETURN and VK_ESCAPE cleanly.
    let probe_ret = unsafe {
        RegisterHotKey(
            HWND::default(),
            0x7101,
            MOD_NOREPEAT,
            u32::from(VK_RETURN.0),
        )
    };
    let probe_esc = unsafe {
        RegisterHotKey(
            HWND::default(),
            0x7102,
            MOD_NOREPEAT,
            u32::from(VK_ESCAPE.0),
        )
    };
    assert!(probe_ret.is_ok(), "Enter hotkey must be unregistered after crop cancel");
    assert!(probe_esc.is_ok(), "Escape hotkey must be unregistered after crop cancel");
    unsafe {
        let _ = UnregisterHotKey(HWND::default(), 0x7101);
        let _ = UnregisterHotKey(HWND::default(), 0x7102);
    }

    // 2. Start crop with selection -> WM_HOTKEY(CONFIRM) confirms cleanly and cleans up hotkeys.
    crop.start_for_window(
        &mut d2d,
        target.id(),
        Some(NormalizedCropRect {
            x: 0.1,
            y: 0.1,
            width: 0.5,
            height: 0.5,
        }),
        &mut registry,
    )
    .expect("start crop for confirm");
    let overlay_hwnd_2 = hwnd_from_id(crop.overlay_hwnd().expect("overlay hwnd 2"));

    unsafe {
        let _ = SendMessageW(
            overlay_hwnd_2,
            WM_HOTKEY,
            WPARAM(CROP_HOTKEY_ID_CONFIRM as usize),
            LPARAM(0),
        );
    }
    let confirm_out = crop
        .tick_with_cursor(
            &mut d2d,
            (bounds.left + 100, bounds.top + 100),
            &config,
            &mut pip_mgr,
            &mut registry,
        )
        .expect("tick after confirm hotkey");
    assert!(matches!(confirm_out, Some(CropOutcome::Confirmed { .. })));
    assert!(!crop.is_active());

    let probe_ret_2 = unsafe {
        RegisterHotKey(
            HWND::default(),
            0x7103,
            MOD_NOREPEAT,
            u32::from(VK_RETURN.0),
        )
    };
    assert!(probe_ret_2.is_ok(), "Enter hotkey must be unregistered after crop confirm");
    unsafe {
        let _ = UnregisterHotKey(HWND::default(), 0x7103);
    }

    pip_mgr.shutdown_all(&mut registry);
}
