#![windows_subsystem = "windows"]

//! Controlled Win32 GUI target executable (`lumapane_test_target.exe`) for LumaPane desktop E2E verification.
//!
//! Renders a deterministic `PerMonitorV2` DPI-aware overlapped window containing:
//! - A native clickable `BUTTON` (`TARGET_BUTTON_CLIENT_RECT`) whose click count is immediately
//!   published via `SetPropW(hwnd, "LumaPaneTargetClicks", ...)`, `WM_TARGET_QUERY_CLICKS`,
//!   and atomic JSON persistence to `--state-file`;
//! - A native `EDIT` text input control (`TARGET_EDIT_CLIENT_RECT`) with `IDC_IBEAM` cursor;
//! - A pure `#FFFFFF` white background card (`TARGET_WHITE_CARD_CLIENT_RECT`) with `#111111` text;
//! - A high-saturation vivid multi-color RGB mosaic (`TARGET_VIVID_IMAGE_CLIENT_RECT`) for
//!   D3D11 `window_effects.hlsl` image color preservation and composite filter pixel sampling;
//! - An optional `--pattern right-dense-left-clean` split density backdrop for `Auto-Move` tests.

use std::env;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use lumapane_core::{atomic_write_json, RectI32};
use lumapane_e2e::{
    ensure_per_monitor_v2_dpi, TargetPatternMode, TargetStateSnapshot, TARGET_BUTTON_CLIENT_RECT,
    TARGET_EDIT_CLIENT_RECT, TARGET_VIVID_IMAGE_CLIENT_RECT, TARGET_WHITE_CARD_CLIENT_RECT,
    TARGET_WINDOW_CLASS, WM_TARGET_QUERY_CLICKS,
};
use lumapane_win32::id_from_hwnd;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    SetBkMode, SetTextColor, UpdateWindow, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HBRUSH,
    HDC, HGDIOBJ, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, IsWindow, LoadCursorW, PostQuitMessage, RegisterClassW,
    RemovePropW, SetPropW, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    TranslateMessage, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HMENU, IDC_ARROW, MSG,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_SHOW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE,
    WM_COMMAND, WM_CREATE, WM_DESTROY, WM_ERASEBKGND, WM_NCCREATE, WM_NCDESTROY, WM_PAINT,
    WNDCLASSW, WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE,
};

const CTRL_ID_COUNT_BUTTON: usize = 1001;
const CTRL_ID_SAMPLE_EDIT: usize = 1002;
const BN_CLICKED_NOTIFY: usize = 0;
const ES_AUTOHSCROLL_FLAG: u32 = 0x0080;

#[derive(Debug, Clone)]
struct TargetCliOptions {
    title: String,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    state_file: Option<PathBuf>,
    pattern: TargetPatternMode,
}

impl Default for TargetCliOptions {
    fn default() -> Self {
        Self {
            title: "LumaPane E2E Target".to_string(),
            x: 160,
            y: 140,
            width: 520,
            height: 360,
            state_file: None,
            pattern: TargetPatternMode::Standard,
        }
    }
}

impl TargetCliOptions {
    fn parse_from_env() -> Self {
        let mut opts = Self::default();
        let args: Vec<String> = env::args().skip(1).collect();
        let mut idx = 0;
        while idx < args.len() {
            match args[idx].as_str() {
                "--title" => {
                    if let Some(val) = args.get(idx + 1) {
                        opts.title.clone_from(val);
                        idx += 2;
                        continue;
                    }
                }
                "--x" => {
                    if let Some(val) = args.get(idx + 1).and_then(|s| s.parse::<i32>().ok()) {
                        opts.x = val;
                        idx += 2;
                        continue;
                    }
                }
                "--y" => {
                    if let Some(val) = args.get(idx + 1).and_then(|s| s.parse::<i32>().ok()) {
                        opts.y = val;
                        idx += 2;
                        continue;
                    }
                }
                "--width" => {
                    if let Some(val) = args.get(idx + 1).and_then(|s| s.parse::<i32>().ok()) {
                        opts.width = val.max(240);
                        idx += 2;
                        continue;
                    }
                }
                "--height" => {
                    if let Some(val) = args.get(idx + 1).and_then(|s| s.parse::<i32>().ok()) {
                        opts.height = val.max(200);
                        idx += 2;
                        continue;
                    }
                }
                "--state-file" => {
                    if let Some(val) = args.get(idx + 1) {
                        opts.state_file = Some(PathBuf::from(val));
                        idx += 2;
                        continue;
                    }
                }
                "--pattern" => {
                    if let Some(val) = args.get(idx + 1) {
                        opts.pattern = TargetPatternMode::from_cli_str(val);
                        idx += 2;
                        continue;
                    }
                }
                _ => {}
            }
            idx += 1;
        }
        opts
    }
}

struct TargetWindowState {
    base_title: String,
    state_file: Option<PathBuf>,
    pattern: TargetPatternMode,
    click_count: AtomicU32,
}

impl TargetWindowState {
    fn publish_state(&self, hwnd: HWND, count: u32) {
        unsafe {
            let _ = SetPropW(
                hwnd,
                w!("LumaPaneTargetClicks"),
                HANDLE((count as usize) as *mut _),
            );
        }

        if let Some(ref path) = self.state_file {
            let snapshot = TargetStateSnapshot {
                pid: std::process::id(),
                hwnd: id_from_hwnd(hwnd).as_i64(),
                title: self.base_title.clone(),
                click_count: count,
            };
            let _ = atomic_write_json(path, &snapshot);
        }

        let updated_title = format!("{} [clicks={count}]", self.base_title);
        let wide_title = to_wide_null(&updated_title);
        unsafe {
            let _ = SetWindowTextW(hwnd, PCWSTR(wide_title.as_ptr()));
        }
    }
}

fn to_wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

const fn to_win_rect(r: RectI32) -> RECT {
    RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

const fn bgr_colorref(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

struct PaintGuard {
    hwnd: HWND,
    ps: PAINTSTRUCT,
    hdc: HDC,
}

impl PaintGuard {
    fn begin(hwnd: HWND) -> Self {
        let mut ps = PAINTSTRUCT::default();
        let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
        Self { hwnd, ps, hdc }
    }

    fn hdc(&self) -> Option<HDC> {
        (!self.hdc.is_invalid() && !self.hdc.0.is_null()).then_some(self.hdc)
    }
}

impl Drop for PaintGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = EndPaint(self.hwnd, &self.ps);
        }
    }
}

struct SolidBrushGuard(HBRUSH);

impl SolidBrushGuard {
    fn create(color: COLORREF) -> Option<Self> {
        let brush = unsafe { CreateSolidBrush(color) };
        (!brush.is_invalid() && !brush.0.is_null()).then_some(Self(brush))
    }

    const fn raw(&self) -> HBRUSH {
        self.0
    }
}

impl Drop for SolidBrushGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(self.0 .0));
        }
    }
}

unsafe fn fill_solid_rect(hdc: HDC, rc: &RECT, color: COLORREF) {
    if let Some(brush) = SolidBrushGuard::create(color) {
        let _ = FillRect(hdc, rc, brush.raw());
    }
}

unsafe fn paint_standard_target(hwnd: HWND, hdc: HDC, clicks: u32) {
    let mut client_rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut client_rc);

    // Light neutral window canvas (#F4F4F5)
    fill_solid_rect(hdc, &client_rc, bgr_colorref(0xF4, 0xF4, 0xF5));

    // Pure #FFFFFF white background region ([220, 20, 460, 268])
    let white_rc = to_win_rect(TARGET_WHITE_CARD_CLIENT_RECT);
    fill_solid_rect(hdc, &white_rc, bgr_colorref(0xFF, 0xFF, 0xFF));

    // Sharp #111111 black text lines near the top of the pure white region ([232..448, 28..96]),
    // keeping [240..440, 115..255] pure uninterrupted #FFFFFF for deterministic pixel sampling.
    let _ = SetBkMode(hdc, TRANSPARENT);
    let _ = SetTextColor(hdc, bgr_colorref(0x11, 0x11, 0x11));

    let mut line1_rc = RECT {
        left: white_rc.left + 12,
        top: white_rc.top + 10,
        right: white_rc.right - 12,
        bottom: white_rc.top + 36,
    };
    let mut line1_text = to_wide_null("LumaPane White Surface");
    let _ = DrawTextW(
        hdc,
        &mut line1_text,
        &mut line1_rc,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );

    let mut line2_rc = RECT {
        left: white_rc.left + 12,
        top: white_rc.top + 38,
        right: white_rc.right - 12,
        bottom: white_rc.top + 64,
    };
    let mut line2_text = to_wide_null(&format!("Button Clicks: {clicks}"));
    let _ = DrawTextW(
        hdc,
        &mut line2_text,
        &mut line2_rc,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );

    // Sharp dark horizontal rule inside header ([232..440, 72..78]) for crisp high-contrast edge verification
    let rule_rc = RECT {
        left: white_rc.left + 12,
        top: white_rc.top + 52,
        right: white_rc.right - 16,
        bottom: white_rc.top + 57,
    };
    fill_solid_rect(hdc, &rule_rc, bgr_colorref(0x11, 0x11, 0x11));

    // High-saturation vivid multi-color image block ([24, 156, 204, 268]):
    // 2x2 rich vivid tiles with saturated inner accent bands so every interior pixel carries
    // high HSV saturation (> 0.80) and local chroma variance for window_effects.hlsl image preservation.
    let img = TARGET_VIVID_IMAGE_CLIENT_RECT;
    let mid_x = (img.left + img.right) / 2; // 114
    let mid_y = (img.top + img.bottom) / 2; // 212

    // Top-left tile ([24..114, 156..212]): Vivid Crimson Red (#E11D48) + Coral Red accent (#F43F5E)
    let tl_rc = RECT {
        left: img.left,
        top: img.top,
        right: mid_x,
        bottom: mid_y,
    };
    fill_solid_rect(hdc, &tl_rc, bgr_colorref(0xE1, 0x1D, 0x48));
    let tl_inner = RECT {
        left: img.left + 8,
        top: img.top + 8,
        right: mid_x - 8,
        bottom: img.top + 16,
    };
    fill_solid_rect(hdc, &tl_inner, bgr_colorref(0xFF, 0x24, 0x52));

    // Top-right tile ([114..204, 156..212]): Vivid Emerald Green (#10B981) + Lime Green accent (#22C55E)
    let tr_rc = RECT {
        left: mid_x,
        top: img.top,
        right: img.right,
        bottom: mid_y,
    };
    fill_solid_rect(hdc, &tr_rc, bgr_colorref(0x10, 0xB9, 0x81));
    let tr_inner = RECT {
        left: mid_x + 8,
        top: img.top + 8,
        right: img.right - 8,
        bottom: img.top + 16,
    };
    fill_solid_rect(hdc, &tr_inner, bgr_colorref(0x16, 0xC7, 0x6A));

    // Bottom-left tile ([24..114, 212..268]): Vivid Amber Gold (#F59E0B)
    let bl_rc = RECT {
        left: img.left,
        top: mid_y,
        right: mid_x,
        bottom: img.bottom,
    };
    fill_solid_rect(hdc, &bl_rc, bgr_colorref(0xF5, 0x9E, 0x0B));

    // Bottom-right tile ([114..204, 212..268]): Vivid Royal Blue (#2563EB)
    let br_rc = RECT {
        left: mid_x,
        top: mid_y,
        right: img.right,
        bottom: img.bottom,
    };
    fill_solid_rect(hdc, &br_rc, bgr_colorref(0x25, 0x63, 0xEB));
}

unsafe fn paint_right_dense_left_clean(hdc: HDC, hwnd: HWND) {
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let mid_x = (rc.left + rc.right) / 2;

    // Left half: pure flat #F8FAFC whitespace (edge density ~0.000)
    let clean_color = bgr_colorref(0xF8, 0xFA, 0xFC);
    fill_solid_rect(hdc, &rc, clean_color);

    // Right half: high-contrast black-and-white dense checkerboard/stripes (edge density > 0.40)
    if let Some(dark_brush) = SolidBrushGuard::create(bgr_colorref(0x09, 0x09, 0x0B)) {
        let cell_w = 12;
        let cell_h = 6;
        let mut y = rc.top;
        let mut row = 0;
        while y < rc.bottom {
            let y_end = (y + cell_h).min(rc.bottom);
            let mut x = mid_x;
            let mut col = 0;
            while x < rc.right {
                if (row + col) % 2 == 0 {
                    let cell_rc = RECT {
                        left: x,
                        top: y,
                        right: (x + cell_w).min(rc.right),
                        bottom: y_end,
                    };
                    let _ = FillRect(hdc, &cell_rc, dark_brush.raw());
                }
                x += cell_w;
                col += 1;
            }
            y += cell_h;
            row += 1;
        }
    }
}

unsafe extern "system" fn target_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    catch_unwind(AssertUnwindSafe(|| unsafe {
        target_wnd_proc_inner(hwnd, msg, wparam, lparam)
    }))
    .unwrap_or(LRESULT(0))
}

unsafe fn target_wnd_proc_inner(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        if !cs.is_null() {
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const TargetWindowState;
    let state = unsafe { state_ptr.as_ref() };

    match msg {
        WM_CREATE => {
            if let Some(st) = state {
                if st.pattern == TargetPatternMode::Standard {
                    let hinstance = GetModuleHandleW(PCWSTR::null())
                        .map(|m| HINSTANCE(m.0))
                        .unwrap_or_default();

                    let btn = TARGET_BUTTON_CLIENT_RECT;
                    let _ = CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        w!("BUTTON"),
                        w!("计数按钮"),
                        WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                        btn.left,
                        btn.top,
                        btn.width(),
                        btn.height(),
                        hwnd,
                        HMENU(CTRL_ID_COUNT_BUTTON as *mut _),
                        hinstance,
                        None,
                    );

                    let edit = TARGET_EDIT_CLIENT_RECT;
                    let _ = CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        w!("EDIT"),
                        w!("LumaPane E2E Sample"),
                        WS_CHILD
                            | WS_VISIBLE
                            | WS_BORDER
                            | WS_TABSTOP
                            | WINDOW_STYLE(ES_AUTOHSCROLL_FLAG),
                        edit.left,
                        edit.top,
                        edit.width(),
                        edit.height(),
                        hwnd,
                        HMENU(CTRL_ID_SAMPLE_EDIT as *mut _),
                        hinstance,
                        None,
                    );
                }
                st.publish_state(hwnd, 0);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let ctrl_id = wparam.0 & 0xFFFF;
            let notify_code = (wparam.0 >> 16) & 0xFFFF;
            if ctrl_id == CTRL_ID_COUNT_BUTTON && notify_code == BN_CLICKED_NOTIFY {
                if let Some(st) = state {
                    let next = st.click_count.fetch_add(1, Ordering::SeqCst) + 1;
                    st.publish_state(hwnd, next);
                    let _ = InvalidateRect(hwnd, None, false);
                }
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_TARGET_QUERY_CLICKS => {
            let count = state.map_or(0, |st| st.click_count.load(Ordering::SeqCst));
            LRESULT(count as isize)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let paint = PaintGuard::begin(hwnd);
            if let Some(hdc) = paint.hdc() {
                match state.map(|s| s.pattern).unwrap_or_default() {
                    TargetPatternMode::Standard => {
                        let clicks = state.map_or(0, |s| s.click_count.load(Ordering::SeqCst));
                        paint_standard_target(hwnd, hdc, clicks);
                    }
                    TargetPatternMode::RightDenseLeftClean => {
                        paint_right_dense_left_clean(hdc, hwnd);
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = RemovePropW(hwnd, w!("LumaPaneTargetClicks"));
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    ensure_per_monitor_v2_dpi();
    let opts = TargetCliOptions::parse_from_env();

    let state = Box::new(TargetWindowState {
        base_title: opts.title.clone(),
        state_file: opts.state_file,
        pattern: opts.pattern,
        click_count: AtomicU32::new(0),
    });

    let hinstance = unsafe {
        GetModuleHandleW(PCWSTR::null())
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default()
    };
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
    let class_wide = to_wide_null(TARGET_WINDOW_CLASS);
    let title_wide = to_wide_null(&opts.title);

    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(target_wnd_proc),
        hInstance: hinstance,
        hCursor: cursor,
        lpszClassName: PCWSTR(class_wide.as_ptr()),
        ..Default::default()
    };

    if unsafe { RegisterClassW(&wc) } == 0 {
        std::process::exit(1);
    }

    let state_raw = Box::into_raw(state);
    let hwnd_res = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_wide.as_ptr()),
            PCWSTR(title_wide.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            opts.x,
            opts.y,
            opts.width,
            opts.height,
            HWND::default(),
            None,
            hinstance,
            Some(state_raw.cast()),
        )
    };

    let Ok(hwnd) = hwnd_res else {
        unsafe {
            let _ = Box::from_raw(state_raw);
        }
        std::process::exit(2);
    };

    // Guarantee minimum client dimensions (480x290) even on >=200% High-DPI displays with tall title bars
    // so deterministic shader sampling rectangles are never clipped.
    if opts.pattern == TargetPatternMode::Standard {
        let mut client_rc = RECT::default();
        let mut win_rc = RECT::default();
        if unsafe { GetClientRect(hwnd, &mut client_rc) }.is_ok()
            && unsafe { GetWindowRect(hwnd, &mut win_rc) }.is_ok()
        {
            let client_w = client_rc.right - client_rc.left;
            let client_h = client_rc.bottom - client_rc.top;
            let deficit_w = (480 - client_w).max(0);
            let deficit_h = (290 - client_h).max(0);
            if deficit_w > 0 || deficit_h > 0 {
                let outer_w = (win_rc.right - win_rc.left).max(opts.width);
                let outer_h = (win_rc.bottom - win_rc.top).max(opts.height);
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND::default(),
                        0,
                        0,
                        outer_w.saturating_add(deficit_w),
                        outer_h.saturating_add(deficit_h),
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = InvalidateRect(hwnd, None, true);
        let _ = UpdateWindow(hwnd);
    }

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) }.0 > 0 {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe {
        if IsWindow(hwnd).as_bool() {
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
        }
        let _ = Box::from_raw(state_raw);
    }
}
