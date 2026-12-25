use std::ffi::c_void;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, Once};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lumapane_core::{AppConfig, HwndId, NormalizedCropRect, RectI32};
use lumapane_overlay::{
    classify_smart_drag_target, compute_crop_pixel_rect, compute_magnifier_screen_rect,
    inverse_map_pip_to_source, is_edit_like_class, is_ibeam_cursor_active_for_window,
    is_text_editable_or_selectable_class, pack_client_lparam, resolve_deepest_child_control,
    D2dContext, InverseMappedPoint, PipInteractController, PipManager, SmartDragClassification,
    MAGNIFIER_OVERLAY_CLASS_SUFFIX,
};
use lumapane_win32::{
    get_window_class_name, get_window_rect_raw, get_window_title, hwnd_from_id, id_from_hwnd,
    is_window_visible, WindowStateRegistry,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, HGDIOBJ, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowDisplayAffinity, GetWindowLongPtrW, IsWindow, LoadCursorW, PeekMessageW, PostMessageW,
    PostQuitMessage, RegisterClassW, SendMessageTimeoutW, SendMessageW, SetWindowLongPtrW,
    ShowWindow, TranslateMessage, UnregisterClassW, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, GWL_EXSTYLE, HMENU, IDC_ARROW, IDC_IBEAM, MA_NOACTIVATE, MSG, PM_REMOVE,
    SMTO_ABORTIFHUNG, SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_EX_STYLE,
    WINDOW_STYLE,
    WM_APP, WM_CHAR, WM_COMMAND, WM_DESTROY, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSW,
    WS_BORDER, WS_CHILD, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};

static DPI_INIT: Once = Once::new();
static TEST_CLASS_SEQ: AtomicU64 = AtomicU64::new(1);
static INTERACT_TEST_LOCK: Mutex<()> = Mutex::new(());

const CTRL_ID_BUTTON: usize = 1001;
const CTRL_ID_EDIT: usize = 1002;
const CTRL_ID_IBEAM_BOX: usize = 1003;

const BN_CLICKED_CODE: usize = 0;
const ES_AUTOHSCROLL_STYLE: u32 = 0x0080;
const EM_GETSEL_MSG: u32 = 0x00B0;

const WM_HARNESS_SHUTDOWN: u32 = WM_APP + 41;
const WM_HARNESS_FENCE: u32 = WM_APP + 42;

fn ensure_dpi_aware() {
    DPI_INIT.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

const fn unpack_signed_lparam_xy(lparam: LPARAM) -> (i32, i32) {
    let raw = lparam.0 as usize;
    let x = (raw & 0xFFFF) as u16 as i16 as i32;
    let y = ((raw >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

const fn pack_wheel_wparam(delta: i16, key_flags: u16) -> WPARAM {
    let lo = key_flags as usize;
    let hi = ((delta as u16) as usize) << 16;
    WPARAM(hi | lo)
}

fn pump_local_messages() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[derive(Default)]
struct SharedTargetCounters {
    button_clicks: AtomicU32,
    wheel_delta_sum: AtomicI32,
    wheel_event_count: AtomicU32,
    right_clicks: AtomicU32,
    ibeam_drag_moves: AtomicU32,
    fence_ack: AtomicU32,
}

unsafe extern "system" fn ibeam_child_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        if !cs.is_null() {
            let ptr = (*cs).lpCreateParams as isize;
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);
        }
    }

    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const SharedTargetCounters;
    if !state_ptr.is_null() {
        let counters = &*state_ptr;
        if msg == WM_MOUSEMOVE && (wparam.0 & 1) != 0 {
            counters.ibeam_drag_moves.fetch_add(1, Ordering::SeqCst);
            return LRESULT(0);
        }
        if msg == WM_RBUTTONUP {
            counters.right_clicks.fetch_add(1, Ordering::SeqCst);
            return LRESULT(0);
        }
    }

    if msg == WM_PAINT {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        if !hdc.is_invalid() && !hdc.0.is_null() {
            let brush = CreateSolidBrush(COLORREF(0x00F8_FAFC));
            if !brush.is_invalid() && !brush.0.is_null() {
                let rc = RECT {
                    left: 0,
                    top: 0,
                    right: 1024,
                    bottom: 1024,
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

unsafe extern "system" fn target_host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        if !cs.is_null() {
            let ptr = (*cs).lpCreateParams as isize;
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr);
        }
    }

    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const SharedTargetCounters;
    if !state_ptr.is_null() {
        let counters = &*state_ptr;
        match msg {
            WM_COMMAND => {
                let ctrl_id = wparam.0 & 0xFFFF;
                let code = (wparam.0 >> 16) & 0xFFFF;
                if ctrl_id == CTRL_ID_BUTTON && code == BN_CLICKED_CODE {
                    counters.button_clicks.fetch_add(1, Ordering::SeqCst);
                    return LRESULT(0);
                }
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                counters.wheel_delta_sum.fetch_add(delta, Ordering::SeqCst);
                counters.wheel_event_count.fetch_add(1, Ordering::SeqCst);
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                counters.right_clicks.fetch_add(1, Ordering::SeqCst);
                return LRESULT(0);
            }
            WM_HARNESS_FENCE => {
                counters.fence_ack.store(wparam.0 as u32, Ordering::SeqCst);
                return LRESULT(0);
            }
            WM_HARNESS_SHUTDOWN => {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            _ => {}
        }
    }

    if msg == WM_PAINT {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        if !hdc.is_invalid() && !hdc.0.is_null() {
            let brush = CreateSolidBrush(COLORREF(0x0034_2418));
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

    if msg == WM_DESTROY {
        PostQuitMessage(0);
        return LRESULT(0);
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

struct ThreadedTargetHarness {
    target_hwnd: HwndId,
    button_hwnd: HwndId,
    edit_hwnd: HwndId,
    ibeam_hwnd: HwndId,
    counters: Arc<SharedTargetCounters>,
    next_fence: u32,
    join_handle: Option<JoinHandle<()>>,
}

impl ThreadedTargetHarness {
    fn spawn(bounds: RectI32, initial_edit_text: &str) -> Self {
        ensure_dpi_aware();
        let counters = Arc::new(SharedTargetCounters::default());
        let counters_thread = Arc::clone(&counters);
        let edit_text_owned = initial_edit_text.to_string();
        let (tx, rx) = mpsc::channel::<(HwndId, HwndId, HwndId, HwndId)>();

        let join_handle = thread::spawn(move || unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let seq = TEST_CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
            let host_class = to_wide_null(&format!("TestInteractHost_{seq}"));
            let ibeam_class = to_wide_null(&format!("TestInteractIBeam_{seq}"));
            let title_wide = to_wide_null("LumaPane Interact Test Target");
            let btn_text = to_wide_null("Increment Action");
            let edit_text = to_wide_null(&edit_text_owned);

            let hmodule = GetModuleHandleW(None).expect("GetModuleHandleW");
            let hinstance = HINSTANCE(hmodule.0);

            let host_wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(target_host_wnd_proc),
                hInstance: hinstance,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(host_class.as_ptr()),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&host_wc), 0, "RegisterClassW host failed");

            let ibeam_wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(ibeam_child_wnd_proc),
                hInstance: hinstance,
                hCursor: LoadCursorW(None, IDC_IBEAM).expect("LoadCursorW IDC_IBEAM"),
                lpszClassName: PCWSTR(ibeam_class.as_ptr()),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&ibeam_wc), 0, "RegisterClassW ibeam failed");

            let counters_raw = Arc::as_ptr(&counters_thread).cast::<c_void>();

            // 800x600 WS_POPUP host window so raw_window_rect aligns 1:1 with client (0..800, 0..600).
            let host_hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(host_class.as_ptr()),
                PCWSTR(title_wide.as_ptr()),
                WS_POPUP,
                bounds.left,
                bounds.top,
                bounds.width(),
                bounds.height(),
                HWND::default(),
                HMENU::default(),
                hinstance,
                Some(counters_raw),
            )
            .expect("CreateWindowExW host");

            // Child controls positioned inside the cropped sub-region [120..680, 90..510]:
            // - BUTTON: (160, 120) size 180x48 -> [160..340, 120..168]
            // - EDIT:   (160, 200) size 360x40 -> [160..520, 200..240]
            // - IBEAM:  (160, 270) size 260x44 -> [160..420, 270..314]
            // - BLANK:  [160..640, 350..480] (unoccupied host background inside crop!)
            let button_hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("BUTTON"),
                PCWSTR(btn_text.as_ptr()),
                WS_CHILD | WS_VISIBLE,
                160,
                120,
                180,
                48,
                host_hwnd,
                HMENU(CTRL_ID_BUTTON as *mut c_void),
                hinstance,
                None,
            )
            .expect("CreateWindowExW BUTTON");

            let edit_hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                PCWSTR(edit_text.as_ptr()),
                WS_CHILD | WS_VISIBLE | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL_STYLE),
                160,
                200,
                360,
                40,
                host_hwnd,
                HMENU(CTRL_ID_EDIT as *mut c_void),
                hinstance,
                None,
            )
            .expect("CreateWindowExW EDIT");

            let ibeam_hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(ibeam_class.as_ptr()),
                w!("CustomIBeamSurface"),
                WS_CHILD | WS_VISIBLE | WS_BORDER,
                160,
                270,
                260,
                44,
                host_hwnd,
                HMENU(CTRL_ID_IBEAM_BOX as *mut c_void),
                hinstance,
                Some(counters_raw),
            )
            .expect("CreateWindowExW CustomIBeam");

            let _ = ShowWindow(host_hwnd, SW_SHOWNOACTIVATE);

            tx.send((
                id_from_hwnd(host_hwnd),
                id_from_hwnd(button_hwnd),
                id_from_hwnd(edit_hwnd),
                id_from_hwnd(ibeam_hwnd),
            ))
            .expect("send created child handles");

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let _ = UnregisterClassW(PCWSTR(ibeam_class.as_ptr()), hinstance);
            let _ = UnregisterClassW(PCWSTR(host_class.as_ptr()), hinstance);
        });

        let (target_hwnd, button_hwnd, edit_hwnd, ibeam_hwnd) = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("target GUI thread startup timeout");

        let mut harness = Self {
            target_hwnd,
            button_hwnd,
            edit_hwnd,
            ibeam_hwnd,
            counters,
            next_fence: 0,
            join_handle: Some(join_handle),
        };
        harness.flush_post_queue();
        harness
    }

    /// Posts two sequential FIFO barriers to the background target GUI thread so all previously
    /// posted mouse/keyboard/control messages and synchronous notifications have completed.
    fn flush_post_queue(&mut self) {
        let raw_target = hwnd_from_id(self.target_hwnd);
        for _ in 0..2 {
            self.next_fence = self.next_fence.wrapping_add(1).max(1);
            let expected = self.next_fence;
            unsafe {
                PostMessageW(
                    raw_target,
                    WM_HARNESS_FENCE,
                    WPARAM(expected as usize),
                    LPARAM(0),
                )
                .expect("PostMessageW WM_HARNESS_FENCE");
            }
            let deadline = Instant::now() + Duration::from_secs(2);
            while self.counters.fence_ack.load(Ordering::SeqCst) != expected {
                assert!(
                    Instant::now() < deadline,
                    "Timed out waiting for background GUI post-queue fence {expected}"
                );
                pump_local_messages();
                thread::sleep(Duration::from_millis(2));
            }
        }
    }

    fn edit_selection(&self) -> (u32, u32) {
        let mut sel_start: u32 = 0;
        let mut sel_end: u32 = 0;
        let mut result: usize = 0;
        unsafe {
            let _ = SendMessageTimeoutW(
                hwnd_from_id(self.edit_hwnd),
                EM_GETSEL_MSG,
                WPARAM((&raw mut sel_start) as usize),
                LPARAM((&raw mut sel_end) as isize),
                SMTO_ABORTIFHUNG,
                500,
                Some(&raw mut result),
            );
        }
        (sel_start, sel_end)
    }
}

impl Drop for ThreadedTargetHarness {
    fn drop(&mut self) {
        let raw = hwnd_from_id(self.target_hwnd);
        if unsafe { IsWindow(raw).as_bool() } {
            unsafe {
                let _ = PostMessageW(raw, WM_HARNESS_SHUTDOWN, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

/// Maps a raw offset `(raw_offset_x, raw_offset_y)` inside `crop_px` into PiP client coordinates.
fn map_source_offset_to_pip_client(
    raw_offset: (i32, i32),
    crop_px: RectI32,
    pip_displayed: RectI32,
) -> (i32, i32) {
    let fx = (raw_offset.0 - crop_px.left) as f64 / (crop_px.width().max(1) as f64);
    let fy = (raw_offset.1 - crop_px.top) as f64 / (crop_px.height().max(1) as f64);
    let cx = (fx * (pip_displayed.width().max(1) as f64)).round() as i32;
    let cy = (fy * (pip_displayed.height().max(1) as f64)).round() as i32;
    (cx, cy)
}

#[test]
fn inverse_coordinate_mapping_and_magnifier_edge_flip_geometry() {
    // 1. Full-window PiP (800x600 source -> 320x240 PiP) at normal screen placement.
    let full_crop = RectI32::new(0, 0, 800, 600);
    let normal_target = RectI32::new(100, 150, 900, 750);
    let mid_full = inverse_map_pip_to_source((160, 120), (320, 240), full_crop, normal_target);
    assert_eq!(
        mid_full,
        InverseMappedPoint {
            source_raw_offset_x: 400,
            source_raw_offset_y: 300,
            target_screen_x: 500,
            target_screen_y: 450,
        }
    );

    // 2. Cropped sub-region PiP (x=0.25, y=0.20, w=0.50, h=0.60 on 800x600 -> [200..600, 120..480])
    //    paired with negative virtual-desktop keep-alive source coordinates!
    let sub_crop = compute_crop_pixel_rect(
        800,
        600,
        Some(NormalizedCropRect {
            x: 0.25,
            y: 0.20,
            width: 0.50,
            height: 0.60,
        }),
    );
    assert_eq!(sub_crop, RectI32::new(200, 120, 600, 480));

    let keepalive_target = RectI32::new(-31_998, -1_078, -31_198, -478);
    let mapped_sub = inverse_map_pip_to_source((75, 90), (300, 180), sub_crop, keepalive_target);
    // 75/300 * 400 = 100 -> 200 + 100 = 300; 90/180 * 360 = 180 -> 120 + 180 = 300.
    assert_eq!(
        mapped_sub,
        InverseMappedPoint {
            source_raw_offset_x: 300,
            source_raw_offset_y: 300,
            target_screen_x: -31_698,
            target_screen_y: -778,
        }
    );

    // Boundary clamping: negative and past-right-bottom PiP client coordinates stay within [left..right-1, top..bottom-1].
    let clamped_lo = inverse_map_pip_to_source((-50, -30), (300, 180), sub_crop, keepalive_target);
    assert_eq!(
        (
            clamped_lo.source_raw_offset_x,
            clamped_lo.source_raw_offset_y
        ),
        (200, 120)
    );
    let clamped_hi = inverse_map_pip_to_source((300, 180), (300, 180), sub_crop, keepalive_target);
    assert_eq!(
        (
            clamped_hi.source_raw_offset_x,
            clamped_hi.source_raw_offset_y
        ),
        (599, 479)
    );

    // 3. Signed 16-bit LPARAM packing & edit/text class matching.
    assert_eq!(
        unpack_signed_lparam_xy(pack_client_lparam(-245, 318)),
        (-245, 318)
    );
    assert_eq!(
        unpack_signed_lparam_xy(pack_client_lparam(1420, -89)),
        (1420, -89)
    );
    assert!(is_edit_like_class("Edit"));
    assert!(is_edit_like_class("RICHEDIT50W"));
    assert!(is_edit_like_class("RichEditD2DPT"));
    assert!(!is_edit_like_class("Button"));
    assert!(is_text_editable_or_selectable_class("Scintilla"));
    assert!(!is_text_editable_or_selectable_class("Button"));

    // 4. Magnifier placement (+18dp, +18dp default, automatic edge flipping, zero cursor overlap).
    let work = RectI32::new(0, 0, 1920, 1040);

    // Interior cursor: +18px, +18px bottom-right at 96 DPI.
    let rc_interior = compute_magnifier_screen_rect((500, 400), 180, 96, work);
    assert_eq!(rc_interior, RectI32::new(518, 418, 698, 598));
    assert!(!rc_interior.contains_point(500, 400));

    // Near right edge: flips left (1850 - 180 - 18 = 1652).
    let rc_right = compute_magnifier_screen_rect((1850, 400), 180, 96, work);
    assert_eq!(rc_right, RectI32::new(1652, 418, 1832, 598));
    assert!(rc_right.right <= work.right);
    assert!(!rc_right.contains_point(1850, 400));

    // Near bottom-right corner: flips both left and above (1000 - 180 - 18 = 802).
    let rc_corner = compute_magnifier_screen_rect((1850, 1000), 180, 96, work);
    assert_eq!(rc_corner, RectI32::new(1652, 802, 1832, 982));
    assert!(rc_corner.left >= work.left && rc_corner.right <= work.right);
    assert!(rc_corner.top >= work.top && rc_corner.bottom <= work.bottom);
    assert!(!rc_corner.contains_point(1850, 1000));

    // Size clamping (80..=400) and 144 DPI offset scaling (18 * 1.5 = 27px).
    let rc_small_hi_dpi = compute_magnifier_screen_rect((300, 300), 20, 144, work);
    assert_eq!(rc_small_hi_dpi, RectI32::new(327, 327, 407, 407));
    let rc_large = compute_magnifier_screen_rect((300, 300), 999, 96, work);
    assert_eq!((rc_large.width(), rc_large.height()), (400, 400));

    // Sweep corners and edges to guarantee the lens never covers cursor_screen.
    for &(cx, cy) in &[
        (0, 0),
        (5, 5),
        (960, 520),
        (1919, 5),
        (5, 1039),
        (1919, 1039),
    ] {
        let lens = compute_magnifier_screen_rect((cx, cy), 180, 96, work);
        assert!(
            !lens.contains_point(cx, cy),
            "Magnifier {lens:?} overlapped cursor ({cx}, {cy})"
        );
        assert!(lens.left >= work.left && lens.right <= work.right);
        assert!(lens.top >= work.top && lens.bottom <= work.bottom);
    }
}

#[test]
fn cropped_keepalive_interact_pip_forwards_button_click_edit_typing_and_wheel() {
    let _guard = INTERACT_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let initial_bounds = RectI32::new(120, 120, 920, 720); // 800x600
    let mut harness = ThreadedTargetHarness::spawn(initial_bounds, "Hello LumaPane World");

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let mut pip_mgr = PipManager::new();
    let mut interact = PipInteractController::new();

    let mut config = AppConfig::default();
    config.pip.hide_original_window = true;
    config.pip.smart_drag_enabled = true;
    config.pip.magnifier_enabled = false;

    let crop = NormalizedCropRect {
        x: 0.15,
        y: 0.15,
        width: 0.70,
        height: 0.70,
    };

    assert!(pip_mgr
        .toggle_pip(
            &mut d2d,
            harness.target_hwnd,
            Some(crop),
            &config,
            &mut registry
        )
        .expect("enter cropped keep-alive PiP"));
    assert!(pip_mgr
        .set_interact(harness.target_hwnd, true)
        .expect("enable interact mode"));
    pump_local_messages();

    let snap = pip_mgr
        .pip_session_snapshot(harness.target_hwnd)
        .expect("active cropped PiP snapshot");
    assert!(snap.hide_original_active);
    assert!(snap.interact_enabled);
    // Keep-alive hidden target window remains WS_VISIBLE (never SW_HIDE) at virtual-desktop corner!
    assert!(is_window_visible(harness.target_hwnd));
    let hidden_target_raw = get_window_rect_raw(harness.target_hwnd).expect("hidden target raw");
    assert_ne!(hidden_target_raw, initial_bounds);

    // Verify resolve_deepest_child_control resolves the keep-alive hidden BUTTON and EDIT directly.
    let btn_raw = get_window_rect_raw(harness.button_hwnd).expect("button raw rect");
    let btn_center_screen = (
        btn_raw.left + btn_raw.width() / 2,
        btn_raw.top + btn_raw.height() / 2,
    );
    let resolved_btn = resolve_deepest_child_control(harness.target_hwnd, btn_center_screen)
        .expect("resolve button child");
    assert_eq!(resolved_btn.leaf_hwnd, harness.button_hwnd);

    // 1. Click the mapped BUTTON center inside pip_hwnd -> BUTTON counter increments by exactly +1!
    let btn_offset = (
        btn_center_screen.0 - hidden_target_raw.left,
        btn_center_screen.1 - hidden_target_raw.top,
    );
    let (btn_pip_x, btn_pip_y) =
        map_source_offset_to_pip_client(btn_offset, snap.crop_pixel_rect, snap.displayed_rect);
    let pip_raw = hwnd_from_id(snap.pip_hwnd);

    unsafe {
        let lp = pack_client_lparam(btn_pip_x, btn_pip_y);
        SendMessageW(pip_raw, WM_LBUTTONDOWN, WPARAM(1), lp);
        SendMessageW(pip_raw, WM_LBUTTONUP, WPARAM(0), lp);
    }
    let btn_pip_screen = (
        snap.displayed_rect.left + btn_pip_x,
        snap.displayed_rect.top + btn_pip_y,
    );
    let _ = pip_mgr
        .tick_with_cursor(&mut d2d, 100, btn_pip_screen, &config, &mut registry)
        .expect("pip tick button click");
    interact
        .tick_with_cursor(&mut d2d, 100, btn_pip_screen, &config, &mut pip_mgr)
        .expect("interact tick button click");
    harness.flush_post_queue();

    assert_eq!(
        harness.counters.button_clicks.load(Ordering::SeqCst),
        1,
        "Background keep-alive BUTTON must fire BN_CLICKED exactly once (+1, not 0, not 2)"
    );
    assert_eq!(
        interact.focused_leaf_hwnd(harness.target_hwnd),
        Some(harness.button_hwnd)
    );

    // 2. Click near the right end of the mapped EDIT control, then send WM_CHAR('!') + WM_MOUSEWHEEL(+120)!
    let edit_raw = get_window_rect_raw(harness.edit_hwnd).expect("edit raw rect");
    let edit_right_offset = (
        (edit_raw.right - 10) - hidden_target_raw.left,
        (edit_raw.top + edit_raw.height() / 2) - hidden_target_raw.top,
    );
    let (edit_pip_x, edit_pip_y) = map_source_offset_to_pip_client(
        edit_right_offset,
        snap.crop_pixel_rect,
        snap.displayed_rect,
    );
    let edit_pip_screen = (
        snap.displayed_rect.left + edit_pip_x,
        snap.displayed_rect.top + edit_pip_y,
    );

    unsafe {
        let lp_client = pack_client_lparam(edit_pip_x, edit_pip_y);
        SendMessageW(pip_raw, WM_LBUTTONDOWN, WPARAM(1), lp_client);
        SendMessageW(pip_raw, WM_LBUTTONUP, WPARAM(0), lp_client);
        SendMessageW(pip_raw, WM_CHAR, WPARAM('!' as usize), LPARAM(1));

        let lp_wheel_screen = pack_client_lparam(edit_pip_screen.0, edit_pip_screen.1);
        SendMessageW(
            pip_raw,
            WM_MOUSEWHEEL,
            pack_wheel_wparam(120, 0),
            lp_wheel_screen,
        );
    }

    let _ = pip_mgr
        .tick_with_cursor(&mut d2d, 150, edit_pip_screen, &config, &mut registry)
        .expect("pip tick edit & wheel");
    interact
        .tick_with_cursor(&mut d2d, 150, edit_pip_screen, &config, &mut pip_mgr)
        .expect("interact tick edit & wheel");
    harness.flush_post_queue();

    assert_eq!(
        interact.focused_leaf_hwnd(harness.target_hwnd),
        Some(harness.edit_hwnd)
    );
    assert_eq!(
        get_window_title(harness.edit_hwnd),
        "Hello LumaPane World!",
        "Background EDIT control must receive mapped click caret placement and WM_CHAR('!')"
    );
    assert_eq!(harness.counters.wheel_delta_sum.load(Ordering::SeqCst), 120);
    assert_eq!(harness.counters.wheel_event_count.load(Ordering::SeqCst), 1);

    // 3. Also verify direct text forwarding helper and right-click forwarding.
    let forwarded_units = interact
        .forward_text_to_pip(harness.target_hwnd, "?")
        .expect("forward_text_to_pip");
    assert_eq!(forwarded_units, 1);

    let ibeam_raw = get_window_rect_raw(harness.ibeam_hwnd).expect("ibeam raw rect");
    let ibeam_offset = (
        (ibeam_raw.left + ibeam_raw.width() / 2) - hidden_target_raw.left,
        (ibeam_raw.top + ibeam_raw.height() / 2) - hidden_target_raw.top,
    );
    let (ibeam_pip_x, ibeam_pip_y) =
        map_source_offset_to_pip_client(ibeam_offset, snap.crop_pixel_rect, snap.displayed_rect);
    unsafe {
        let lp = pack_client_lparam(ibeam_pip_x, ibeam_pip_y);
        SendMessageW(pip_raw, WM_RBUTTONDOWN, WPARAM(2), lp);
        SendMessageW(pip_raw, WM_RBUTTONUP, WPARAM(0), lp);
    }
    let _ = pip_mgr
        .tick_with_cursor(&mut d2d, 190, edit_pip_screen, &config, &mut registry)
        .expect("pip tick right click");
    interact
        .tick_with_cursor(&mut d2d, 190, edit_pip_screen, &config, &mut pip_mgr)
        .expect("interact tick right click");
    harness.flush_post_queue();

    assert_eq!(
        get_window_title(harness.edit_hwnd),
        "Hello LumaPane World!?"
    );
    assert_eq!(harness.counters.right_clicks.load(Ordering::SeqCst), 1);

    interact.shutdown_all();
    pip_mgr.shutdown_all(&mut registry);
    assert!(registry.is_empty());
}

#[test]
fn smart_drag_distinguishes_text_selection_from_pip_window_move_with_magnifier_lifecycle() {
    let _guard = INTERACT_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_dpi_aware();

    let initial_bounds = RectI32::new(140, 130, 940, 730); // 800x600
    let mut harness = ThreadedTargetHarness::spawn(initial_bounds, "Hello LumaPane World");

    let mut d2d = D2dContext::new().expect("D2dContext::new");
    let mut registry = WindowStateRegistry::with_in_memory_ledger();
    let mut pip_mgr = PipManager::new();
    let mut interact = PipInteractController::new();

    let mut config = AppConfig::default();
    config.pip.hide_original_window = true;
    config.pip.smart_drag_enabled = true;
    config.pip.magnifier_enabled = true;
    config.pip.magnifier_size_px = 180;
    config.pip.magnifier_zoom = 2.5;

    let crop = NormalizedCropRect {
        x: 0.15,
        y: 0.15,
        width: 0.70,
        height: 0.70,
    };

    assert!(pip_mgr
        .toggle_pip(
            &mut d2d,
            harness.target_hwnd,
            Some(crop),
            &config,
            &mut registry
        )
        .expect("enter cropped PiP"));
    assert!(pip_mgr
        .set_interact(harness.target_hwnd, true)
        .expect("enable interact"));
    pip_mgr
        .set_pip_window_position(harness.target_hwnd, 320, 240)
        .expect("place PiP at deterministic origin");
    pump_local_messages();

    let snap = pip_mgr
        .pip_session_snapshot(harness.target_hwnd)
        .expect("PiP snapshot");
    let hidden_target_raw = get_window_rect_raw(harness.target_hwnd).expect("hidden target raw");

    // 1. Verify SmartDrag classifier across Edit, custom IDC_IBEAM class, Button, and blank background.
    let edit_raw = get_window_rect_raw(harness.edit_hwnd).expect("edit raw");
    let ibeam_raw = get_window_rect_raw(harness.ibeam_hwnd).expect("ibeam raw");
    let btn_raw = get_window_rect_raw(harness.button_hwnd).expect("btn raw");

    let ibeam_pt = (ibeam_raw.left + 30, ibeam_raw.top + 20);
    assert!(
        is_ibeam_cursor_active_for_window(harness.ibeam_hwnd, ibeam_pt),
        "Custom Win32 control registered with IDC_IBEAM must report I-beam active without focus"
    );
    assert_eq!(
        classify_smart_drag_target(
            harness.target_hwnd,
            harness.edit_hwnd,
            (edit_raw.left + 20, edit_raw.top + 20)
        ),
        SmartDragClassification::TextSelection
    );
    assert_eq!(
        classify_smart_drag_target(harness.target_hwnd, harness.ibeam_hwnd, ibeam_pt),
        SmartDragClassification::TextSelection
    );
    assert_eq!(
        classify_smart_drag_target(
            harness.target_hwnd,
            harness.button_hwnd,
            (btn_raw.left + 20, btn_raw.top + 20)
        ),
        SmartDragClassification::WindowMoveOrClick
    );
    assert_eq!(
        classify_smart_drag_target(
            harness.target_hwnd,
            harness.target_hwnd,
            (hidden_target_raw.left + 380, hidden_target_raw.top + 410)
        ),
        SmartDragClassification::WindowMoveOrClick
    );

    // 2. Move cursor inside interactive PiP -> MagnifierOverlay spawns, excludes from capture, and never covers cursor!
    let cursor_inside = (
        snap.displayed_rect.left + snap.displayed_rect.width() / 2,
        snap.displayed_rect.top + snap.displayed_rect.height() / 2,
    );
    let _ = pip_mgr
        .tick_with_cursor(&mut d2d, 200, cursor_inside, &config, &mut registry)
        .expect("pip tick hover inside");
    interact
        .tick_with_cursor(&mut d2d, 200, cursor_inside, &config, &mut pip_mgr)
        .expect("interact tick hover inside");
    pump_local_messages();

    assert!(interact.is_magnifier_visible());
    let mag_hwnd = interact
        .magnifier_hwnd()
        .expect("MagnifierOverlay HWND allocated");
    assert!(is_window_visible(mag_hwnd));
    assert_eq!(
        get_window_class_name(mag_hwnd),
        format!("LumaPane.{MAGNIFIER_OVERLAY_CLASS_SUFFIX}")
    );

    let mag_raw = hwnd_from_id(mag_hwnd);
    let ex_style = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(mag_raw, GWL_EXSTYLE) } as u32);
    let required_ex =
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
    assert_eq!(ex_style & required_ex, required_ex);

    let mut affinity: u32 = 0;
    unsafe { GetWindowDisplayAffinity(mag_raw, &mut affinity) }
        .expect("GetWindowDisplayAffinity on PipMagnifier");
    assert_eq!(affinity, WDA_NONE.0);

    interact.set_exclude_from_capture(true);
    unsafe { GetWindowDisplayAffinity(mag_raw, &mut affinity) }
        .expect("GetWindowDisplayAffinity on PipMagnifier after exclude");
    assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE.0);

    interact.set_exclude_from_capture(false);
    unsafe { GetWindowDisplayAffinity(mag_raw, &mut affinity) }
        .expect("GetWindowDisplayAffinity on PipMagnifier after restore");
    assert_eq!(affinity, WDA_NONE.0);

    let ma = unsafe { SendMessageW(mag_raw, WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0)) };
    assert_eq!(ma.0, MA_NOACTIVATE as isize);

    let mag_rect = interact
        .magnifier_screen_rect()
        .expect("MagnifierOverlay screen rect");
    assert_eq!((mag_rect.width(), mag_rect.height()), (180, 180));
    assert!(
        !mag_rect.contains_point(cursor_inside.0, cursor_inside.1),
        "MagnifierOverlay {mag_rect:?} must never overlap cursor {cursor_inside:?}"
    );

    // 3. Drag across the mapped EDIT control inside pip_hwnd -> PiP window stays put, while EM_GETSEL selects text!
    let pip_raw = hwnd_from_id(snap.pip_hwnd);
    let rect_before_text_drag = snap.displayed_rect;

    let edit_start_offset = (
        (edit_raw.left + 8) - hidden_target_raw.left,
        (edit_raw.top + edit_raw.height() / 2) - hidden_target_raw.top,
    );
    let edit_end_offset = (
        (edit_raw.right - 8) - hidden_target_raw.left,
        (edit_raw.top + edit_raw.height() / 2) - hidden_target_raw.top,
    );
    let (edit_x0, edit_y0) = map_source_offset_to_pip_client(
        edit_start_offset,
        snap.crop_pixel_rect,
        snap.displayed_rect,
    );
    let (edit_x1, edit_y1) =
        map_source_offset_to_pip_client(edit_end_offset, snap.crop_pixel_rect, snap.displayed_rect);
    let edit_mid_x = (edit_x0 + edit_x1) / 2;

    unsafe {
        SendMessageW(
            pip_raw,
            WM_LBUTTONDOWN,
            WPARAM(1),
            pack_client_lparam(edit_x0, edit_y0),
        );
        SendMessageW(
            pip_raw,
            WM_MOUSEMOVE,
            WPARAM(1),
            pack_client_lparam(edit_mid_x, edit_y0),
        );
        SendMessageW(
            pip_raw,
            WM_MOUSEMOVE,
            WPARAM(1),
            pack_client_lparam(edit_x1, edit_y1),
        );
        SendMessageW(
            pip_raw,
            WM_LBUTTONUP,
            WPARAM(0),
            pack_client_lparam(edit_x1, edit_y1),
        );
    }

    let cursor_after_edit_drag = (
        rect_before_text_drag.left + edit_x1,
        rect_before_text_drag.top + edit_y1,
    );
    let _ = pip_mgr
        .tick_with_cursor(
            &mut d2d,
            240,
            cursor_after_edit_drag,
            &config,
            &mut registry,
        )
        .expect("pip tick edit drag");
    interact
        .tick_with_cursor(&mut d2d, 240, cursor_after_edit_drag, &config, &mut pip_mgr)
        .expect("interact tick edit drag");
    harness.flush_post_queue();

    let rect_after_edit_drag = pip_mgr
        .pip_session_snapshot(harness.target_hwnd)
        .expect("snapshot after edit drag")
        .displayed_rect;
    assert_eq!(
        rect_after_edit_drag, rect_before_text_drag,
        "Dragging inside an Edit text region must NOT move the PiP window"
    );

    let (sel_start, sel_end) = harness.edit_selection();
    assert!(
        sel_end > sel_start,
        "Expected non-empty EM_GETSEL span after SmartDrag text selection, got ({sel_start}, {sel_end})"
    );

    // 4. Drag across the custom IDC_IBEAM child surface -> also stays put and forwards drag moves!
    let ibeam_start_offset = (
        (ibeam_raw.left + 12) - hidden_target_raw.left,
        (ibeam_raw.top + ibeam_raw.height() / 2) - hidden_target_raw.top,
    );
    let ibeam_end_offset = (
        (ibeam_raw.right - 12) - hidden_target_raw.left,
        (ibeam_raw.top + ibeam_raw.height() / 2) - hidden_target_raw.top,
    );
    let (ib_x0, ib_y0) = map_source_offset_to_pip_client(
        ibeam_start_offset,
        snap.crop_pixel_rect,
        snap.displayed_rect,
    );
    let (ib_x1, ib_y1) = map_source_offset_to_pip_client(
        ibeam_end_offset,
        snap.crop_pixel_rect,
        snap.displayed_rect,
    );
    unsafe {
        SendMessageW(
            pip_raw,
            WM_LBUTTONDOWN,
            WPARAM(1),
            pack_client_lparam(ib_x0, ib_y0),
        );
        SendMessageW(
            pip_raw,
            WM_MOUSEMOVE,
            WPARAM(1),
            pack_client_lparam(ib_x1, ib_y1),
        );
        SendMessageW(
            pip_raw,
            WM_LBUTTONUP,
            WPARAM(0),
            pack_client_lparam(ib_x1, ib_y1),
        );
    }
    let _ = pip_mgr
        .tick_with_cursor(&mut d2d, 280, cursor_inside, &config, &mut registry)
        .expect("pip tick ibeam drag");
    interact
        .tick_with_cursor(&mut d2d, 280, cursor_inside, &config, &mut pip_mgr)
        .expect("interact tick ibeam drag");
    harness.flush_post_queue();

    assert_eq!(
        pip_mgr
            .pip_session_snapshot(harness.target_hwnd)
            .expect("snapshot after ibeam drag")
            .displayed_rect,
        rect_before_text_drag,
        "Dragging inside a custom IDC_IBEAM control must NOT move the PiP window"
    );
    assert!(
        harness.counters.ibeam_drag_moves.load(Ordering::SeqCst) >= 1,
        "Custom IDC_IBEAM control must receive forwarded drag WM_MOUSEMOVE(MK_LBUTTON)"
    );

    // 5. Drag across blank background area of pip_hwnd (>= 40px: +56px, +44px) -> SmartDrag moves PiP window!
    let blank_offset = (380, 410); // Inside crop [120..680, 90..510], below all child controls!
    let (bg_x0, bg_y0) =
        map_source_offset_to_pip_client(blank_offset, snap.crop_pixel_rect, snap.displayed_rect);
    let drag_dx = 56;
    let drag_dy = 44;
    let bg_x1 = bg_x0 + drag_dx;
    let bg_y1 = bg_y0 + drag_dy;

    unsafe {
        SendMessageW(
            pip_raw,
            WM_LBUTTONDOWN,
            WPARAM(1),
            pack_client_lparam(bg_x0, bg_y0),
        );
        SendMessageW(
            pip_raw,
            WM_MOUSEMOVE,
            WPARAM(1),
            pack_client_lparam(bg_x1, bg_y1),
        );
        SendMessageW(
            pip_raw,
            WM_LBUTTONUP,
            WPARAM(0),
            pack_client_lparam(bg_x1, bg_y1),
        );
    }

    let cursor_after_bg_drag = (
        rect_before_text_drag.left + bg_x1,
        rect_before_text_drag.top + bg_y1,
    );
    let _ = pip_mgr
        .tick_with_cursor(&mut d2d, 330, cursor_after_bg_drag, &config, &mut registry)
        .expect("pip tick blank drag");
    interact
        .tick_with_cursor(&mut d2d, 330, cursor_after_bg_drag, &config, &mut pip_mgr)
        .expect("interact tick blank drag");
    pump_local_messages();

    let rect_after_bg_drag = pip_mgr
        .pip_session_snapshot(harness.target_hwnd)
        .expect("snapshot after blank background drag")
        .displayed_rect;
    assert_eq!(
        rect_after_bg_drag.left,
        rect_before_text_drag.left + drag_dx
    );
    assert_eq!(rect_after_bg_drag.top, rect_before_text_drag.top + drag_dy);

    // 6. Move cursor outside pip_hwnd -> MagnifierOverlay immediately hides!
    let cursor_outside = (rect_after_bg_drag.left - 80, rect_after_bg_drag.top - 80);
    let _ = pip_mgr
        .tick_with_cursor(&mut d2d, 380, cursor_outside, &config, &mut registry)
        .expect("pip tick cursor outside");
    interact
        .tick_with_cursor(&mut d2d, 380, cursor_outside, &config, &mut pip_mgr)
        .expect("interact tick cursor outside");
    pump_local_messages();

    assert!(!interact.is_magnifier_visible());
    assert!(interact.magnifier_screen_rect().is_none());
    assert!(!is_window_visible(mag_hwnd));

    // Re-enter to re-show magnifier, verify interact=false / magnifier_enabled=false / on_target_destroyed hide,
    // and verify shutdown_all destroys the magnifier HWND cleanly.
    let cursor_reenter = (
        rect_after_bg_drag.left + rect_after_bg_drag.width() / 2,
        rect_after_bg_drag.top + rect_after_bg_drag.height() / 2,
    );
    interact
        .tick_with_cursor(&mut d2d, 420, cursor_reenter, &config, &mut pip_mgr)
        .expect("interact tick re-enter");
    assert!(interact.is_magnifier_visible());

    // Disabling interact_enabled hides the magnifier immediately even while cursor stays inside PiP.
    pip_mgr
        .set_interact(harness.target_hwnd, false)
        .expect("disable interact temporarily");
    interact
        .tick_with_cursor(&mut d2d, 460, cursor_reenter, &config, &mut pip_mgr)
        .expect("interact tick while interact disabled");
    assert!(!interact.is_magnifier_visible());

    // Re-enabling interact shows magnifier again; disabling magnifier_enabled hides it immediately.
    pip_mgr
        .set_interact(harness.target_hwnd, true)
        .expect("re-enable interact");
    interact
        .tick_with_cursor(&mut d2d, 500, cursor_reenter, &config, &mut pip_mgr)
        .expect("interact tick re-enabled");
    assert!(interact.is_magnifier_visible());

    config.pip.magnifier_enabled = false;
    interact
        .tick_with_cursor(&mut d2d, 540, cursor_reenter, &config, &mut pip_mgr)
        .expect("interact tick magnifier disabled");
    assert!(!interact.is_magnifier_visible());

    config.pip.magnifier_enabled = true;
    interact
        .tick_with_cursor(&mut d2d, 580, cursor_reenter, &config, &mut pip_mgr)
        .expect("interact tick magnifier re-enabled");
    assert!(interact.is_magnifier_visible());

    interact.on_target_destroyed(harness.target_hwnd);
    assert!(!interact.is_magnifier_visible());
    assert!(interact.focused_leaf_hwnd(harness.target_hwnd).is_none());

    interact
        .tick_with_cursor(&mut d2d, 620, cursor_reenter, &config, &mut pip_mgr)
        .expect("interact tick before shutdown_all");
    assert!(interact.is_magnifier_visible());

    interact.shutdown_all();
    assert!(!interact.is_magnifier_visible());
    assert!(interact.magnifier_hwnd().is_none());
    assert!(!unsafe { IsWindow(mag_raw).as_bool() });

    pip_mgr.shutdown_all(&mut registry);
    assert!(registry.is_empty());
}
