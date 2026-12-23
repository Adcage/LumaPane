use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};
use std::thread;
use std::time::{Duration, Instant};

use lumapane_core::{HwndId, RectI32};
use lumapane_win32::automove::{
    compute_content_density, cubic_ease_out, generate_eight_candidate_rects,
    pick_best_whitespace_candidate, AutoMoveEngine, AutoMoveItemDescriptor, AutoMoveItemKey,
    DesktopDensitySampler, AUTO_MOVE_DENSITY_THRESHOLD, AUTO_MOVE_MIN_IMPROVEMENT,
    AUTO_MOVE_POLL_INTERVAL_MS, AUTO_MOVE_SAMPLE_SIZE, AUTO_MOVE_SLIDE_DURATION_MS,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect, UpdateWindow,
    HGDIOBJ, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, PeekMessageW,
    RegisterClassW, SetWindowDisplayAffinity, SetWindowPos, ShowWindow, TranslateMessage,
    UnregisterClassW, CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, MSG, PM_REMOVE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE,
    WINDOW_EX_STYLE, WM_ERASEBKGND, WM_PAINT, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

static DPI_INIT: Once = Once::new();
static CLASS_SEQ: AtomicU64 = AtomicU64::new(1);
static DESKTOP_TEST_LOCK: Mutex<()> = Mutex::new(());

fn ensure_dpi_aware() {
    DPI_INIT.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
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

fn make_solid_bgra(width: usize, height: usize, r: u8, g: u8, b: u8) -> Vec<u8> {
    let mut buf = Vec::with_capacity(width * height * 4);
    for _ in 0..(width * height) {
        buf.extend_from_slice(&[b, g, r, 255]);
    }
    buf
}

fn make_text_lines_bgra(width: usize, height: usize) -> Vec<u8> {
    let mut buf = make_solid_bgra(width, height, 248, 250, 252);
    for y in 4..(height - 4) {
        let in_text_row = (y % 5) < 2;
        if !in_text_row {
            continue;
        }
        for x in 4..(width - 4) {
            let in_glyph = (x % 6) < 4;
            if in_glyph {
                let idx = (y * width + x) * 4;
                buf[idx] = 24;
                buf[idx + 1] = 24;
                buf[idx + 2] = 27;
                buf[idx + 3] = 255;
            }
        }
    }
    buf
}

fn make_checkerboard_bgra(width: usize, height: usize) -> Vec<u8> {
    let mut buf = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let bright = ((x + y) % 2) == 0;
            let v = if bright { 255 } else { 0 };
            buf.extend_from_slice(&[v, v, v, 255]);
        }
    }
    buf
}

fn make_smooth_gradient_bgra(width: usize, height: usize) -> Vec<u8> {
    let mut buf = Vec::with_capacity(width * height * 4);
    let denom = width.saturating_sub(1).max(1) as f32;
    for _y in 0..height {
        for x in 0..width {
            let v = ((x as f32 / denom) * 255.0).round() as u8;
            buf.extend_from_slice(&[v, v, v, 255]);
        }
    }
    buf
}

unsafe extern "system" fn split_pattern_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_invalid() {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let mid_x = (rc.left + rc.right) / 2;

                // Right half: pure flat #F8FAFC whitespace (COLORREF = 0x00BBGGRR)
                let white_brush = CreateSolidBrush(COLORREF(0x00FC_FAF8));
                let right_rc = RECT {
                    left: mid_x,
                    top: rc.top,
                    right: rc.right,
                    bottom: rc.bottom,
                };
                let _ = FillRect(hdc, &right_rc, white_brush);

                // Left half: pure white base + dense high-contrast black text-like stripes
                let left_rc = RECT {
                    left: rc.left,
                    top: rc.top,
                    right: mid_x,
                    bottom: rc.bottom,
                };
                let _ = FillRect(hdc, &left_rc, white_brush);

                let black_brush = CreateSolidBrush(COLORREF(0x0000_0000));
                let stripe_h = 6;
                let mut y = rc.top;
                let mut row_idx = 0;
                while y < rc.bottom {
                    if row_idx % 2 == 0 {
                        let stripe_bottom = (y + stripe_h).min(rc.bottom);
                        let mut x = rc.left;
                        let mut col_idx = 0;
                        while x < mid_x {
                            let seg_w = 18;
                            if col_idx % 2 == 0 {
                                let seg_rc = RECT {
                                    left: x,
                                    top: y,
                                    right: (x + seg_w).min(mid_x),
                                    bottom: stripe_bottom,
                                };
                                let _ = FillRect(hdc, &seg_rc, black_brush);
                            }
                            x += seg_w;
                            col_idx += 1;
                        }
                    }
                    y += stripe_h;
                    row_idx += 1;
                }

                let _ = DeleteObject(HGDIOBJ(black_brush.0));
                let _ = DeleteObject(HGDIOBJ(white_brush.0));
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn solid_overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_invalid() {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                // Solid flat accent blue (#3B82F6 -> 0x00F6823B)
                let brush = CreateSolidBrush(COLORREF(0x00F6_823B));
                let _ = FillRect(hdc, &rc, brush);
                let _ = DeleteObject(HGDIOBJ(brush.0));
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

struct ScopedPaintWindow {
    hwnd: HWND,
    class_wide: Vec<u16>,
    hinstance: HINSTANCE,
}

impl ScopedPaintWindow {
    fn create(
        class_prefix: &str,
        wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
        bounds: RectI32,
        ex_style: WINDOW_EX_STYLE,
    ) -> Self {
        ensure_dpi_aware();
        let seq = CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let class_name = format!("{class_prefix}_{}_{}", std::process::id(), seq);
        let class_wide = to_wide_null(&class_name);
        let title_wide = to_wide_null("LumaPane AutoMove Test");

        let hinstance = unsafe {
            let module = GetModuleHandleW(PCWSTR::null()).expect("GetModuleHandleW");
            HINSTANCE(module.0)
        };

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_wide.as_ptr()),
            ..Default::default()
        };
        let atom = unsafe { RegisterClassW(&wc) };
        assert_ne!(atom, 0, "RegisterClassW failed for {class_name}");

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                PCWSTR(class_wide.as_ptr()),
                PCWSTR(title_wide.as_ptr()),
                WS_POPUP,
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
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(hwnd, None, true);
            let _ = UpdateWindow(hwnd);
        }
        pump_messages();

        Self {
            hwnd,
            class_wide,
            hinstance,
        }
    }

    fn raw(&self) -> HWND {
        self.hwnd
    }
}

impl Drop for ScopedPaintWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            pump_messages();
            let _ = UnregisterClassW(PCWSTR(self.class_wide.as_ptr()), self.hinstance);
        }
    }
}

#[test]
fn compute_content_density_distinguishes_solid_whitespace_from_dense_text_and_checkerboard() {
    assert_eq!(compute_content_density(&[], 0, 0), 0.0);
    assert_eq!(compute_content_density(&[0; 16], 1, 4), 0.0);
    assert_eq!(compute_content_density(&[0; 16], 4, 1), 0.0);
    assert_eq!(compute_content_density(&[0; 12], 2, 2), 0.0);

    let solid_white = make_solid_bgra(AUTO_MOVE_SAMPLE_SIZE, AUTO_MOVE_SAMPLE_SIZE, 255, 255, 255);
    let solid_dark = make_solid_bgra(AUTO_MOVE_SAMPLE_SIZE, AUTO_MOVE_SAMPLE_SIZE, 24, 24, 27);
    let smooth_grad = make_smooth_gradient_bgra(AUTO_MOVE_SAMPLE_SIZE, AUTO_MOVE_SAMPLE_SIZE);
    let text_lines = make_text_lines_bgra(AUTO_MOVE_SAMPLE_SIZE, AUTO_MOVE_SAMPLE_SIZE);
    let checkerboard = make_checkerboard_bgra(AUTO_MOVE_SAMPLE_SIZE, AUTO_MOVE_SAMPLE_SIZE);

    let white_score =
        compute_content_density(&solid_white, AUTO_MOVE_SAMPLE_SIZE, AUTO_MOVE_SAMPLE_SIZE);
    let dark_score =
        compute_content_density(&solid_dark, AUTO_MOVE_SAMPLE_SIZE, AUTO_MOVE_SAMPLE_SIZE);
    let grad_score =
        compute_content_density(&smooth_grad, AUTO_MOVE_SAMPLE_SIZE, AUTO_MOVE_SAMPLE_SIZE);
    let text_score =
        compute_content_density(&text_lines, AUTO_MOVE_SAMPLE_SIZE, AUTO_MOVE_SAMPLE_SIZE);
    let checker_score =
        compute_content_density(&checkerboard, AUTO_MOVE_SAMPLE_SIZE, AUTO_MOVE_SAMPLE_SIZE);

    assert!(
        white_score < 0.005,
        "solid white density must be < 0.005, got {white_score}"
    );
    assert!(
        dark_score < 0.005,
        "solid dark density must be < 0.005, got {dark_score}"
    );
    assert!(
        grad_score < AUTO_MOVE_DENSITY_THRESHOLD,
        "smooth gradient density must stay below threshold, got {grad_score}"
    );
    assert!(
        text_score > 0.20_f32.max(AUTO_MOVE_DENSITY_THRESHOLD),
        "dense text strokes must score > 0.20, got {text_score}"
    );
    assert!(
        checker_score > 0.50,
        "high-contrast checkerboard must score > 0.50, got {checker_score}"
    );
}

#[test]
fn generate_eight_candidate_rects_and_pick_best_whitespace_respect_obstacles_hysteresis_and_distance(
) {
    let work_rect = RectI32::new(0, 0, 1920, 1040);
    let margin_px = 20;
    let center_rect = RectI32::new(800, 400, 1120, 580); // 320x180

    let all_eight = generate_eight_candidate_rects(center_rect, work_rect, margin_px, &[]);
    assert_eq!(
        all_eight.len(),
        8,
        "expected 8 canonical perimeter candidates for centered overlay"
    );
    for rect in &all_eight {
        assert_eq!(rect.width(), 320);
        assert_eq!(rect.height(), 180);
        assert!(rect.left >= work_rect.left + margin_px);
        assert!(rect.top >= work_rect.top + margin_px);
        assert!(rect.right <= work_rect.right - margin_px);
        assert!(rect.bottom <= work_rect.bottom - margin_px);
    }

    // Current rect already at top-left -> current identical rect is filtered out (7 left).
    let top_left = RectI32::new(20, 20, 340, 200);
    let seven = generate_eight_candidate_rects(top_left, work_rect, margin_px, &[]);
    assert_eq!(seven.len(), 7);
    assert!(!seven.contains(&top_left));

    // Obstacle covering >= 25% of top-right excludes top-right, while minor (< 25%) corner graze keeps it.
    let top_right = RectI32::new(1920 - 20 - 320, 20, 1920 - 20, 200);
    let big_obstacle = RectI32::new(
        top_right.left,
        top_right.top,
        top_right.left + 160,
        top_right.bottom,
    );
    let filtered_big =
        generate_eight_candidate_rects(top_left, work_rect, margin_px, &[big_obstacle]);
    assert!(!filtered_big.contains(&top_right));
    assert_eq!(filtered_big.len(), 6);

    let tiny_obstacle = RectI32::new(
        top_right.left,
        top_right.top,
        top_right.left + 40,
        top_right.top + 40,
    );
    let filtered_tiny =
        generate_eight_candidate_rects(top_left, work_rect, margin_px, &[tiny_obstacle]);
    assert!(filtered_tiny.contains(&top_right));

    // Current density already below threshold -> stay put.
    let low_candidates: Vec<(RectI32, f32)> = seven.iter().map(|&r| (r, 0.0)).collect();
    assert_eq!(
        pick_best_whitespace_candidate(
            top_left,
            0.04,
            &low_candidates,
            AUTO_MOVE_DENSITY_THRESHOLD
        ),
        None
    );

    // Uniform busy wallpaper failing hysteresis -> stay put (no oscillation).
    let busy_candidates: Vec<(RectI32, f32)> = seven.iter().map(|&r| (r, 0.23)).collect();
    assert_eq!(
        pick_best_whitespace_candidate(
            top_left,
            0.25,
            &busy_candidates,
            AUTO_MOVE_DENSITY_THRESHOLD
        ),
        None
    );

    // Two genuine whitespace candidates (<= threshold): pick the nearest Euclidean distance.
    let mid_left = RectI32::new(20, 430, 340, 610);
    let bottom_right = RectI32::new(1580, 840, 1900, 1020);
    let mixed = vec![(bottom_right, 0.005), (mid_left, 0.030), (top_right, 0.250)];
    let picked =
        pick_best_whitespace_candidate(top_left, 0.28, &mixed, AUTO_MOVE_DENSITY_THRESHOLD);
    assert_eq!(
        picked,
        Some(mid_left),
        "must prefer nearest genuine whitespace candidate over farther slightly-cleaner candidate"
    );

    // All qualifying candidates slightly above threshold: pick minimum combined cost.
    let semi_busy = vec![(mid_left, 0.12), (bottom_right, 0.115)];
    let picked_fallback =
        pick_best_whitespace_candidate(top_left, 0.30, &semi_busy, AUTO_MOVE_DENSITY_THRESHOLD);
    assert_eq!(
        picked_fallback,
        Some(mid_left),
        "combined density + 0.15 * normalized_distance should pick nearby semi-clean slot"
    );
}

#[test]
fn auto_move_engine_hover_freeze_and_cubic_ease_out_slide_progression() {
    assert!((cubic_ease_out(0.0) - 0.0).abs() < 1e-6);
    assert!((cubic_ease_out(0.5) - 0.875).abs() < 1e-6);
    assert!((cubic_ease_out(1.0) - 1.0).abs() < 1e-6);

    let key = AutoMoveItemKey::Pip(HwndId::from_raw(0x4242));
    let work_rect = RectI32::new(0, 0, 1600, 900);
    let current_rect = RectI32::new(20, 20, 320, 200);
    let preferred_target = RectI32::new(1280, 20, 1580, 200); // top-right (margin 20)

    let descriptor = AutoMoveItemDescriptor {
        key,
        current_rect,
        work_rect,
        margin_px: 20,
    };

    let sampler = |rect: RectI32| -> f32 {
        if rect == preferred_target {
            0.002
        } else {
            0.35
        }
    };

    let mut engine = AutoMoveEngine::new();
    assert!(!engine.has_active_slides());

    // 1. Cursor inside 20px hover guard zone (15px outside top-left edge) must suppress movement!
    let guarded_cursor = (current_rect.left - 15, current_rect.top - 15);
    let suppressed =
        engine.evaluate_and_step_with_sampler(1_000, guarded_cursor, &[descriptor], sampler);
    assert!(suppressed.is_empty());
    assert!(
        !engine.has_active_slides(),
        "cursor within 20px guard zone must freeze auto-move"
    );

    // 2. Move cursor far away and advance past poll interval -> initiates 180ms slide to top-right.
    let far_cursor = (800, 800);
    let poll_time = 1_000 + AUTO_MOVE_POLL_INTERVAL_MS;
    let init_moves =
        engine.evaluate_and_step_with_sampler(poll_time, far_cursor, &[descriptor], sampler);
    assert!(init_moves.is_empty());
    assert!(
        engine.has_active_slides(),
        "poll over dense content must start slide toward whitespace candidate"
    );

    // 3. Step monotonically across 180ms cubic ease-out trajectory to exact target.
    let mut prev_x = current_rect.left;
    for dt in [45_u64, 90, 135] {
        let moves = engine.evaluate_and_step_with_sampler(
            poll_time + dt,
            far_cursor,
            &[descriptor],
            sampler,
        );
        assert_eq!(moves.len(), 1);
        let (moved_key, x, y) = moves[0];
        assert_eq!(moved_key, key);
        assert_eq!(y, preferred_target.top);
        assert!(
            x > prev_x && x < preferred_target.left,
            "expected monotonic progression at dt={dt}ms: prev={prev_x}, cur={x}, target={}",
            preferred_target.left
        );
        prev_x = x;
        assert!(engine.has_active_slides());
    }

    let final_moves = engine.evaluate_and_step_with_sampler(
        poll_time + AUTO_MOVE_SLIDE_DURATION_MS,
        far_cursor,
        &[descriptor],
        sampler,
    );
    assert_eq!(
        final_moves,
        vec![(key, preferred_target.left, preferred_target.top)]
    );
    assert!(
        !engine.has_active_slides(),
        "completed slide must clear active slide flag"
    );

    // 4. Cursor entering guard zone mid-slide immediately freezes/cancels the active slide.
    let next_poll = poll_time + AUTO_MOVE_POLL_INTERVAL_MS + 50;
    let _ = engine.evaluate_and_step_with_sampler(next_poll, far_cursor, &[descriptor], sampler);
    assert!(engine.has_active_slides());
    let hovered_mid_slide = (current_rect.left + 10, current_rect.top + 10);
    let cancelled_moves = engine.evaluate_and_step_with_sampler(
        next_poll + 40,
        hovered_mid_slide,
        &[descriptor],
        sampler,
    );
    assert!(cancelled_moves.is_empty());
    assert!(
        !engine.has_active_slides(),
        "hovering item mid-slide must immediately cancel active slide"
    );
}

#[test]
fn real_win32_wda_excludefromcapture_sampler_sees_through_overlay_to_underlying_stripes_and_whitespace(
) {
    let _guard = DESKTOP_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let bg_rect = RectI32::new(120, 120, 600, 440); // 480x320: left 240px striped, right 240px flat
    let ov_rect = RectI32::new(150, 160, 330, 380); // 180x220 directly over striped left half
    let flat_right_sample_rect = RectI32::new(390, 160, 570, 380); // 180x220 directly over flat right half

    let bg_win = ScopedPaintWindow::create(
        "LumaPaneTestAutoMoveBg",
        split_pattern_wnd_proc,
        bg_rect,
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
    );
    let ov_win = ScopedPaintWindow::create(
        "LumaPane.TestAutoMoveOverlay",
        solid_overlay_wnd_proc,
        ov_rect,
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
    );

    // Exclude solid-colored overlay from desktop capture so StretchBlt sees straight through to bg_win!
    unsafe {
        SetWindowDisplayAffinity(ov_win.raw(), WDA_EXCLUDEFROMCAPTURE).expect(
            "SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) must succeed on overlay HWND",
        );
        let _ = SetWindowPos(
            ov_win.raw(),
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(bg_win.raw(), None, true);
        let _ = UpdateWindow(bg_win.raw());
        let _ = InvalidateRect(ov_win.raw(), None, true);
        let _ = UpdateWindow(ov_win.raw());
    }

    let wait_until = Instant::now() + Duration::from_millis(180);
    while Instant::now() < wait_until {
        pump_messages();
        thread::sleep(Duration::from_millis(20));
    }

    let mut sampler = DesktopDensitySampler::new().expect("DesktopDensitySampler::new");
    let under_overlay_density = sampler
        .sample_screen_rect_density(ov_rect)
        .expect("sample underlying striped region through WDA_EXCLUDEFROMCAPTURE overlay");
    let flat_right_density = sampler
        .sample_screen_rect_density(flat_right_sample_rect)
        .expect("sample flat whitespace right half");

    assert!(
        under_overlay_density > AUTO_MOVE_DENSITY_THRESHOLD,
        "sampler must see through solid WDA_EXCLUDEFROMCAPTURE overlay to underlying stripes (> {AUTO_MOVE_DENSITY_THRESHOLD}), got {under_overlay_density}"
    );
    assert!(
        flat_right_density < 0.03,
        "flat #F8FAFC right half must measure near-zero density (< 0.03), got {flat_right_density}"
    );
    assert!(
        flat_right_density + AUTO_MOVE_MIN_IMPROVEMENT < under_overlay_density,
        "flat whitespace half ({flat_right_density}) must beat striped region ({under_overlay_density}) by at least {AUTO_MOVE_MIN_IMPROVEMENT}"
    );

    drop(ov_win);
    drop(bg_win);
}
