//! Picture-in-Picture interactive input forwarding, inverse-matrix coordinate mapping,
//! `SmartDrag` text-vs-window drag classification, and cursor-following `MagnifierOverlay`
//! (`LumaPane.PipMagnifier`).
//!
//! Enforces strict non-activating overlay invariants (`WS_EX_LAYERED | WS_EX_TOOLWINDOW |
//! WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST`, `WM_MOUSEACTIVATE -> MA_NOACTIVATE`,
//! and `WDA_EXCLUDEFROMCAPTURE`) without ever mutating external target windows' `GWL_EXSTYLE`.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;

use lumapane_core::{AppConfig, HwndId, RectI32};
use lumapane_win32::{
    get_dpi_for_hwnd, get_monitor_bounds_for_hwnd, get_virtual_screen_bounds,
    get_window_class_name, get_window_rect_raw, hwnd_from_id, id_from_hwnd, is_valid_window,
    scale_dip_to_px, scale_dip_to_px_f32, Win32Error, Win32Result,
};
use tracing::{debug, trace};
use windows::core::Error as WinError;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, S_FALSE, S_OK, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_BRUSH_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{GdiFlush, ScreenToClient};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_TextControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ChildWindowFromPointEx, GetClassLongPtrW, GetClientRect, GetCursorPos, GetGUIThreadInfo,
    GetWindowLongPtrW, GetWindowThreadProcessId, IsChild, LoadCursorW, PostMessageW,
    SendMessageTimeoutW, CWP_SKIPDISABLED, CWP_SKIPINVISIBLE, CWP_SKIPTRANSPARENT, GCLP_HCURSOR,
    GUITHREADINFO, GUI_CARETBLINKING, GWL_STYLE, HWND_TOPMOST, IDC_IBEAM, SMTO_ABORTIFHUNG,
    WM_CHAR, WM_GETTEXTLENGTH, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WS_CHILD,
};

use crate::d2d::{d2d_color_rgba, D2dContext, PixelSize, PremultipliedDibSurface};
use crate::layered_hwnd::{LayeredSurfaceWindow, LayeredWindowOptions, OverlayMouseButton};
use crate::pip::{
    compute_crop_pixel_rect, PipHostInputEvent, PipManager, PipSessionSnapshot,
    PIP_DRAG_THRESHOLD_DIP,
};

const MODULE_NAME: &str = "overlay::interact";
const UI_FONT_FAMILY: &str = "Microsoft YaHei UI";

/// Win32 window class suffix registered for the cursor-following PiP magnifier (`"LumaPane.PipMagnifier"`).
pub const MAGNIFIER_OVERLAY_CLASS_SUFFIX: &str = "PipMagnifier";

/// Default cursor offset (`18.0` DIP) separating the magnifier lens from the live pointer.
pub const MAGNIFIER_CURSOR_OFFSET_DIP: f32 = 18.0;

/// Minimum interval (`33` ms, ~30 FPS cap) between native `PrintWindow` source captures for the magnifier.
pub const MAGNIFIER_CAPTURE_MIN_INTERVAL_MS: u64 = 33;

/// Minimum clamped physical-pixel width/height of the magnifier lens.
pub const MAGNIFIER_MIN_SIZE_PX: u32 = 80;

/// Maximum clamped physical-pixel width/height of the magnifier lens.
pub const MAGNIFIER_MAX_SIZE_PX: u32 = 400;

/// Minimum clamped magnification factor for the magnifier lens.
pub const MAGNIFIER_MIN_ZOOM: f32 = 1.5;

/// Maximum clamped magnification factor for the magnifier lens.
pub const MAGNIFIER_MAX_ZOOM: f32 = 5.0;

/// Maximum child-window hierarchy depth traversed by [`resolve_deepest_child_control`].
pub const MAX_CHILD_RESOLVE_DEPTH: usize = 32;

const BM_CLICK_MSG: u32 = 0x00F5;
const EM_SETSEL_MSG: u32 = 0x00B1;
const EM_CHARFROMPOS_MSG: u32 = 0x00D7;
const MK_LBUTTON_FLAG: usize = 0x0001;
const MK_RBUTTON_FLAG: usize = 0x0002;
const MK_MBUTTON_FLAG: usize = 0x0010;
const EDIT_MSG_TIMEOUT_MS: u32 = 60;

const PW_RENDERFULLCONTENT_FLAG: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
const PW_DEFAULT_FLAG: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(0);

/// `#111827` dark slate backdrop in premultiplied BGRA `[B, G, R, A]`.
const BACKDROP_BGRA: [u8; 4] = [0x27, 0x18, 0x11, 0xFF];

const MAGNIFIER_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: MAGNIFIER_OVERLAY_CLASS_SUFFIX,
    click_through: true,
    topmost: true,
    exclude_from_capture: false,
};

/// Source-window offset and virtual-desktop coordinate mapped from a PiP client-space point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InverseMappedPoint {
    /// Physical-pixel X offset relative to `target_raw_rect.left`.
    pub source_raw_offset_x: i32,
    /// Physical-pixel Y offset relative to `target_raw_rect.top`.
    pub source_raw_offset_y: i32,
    /// Virtual-desktop screen X coordinate inside the live target window.
    pub target_screen_x: i32,
    /// Virtual-desktop screen Y coordinate inside the live target window.
    pub target_screen_y: i32,
}

/// Deepest child control and client-relative coordinates resolved at a mapped target screen point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ResolvedChildControl {
    /// Deepest visible, enabled, non-transparent child control (or `target_hwnd` itself).
    pub leaf_hwnd: HwndId,
    /// Client-space X coordinate relative to `leaf_hwnd`.
    pub leaf_client_x: i32,
    /// Client-space Y coordinate relative to `leaf_hwnd`.
    pub leaf_client_y: i32,
}

/// Gesture semantic classification for a left-button press inside an interactive PiP window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SmartDragClassification {
    /// Editable or selectable text control (`Edit`, `RichEdit`, `Scintilla`, `IDC_IBEAM`, UIA text/document).
    TextSelection,
    /// Blank background panel, static container, button, or non-text chrome (drag moves PiP, click forwards).
    WindowMoveOrClick,
}

/// Packs signed 16-bit client or screen coordinates `(x, y)` into a Win32 mouse message [`LPARAM`].
#[must_use]
pub const fn pack_client_lparam(x: i32, y: i32) -> LPARAM {
    let min16 = i16::MIN as i32;
    let max16 = i16::MAX as i32;
    let clamped_x = if x < min16 {
        min16
    } else if x > max16 {
        max16
    } else {
        x
    };
    let clamped_y = if y < min16 {
        min16
    } else if y > max16 {
        max16
    } else {
        y
    };

    let lo = (clamped_x as i16 as u16) as usize;
    let hi = ((clamped_y as i16 as u16) as usize) << 16;
    LPARAM((hi | lo) as isize)
}

/// Returns `true` when `class_name` identifies a Win32 `Edit` or `RichEdit` text input control.
#[must_use]
pub fn is_edit_like_class(class_name: &str) -> bool {
    let trimmed = class_name.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.eq_ignore_ascii_case("Edit")
        || trimmed.eq_ignore_ascii_case("RichEdit")
        || trimmed.eq_ignore_ascii_case("RICHEDIT50W")
        || trimmed.eq_ignore_ascii_case("RichEditD2DPT")
    {
        return true;
    }
    trimmed.to_ascii_lowercase().starts_with("richedit")
}

/// Returns `true` when `class_name` identifies a known editable or selectable text surface class.
#[must_use]
pub fn is_text_editable_or_selectable_class(class_name: &str) -> bool {
    if is_edit_like_class(class_name) {
        return true;
    }
    let trimmed = class_name.trim();
    trimmed.eq_ignore_ascii_case("Scintilla") || trimmed.eq_ignore_ascii_case("SysCredential")
}

/// Maps a PiP client point `(pip_client_x, pip_client_y)` inside `(pip_width, pip_height)` back
/// into the cropped source pixel space and virtual-desktop screen coordinates of `target_raw_rect`.
#[must_use]
pub fn inverse_map_pip_to_source(
    pip_client_pt: (i32, i32),
    pip_client_size: (i32, i32),
    crop_pixel_rect: RectI32,
    target_raw_rect: RectI32,
) -> InverseMappedPoint {
    let (pip_client_x, pip_client_y) = pip_client_pt;
    let pip_w = pip_client_size.0.max(1) as f64;
    let pip_h = pip_client_size.1.max(1) as f64;

    let crop_w = crop_pixel_rect.width().max(1);
    let crop_h = crop_pixel_rect.height().max(1);

    let dx = ((pip_client_x as f64 / pip_w) * (crop_w as f64)).round();
    let dy = ((pip_client_y as f64 / pip_h) * (crop_h as f64)).round();

    let raw_x = ((crop_pixel_rect.left as f64) + dx).clamp(i32::MIN as f64, i32::MAX as f64) as i32;
    let raw_y = ((crop_pixel_rect.top as f64) + dy).clamp(i32::MIN as f64, i32::MAX as f64) as i32;

    let max_x = crop_pixel_rect
        .right
        .saturating_sub(1)
        .max(crop_pixel_rect.left);
    let max_y = crop_pixel_rect
        .bottom
        .saturating_sub(1)
        .max(crop_pixel_rect.top);

    let source_raw_offset_x = raw_x.clamp(crop_pixel_rect.left, max_x);
    let source_raw_offset_y = raw_y.clamp(crop_pixel_rect.top, max_y);

    let target_screen_x = target_raw_rect.left.saturating_add(source_raw_offset_x);
    let target_screen_y = target_raw_rect.top.saturating_add(source_raw_offset_y);

    InverseMappedPoint {
        source_raw_offset_x,
        source_raw_offset_y,
        target_screen_x,
        target_screen_y,
    }
}

/// Computes the non-overlapping screen rectangle for `MagnifierOverlay`, placing it `+18dp, +18dp`
/// bottom-right of `cursor_screen` and flipping left/above near `work_rect` edges.
#[must_use]
pub fn compute_magnifier_screen_rect(
    cursor_screen: (i32, i32),
    lens_size_px: u32,
    dpi: u32,
    work_rect: RectI32,
) -> RectI32 {
    let (cx, cy) = cursor_screen;
    let size = (lens_size_px.clamp(MAGNIFIER_MIN_SIZE_PX, MAGNIFIER_MAX_SIZE_PX)) as i32;
    let offset = scale_dip_to_px(MAGNIFIER_CURSOR_OFFSET_DIP, dpi).max(8);

    let right_cand = cx.saturating_add(offset);
    let left_cand = cx.saturating_sub(size).saturating_sub(offset);

    let mut left = if work_rect.width() >= size {
        let max_left = work_rect.right.saturating_sub(size).max(work_rect.left);
        if right_cand.saturating_add(size) <= work_rect.right {
            right_cand.clamp(work_rect.left, max_left)
        } else if left_cand >= work_rect.left {
            left_cand.clamp(work_rect.left, max_left)
        } else {
            right_cand.clamp(work_rect.left, max_left)
        }
    } else {
        right_cand
    };

    let bottom_cand = cy.saturating_add(offset);
    let top_cand = cy.saturating_sub(size).saturating_sub(offset);

    let mut top = if work_rect.height() >= size {
        let max_top = work_rect.bottom.saturating_sub(size).max(work_rect.top);
        if bottom_cand.saturating_add(size) <= work_rect.bottom {
            bottom_cand.clamp(work_rect.top, max_top)
        } else if top_cand >= work_rect.top {
            top_cand.clamp(work_rect.top, max_top)
        } else {
            bottom_cand.clamp(work_rect.top, max_top)
        }
    } else {
        bottom_cand
    };

    let mut rect = RectI32::new(
        left,
        top,
        left.saturating_add(size),
        top.saturating_add(size),
    );
    if rect.contains_point(cx, cy) {
        if work_rect.width() > 0 && cx > work_rect.left.saturating_add(work_rect.width() / 2) {
            left = left_cand;
        } else {
            left = right_cand;
        }
        if work_rect.height() > 0 && cy > work_rect.top.saturating_add(work_rect.height() / 2) {
            top = top_cand;
        } else {
            top = bottom_cand;
        }
        rect = RectI32::new(
            left,
            top,
            left.saturating_add(size),
            top.saturating_add(size),
        );
    }

    rect
}

/// Recursively resolves the deepest visible, enabled, non-transparent child control under
/// `target_screen_pt` inside `target_hwnd` (depth bounded to `<= 32`).
pub fn resolve_deepest_child_control(
    target_hwnd: HwndId,
    target_screen_pt: (i32, i32),
) -> Win32Result<ResolvedChildControl> {
    if !is_valid_window(target_hwnd) {
        return Err(Win32Error::InvalidWindow(target_hwnd));
    }

    let mut cur_hwnd = hwnd_from_id(target_hwnd);
    let mut cur_client_pt = POINT {
        x: target_screen_pt.0,
        y: target_screen_pt.1,
    };
    if !unsafe { ScreenToClient(cur_hwnd, &mut cur_client_pt).as_bool() } {
        return Err(Win32Error::WinApi {
            context: "ScreenToClient(resolve_deepest_child_control)",
            source: WinError::from_win32(),
        });
    }

    let skip_flags = CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT;
    for _ in 0..MAX_CHILD_RESOLVE_DEPTH {
        let child = unsafe { ChildWindowFromPointEx(cur_hwnd, cur_client_pt, skip_flags) };
        if child.0.is_null() || child == cur_hwnd || !is_valid_window(id_from_hwnd(child)) {
            break;
        }

        let mut next_pt = POINT {
            x: target_screen_pt.0,
            y: target_screen_pt.1,
        };
        if !unsafe { ScreenToClient(child, &mut next_pt).as_bool() } {
            break;
        }

        cur_hwnd = child;
        cur_client_pt = next_pt;
    }

    Ok(ResolvedChildControl {
        leaf_hwnd: id_from_hwnd(cur_hwnd),
        leaf_client_x: cur_client_pt.x,
        leaf_client_y: cur_client_pt.y,
    })
}

/// Returns `true` when `leaf_hwnd` exposes the system `IDC_IBEAM` text-selection cursor
/// (via its registered window class cursor or active child caret state).
#[must_use]
pub fn is_ibeam_cursor_active_for_window(leaf_hwnd: HwndId, _target_screen_pt: (i32, i32)) -> bool {
    if !is_valid_window(leaf_hwnd) {
        return false;
    }

    let Ok(ibeam) = (unsafe { LoadCursorW(None, IDC_IBEAM) }) else {
        return false;
    };
    if ibeam.is_invalid() || ibeam.0.is_null() {
        return false;
    }

    let raw_leaf = hwnd_from_id(leaf_hwnd);
    let class_cursor = unsafe { GetClassLongPtrW(raw_leaf, GCLP_HCURSOR) };
    if class_cursor != 0 && class_cursor == (ibeam.0 as usize) {
        return true;
    }

    let style = unsafe { GetWindowLongPtrW(raw_leaf, GWL_STYLE) } as u32;
    if (style & WS_CHILD.0) != 0 {
        let tid = unsafe { GetWindowThreadProcessId(raw_leaf, None) };
        if tid != 0 {
            let mut gti = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetGUIThreadInfo(tid, &mut gti) }.is_ok()
                && gti.hwndCaret == raw_leaf
                && (gti.flags.0 & GUI_CARETBLINKING.0) != 0
            {
                return true;
            }
        }
    }

    false
}

struct CoInitGuard {
    should_uninit: bool,
}

impl CoInitGuard {
    fn init_sta() -> Option<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Some(Self {
                should_uninit: true,
            })
        } else {
            // RPC_E_CHANGED_MODE means COM is already initialized on this thread as MTA; usable without uninit.
            Some(Self {
                should_uninit: false,
            })
        }
    }
}

impl Drop for CoInitGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

fn is_uia_text_element_at_point(target_hwnd: HwndId, target_screen_pt: (i32, i32)) -> bool {
    if !is_valid_window(target_hwnd) {
        return false;
    }

    let raw_target = hwnd_from_id(target_hwnd);
    let mut target_pid: u32 = 0;
    let _ = unsafe { GetWindowThreadProcessId(raw_target, Some(&raw mut target_pid)) };
    if target_pid == 0 {
        return false;
    }

    let Some(_com_guard) = CoInitGuard::init_sta() else {
        return false;
    };

    let Ok(uia): windows::core::Result<IUIAutomation> =
        (unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) })
    else {
        return false;
    };

    let pt = POINT {
        x: target_screen_pt.0,
        y: target_screen_pt.1,
    };
    let Ok(elem) = (unsafe { uia.ElementFromPoint(pt) }) else {
        return false;
    };

    let Ok(elem_pid) = (unsafe { elem.CurrentProcessId() }) else {
        return false;
    };
    if elem_pid != (target_pid as i32) {
        return false;
    }

    if let Ok(native_hwnd) = unsafe { elem.CurrentNativeWindowHandle() } {
        if !native_hwnd.0.is_null()
            && native_hwnd != raw_target
            && !unsafe { IsChild(raw_target, native_hwnd).as_bool() }
        {
            return false;
        }
    }

    let Ok(control_type) = (unsafe { elem.CurrentControlType() }) else {
        return false;
    };

    control_type == UIA_EditControlTypeId
        || control_type == UIA_DocumentControlTypeId
        || control_type == UIA_TextControlTypeId
}

/// Classifies a mapped target point inside `target_hwnd` / `leaf_hwnd` for `SmartDrag`.
#[must_use]
pub fn classify_smart_drag_target(
    target_hwnd: HwndId,
    leaf_hwnd: HwndId,
    target_screen_pt: (i32, i32),
) -> SmartDragClassification {
    let leaf_class = get_window_class_name(leaf_hwnd);
    if is_text_editable_or_selectable_class(&leaf_class) {
        return SmartDragClassification::TextSelection;
    }
    if is_ibeam_cursor_active_for_window(leaf_hwnd, target_screen_pt) {
        return SmartDragClassification::TextSelection;
    }
    if leaf_class.eq_ignore_ascii_case("Button") || leaf_class.eq_ignore_ascii_case("Static") {
        return SmartDragClassification::WindowMoveOrClick;
    }
    if is_uia_text_element_at_point(target_hwnd, target_screen_pt) {
        return SmartDragClassification::TextSelection;
    }

    SmartDragClassification::WindowMoveOrClick
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MagnifierRenderKey {
    target_hwnd: HwndId,
    source_offset_x: i32,
    source_offset_y: i32,
    size_px: u32,
    zoom_milli: u32,
    capture_generation: u64,
}

struct MagnifierSourceCache {
    target_hwnd: HwndId,
    last_capture_ms: Option<u64>,
    generation: u64,
    dib: PremultipliedDibSurface,
}

/// Cursor-following high-resolution Direct2D magnifier lens (`LumaPane.PipMagnifier`).
#[derive(Default)]
pub struct MagnifierOverlay {
    window: Option<LayeredSurfaceWindow>,
    visible: bool,
    screen_rect: Option<RectI32>,
    last_render_key: Option<MagnifierRenderKey>,
    source_cache: Option<MagnifierSourceCache>,
    sample_buffer: Vec<u8>,
}

impl MagnifierOverlay {
    /// Creates an idle [`MagnifierOverlay`] without allocating a Win32 `HWND` until needed.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the owned `LumaPane.PipMagnifier` window handle when created.
    #[must_use]
    pub fn hwnd(&self) -> Option<HwndId> {
        self.window.as_ref().map(LayeredSurfaceWindow::hwnd_id)
    }

    /// Returns `true` when the magnifier lens is currently visible on screen.
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.visible
            && self
                .window
                .as_ref()
                .is_some_and(LayeredSurfaceWindow::is_visible)
    }

    /// Returns the current screen-space rectangle of the visible magnifier lens.
    #[must_use]
    pub fn screen_rect(&self) -> Option<RectI32> {
        if self.is_visible() {
            self.screen_rect
        } else {
            None
        }
    }

    /// Hides the magnifier window without destroying its reusable `HWND` or cached DIB.
    pub fn hide(&mut self) {
        if let Some(ref mut win) = self.window {
            let _ = win.hide();
        }
        self.visible = false;
        self.screen_rect = None;
        self.last_render_key = None;
    }

    /// Clears cached source bitmap data if it belonged to `target_hwnd`.
    pub fn invalidate_target(&mut self, target_hwnd: HwndId) {
        if self
            .source_cache
            .as_ref()
            .is_some_and(|c| c.target_hwnd == target_hwnd)
        {
            self.source_cache = None;
        }
        if self
            .last_render_key
            .is_some_and(|k| k.target_hwnd == target_hwnd)
        {
            self.hide();
        }
    }

    /// Destroys the owned `LumaPane.PipMagnifier` window and frees all cached pixel surfaces.
    pub fn shutdown(&mut self) {
        self.window = None;
        self.visible = false;
        self.screen_rect = None;
        self.last_render_key = None;
        self.source_cache = None;
        self.sample_buffer.clear();
    }

    fn update_and_present(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        config: &AppConfig,
        snap: &PipSessionSnapshot,
    ) -> Win32Result<()> {
        let target_hwnd = snap.target_hwnd;
        let target_raw_rect = get_window_rect_raw(target_hwnd)?;
        let raw_w = target_raw_rect.width().max(1);
        let raw_h = target_raw_rect.height().max(1);

        let crop_px = compute_crop_pixel_rect(raw_w, raw_h, snap.crop_rect.clone());
        let pip_client_pt = (
            cursor_screen.0.saturating_sub(snap.displayed_rect.left),
            cursor_screen.1.saturating_sub(snap.displayed_rect.top),
        );
        let mapped = inverse_map_pip_to_source(
            pip_client_pt,
            (snap.displayed_rect.width(), snap.displayed_rect.height()),
            crop_px,
            target_raw_rect,
        );

        let dpi = get_dpi_for_hwnd(snap.pip_hwnd);
        let work_rect = get_monitor_bounds_for_hwnd(snap.pip_hwnd)
            .map(|m| m.work_rect)
            .unwrap_or_else(|_| get_virtual_screen_bounds());

        let size_px = config
            .pip
            .magnifier_size_px
            .clamp(MAGNIFIER_MIN_SIZE_PX, MAGNIFIER_MAX_SIZE_PX);
        let zoom = if config.pip.magnifier_zoom.is_finite() {
            config
                .pip
                .magnifier_zoom
                .clamp(MAGNIFIER_MIN_ZOOM, MAGNIFIER_MAX_ZOOM)
        } else {
            2.5
        };
        let zoom_milli = (zoom * 1000.0).round() as u32;

        let lens_screen_rect =
            compute_magnifier_screen_rect(cursor_screen, size_px, dpi, work_rect);

        // Refresh 1:1 native-resolution source PrintWindow capture at most once every 33ms.
        let capture_size = PixelSize::new_clamped(raw_w as u32, raw_h as u32);
        let needs_capture = match self.source_cache.as_ref() {
            None => true,
            Some(cache) => {
                cache.target_hwnd != target_hwnd
                    || cache.dib.size() != capture_size
                    || cache.last_capture_ms.is_none_or(|prev| {
                        now_ms.saturating_sub(prev) >= MAGNIFIER_CAPTURE_MIN_INTERVAL_MS
                    })
            }
        };

        if needs_capture {
            let mut dib = match self.source_cache.take() {
                Some(mut existing) => {
                    existing.dib.ensure_size(capture_size)?;
                    existing.dib
                }
                None => PremultipliedDibSurface::new(capture_size)?,
            };

            capture_source_into_dib(target_hwnd, &mut dib);
            let next_gen = self
                .source_cache
                .as_ref()
                .map_or(1, |c| c.generation.wrapping_add(1))
                .max(1);
            // Increment generation monotonically even across `take()`
            let prev_gen = self.last_render_key.map_or(0, |k| k.capture_generation);
            let generation = prev_gen.wrapping_add(1).max(next_gen);

            self.source_cache = Some(MagnifierSourceCache {
                target_hwnd,
                last_capture_ms: Some(now_ms),
                generation,
                dib,
            });
        }

        let capture_generation = self.source_cache.as_ref().map_or(0, |c| c.generation);
        let render_key = MagnifierRenderKey {
            target_hwnd,
            source_offset_x: mapped.source_raw_offset_x,
            source_offset_y: mapped.source_raw_offset_y,
            size_px,
            zoom_milli,
            capture_generation,
        };

        let exclude_from_capture = !config.general.allow_screen_capture;
        if self.window.is_none() {
            self.window = Some(LayeredSurfaceWindow::create(LayeredWindowOptions {
                exclude_from_capture,
                ..MAGNIFIER_WINDOW_OPTIONS
            })?);
        } else if let Some(ref mut win) = self.window {
            let _ = win.set_exclude_from_capture(exclude_from_capture);
        }

        // Fast 0-pixel SetWindowPos path when lens image has not changed.
        if self.visible && self.last_render_key == Some(render_key) {
            if let Some(ref mut win) = self.window {
                win.move_without_redraw(
                    lens_screen_rect.left,
                    lens_screen_rect.top,
                    Some(HWND_TOPMOST),
                    true,
                )?;
            }
            self.screen_rect = Some(lens_screen_rect);
            return Ok(());
        }

        let sample_w = ((size_px as f32) / zoom).round().max(1.0) as u32;
        let sample_h = ((size_px as f32) / zoom).round().max(1.0) as u32;

        if let Some(ref cache) = self.source_cache {
            extract_opaque_neighborhood_bgra(
                &cache.dib,
                (mapped.source_raw_offset_x, mapped.source_raw_offset_y),
                (sample_w, sample_h),
                &mut self.sample_buffer,
            );
        } else {
            let total = (sample_w as usize)
                .saturating_mul(sample_h as usize)
                .saturating_mul(4);
            self.sample_buffer.resize(total, 0xFF);
        }

        let badge_font_px = scale_dip_to_px_f32(10.5, dpi).clamp(10.0, 22.0);
        let badge_format = d2d.create_text_format(UI_FONT_FAMILY, badge_font_px, true)?;
        let zoom_label = format!("{zoom:.1}×");
        let sample_slice = &self.sample_buffer;
        let canvas_size = PixelSize::new_clamped(size_px, size_px);

        if let Some(ref mut win) = self.window {
            win.render_and_commit(
                d2d,
                lens_screen_rect.left,
                lens_screen_rect.top,
                canvas_size,
                255,
                Some(HWND_TOPMOST),
                true,
                |rt, _dw, sz| {
                    draw_magnifier_lens(
                        rt,
                        sz,
                        dpi,
                        sample_slice,
                        (sample_w, sample_h),
                        &zoom_label,
                        &badge_format,
                    )
                },
            )?;
        }

        self.visible = true;
        self.screen_rect = Some(lens_screen_rect);
        self.last_render_key = Some(render_key);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
enum ActiveLeftGesture {
    TargetTextOrControlDrag {
        leaf_hwnd: HwndId,
        is_button: bool,
        is_win32_edit: bool,
        edit_anchor_char: Option<usize>,
    },
    SmartWindowMoveOrClick {
        press_screen_x: i32,
        press_screen_y: i32,
        grab_offset_x: i32,
        grab_offset_y: i32,
        press_resolved: ResolvedChildControl,
        dragging: bool,
        latest_origin: Option<(i32, i32)>,
    },
}

/// Orchestrates Picture-in-Picture Interact input forwarding, `SmartDrag` gesture classification,
/// per-target focused child tracking, and the cursor-following [`MagnifierOverlay`].
#[derive(Default)]
pub struct PipInteractController {
    magnifier: MagnifierOverlay,
    focused_leaf_by_target: HashMap<HwndId, HwndId>,
    active_left_gestures: HashMap<HwndId, ActiveLeftGesture>,
}

impl PipInteractController {
    /// Creates an idle [`PipInteractController`] with no active magnifier window or drag state.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Synchronizes `WDA_EXCLUDEFROMCAPTURE` / `WDA_NONE` on the magnifier window if created.
    pub fn set_exclude_from_capture(&mut self, exclude: bool) {
        if let Some(ref mut win) = self.magnifier.window {
            let _ = win.set_exclude_from_capture(exclude);
        }
    }

    /// Queries live `GetCursorPos` and processes queued Interact input events and magnifier rendering.
    pub fn tick(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        config: &AppConfig,
        pip: &mut PipManager,
    ) -> Win32Result<()> {
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt) }.map_err(|source| Win32Error::WinApi {
            context: "GetCursorPos(PipInteractController::tick)",
            source,
        })?;
        self.tick_with_cursor(d2d, now_ms, (pt.x, pt.y), config, pip)
    }

    /// Deterministic cursor-driven tick forwarding mapped clicks, wheel, keyboard, `SmartDrag`
    /// gestures, and updating the cursor-following [`MagnifierOverlay`].
    pub fn tick_with_cursor(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        config: &AppConfig,
        pip: &mut PipManager,
    ) -> Win32Result<()> {
        let active_targets = pip.active_target_hwnds();
        let active_set: HashSet<HwndId> = active_targets.iter().copied().collect();

        // Prune state for sessions that exited PiP or whose target windows were destroyed.
        self.focused_leaf_by_target
            .retain(|target, _| active_set.contains(target) && is_valid_window(*target));
        self.active_left_gestures
            .retain(|target, _| active_set.contains(target) && is_valid_window(*target));

        let mut left_pip_this_tick: HashSet<HwndId> = HashSet::new();

        for &target_hwnd in &active_targets {
            if !is_valid_window(target_hwnd) {
                self.on_target_destroyed(target_hwnd);
                continue;
            }

            let Some(snap) = pip.pip_session_snapshot(target_hwnd) else {
                self.active_left_gestures.remove(&target_hwnd);
                continue;
            };

            if !snap.interact_enabled || snap.minimized_to_anchor || snap.pip_click_through {
                self.active_left_gestures.remove(&target_hwnd);
                let _ = pip.drain_interact_events(target_hwnd);
                continue;
            }

            let events = pip.drain_interact_events(target_hwnd);
            if events.is_empty() {
                continue;
            }

            let Ok(target_raw_rect) = get_window_rect_raw(target_hwnd) else {
                continue;
            };
            let crop_px = compute_crop_pixel_rect(
                target_raw_rect.width().max(1),
                target_raw_rect.height().max(1),
                snap.crop_rect.clone(),
            );
            let batch_rect = snap.displayed_rect;
            let pip_size = (batch_rect.width().max(1), batch_rect.height().max(1));
            let dpi = get_dpi_for_hwnd(snap.pip_hwnd);
            let drag_threshold_px = scale_dip_to_px_f32(PIP_DRAG_THRESHOLD_DIP, dpi);
            let drag_threshold_sq = drag_threshold_px * drag_threshold_px;

            let mut pending_pip_move: Option<(i32, i32)> = None;
            let mut saw_leave_without_subsequent_move = false;

            for ev in events {
                match ev {
                    PipHostInputEvent::MouseLeave => {
                        saw_leave_without_subsequent_move = true;
                    }
                    PipHostInputEvent::CaptureLost => {
                        self.active_left_gestures.remove(&target_hwnd);
                    }
                    PipHostInputEvent::MouseDown { button, x, y, .. } => {
                        saw_leave_without_subsequent_move = false;
                        let mapped =
                            inverse_map_pip_to_source((x, y), pip_size, crop_px, target_raw_rect);
                        let Ok(resolved) = resolve_deepest_child_control(
                            target_hwnd,
                            (mapped.target_screen_x, mapped.target_screen_y),
                        ) else {
                            continue;
                        };

                        match button {
                            OverlayMouseButton::Left => {
                                let classification = if config.pip.smart_drag_enabled {
                                    classify_smart_drag_target(
                                        target_hwnd,
                                        resolved.leaf_hwnd,
                                        (mapped.target_screen_x, mapped.target_screen_y),
                                    )
                                } else {
                                    SmartDragClassification::TextSelection
                                };

                                match classification {
                                    SmartDragClassification::TextSelection => {
                                        self.focused_leaf_by_target
                                            .insert(target_hwnd, resolved.leaf_hwnd);
                                        let leaf_class = get_window_class_name(resolved.leaf_hwnd);
                                        let is_button = leaf_class.eq_ignore_ascii_case("Button");
                                        let is_win32_edit = leaf_class.eq_ignore_ascii_case("Edit");

                                        let mut edit_anchor_char = None;
                                        if !is_button && is_valid_window(resolved.leaf_hwnd) {
                                            let raw_leaf = hwnd_from_id(resolved.leaf_hwnd);
                                            let lp = pack_client_lparam(
                                                resolved.leaf_client_x,
                                                resolved.leaf_client_y,
                                            );
                                            let _ = unsafe {
                                                PostMessageW(
                                                    raw_leaf,
                                                    WM_LBUTTONDOWN,
                                                    WPARAM(MK_LBUTTON_FLAG),
                                                    lp,
                                                )
                                            };
                                            if is_win32_edit {
                                                if let Some(anchor) = query_win32_edit_char_index(
                                                    raw_leaf,
                                                    resolved.leaf_client_x,
                                                    resolved.leaf_client_y,
                                                ) {
                                                    edit_anchor_char = Some(anchor);
                                                    let _ = unsafe {
                                                        PostMessageW(
                                                            raw_leaf,
                                                            EM_SETSEL_MSG,
                                                            WPARAM(anchor),
                                                            LPARAM(anchor as isize),
                                                        )
                                                    };
                                                }
                                            }
                                        }

                                        self.active_left_gestures.insert(
                                            target_hwnd,
                                            ActiveLeftGesture::TargetTextOrControlDrag {
                                                leaf_hwnd: resolved.leaf_hwnd,
                                                is_button,
                                                is_win32_edit,
                                                edit_anchor_char,
                                            },
                                        );
                                    }
                                    SmartDragClassification::WindowMoveOrClick => {
                                        let screen_x = batch_rect.left.saturating_add(x);
                                        let screen_y = batch_rect.top.saturating_add(y);
                                        self.active_left_gestures.insert(
                                            target_hwnd,
                                            ActiveLeftGesture::SmartWindowMoveOrClick {
                                                press_screen_x: screen_x,
                                                press_screen_y: screen_y,
                                                grab_offset_x: x,
                                                grab_offset_y: y,
                                                press_resolved: resolved,
                                                dragging: false,
                                                latest_origin: None,
                                            },
                                        );
                                    }
                                }
                            }
                            OverlayMouseButton::Right => {
                                self.focused_leaf_by_target
                                    .insert(target_hwnd, resolved.leaf_hwnd);
                                if is_valid_window(resolved.leaf_hwnd) {
                                    let lp = pack_client_lparam(
                                        resolved.leaf_client_x,
                                        resolved.leaf_client_y,
                                    );
                                    let _ = unsafe {
                                        PostMessageW(
                                            hwnd_from_id(resolved.leaf_hwnd),
                                            WM_RBUTTONDOWN,
                                            WPARAM(MK_RBUTTON_FLAG),
                                            lp,
                                        )
                                    };
                                }
                            }
                            OverlayMouseButton::Middle => {
                                self.focused_leaf_by_target
                                    .insert(target_hwnd, resolved.leaf_hwnd);
                                if is_valid_window(resolved.leaf_hwnd) {
                                    let lp = pack_client_lparam(
                                        resolved.leaf_client_x,
                                        resolved.leaf_client_y,
                                    );
                                    let _ = unsafe {
                                        PostMessageW(
                                            hwnd_from_id(resolved.leaf_hwnd),
                                            WM_MBUTTONDOWN,
                                            WPARAM(MK_MBUTTON_FLAG),
                                            lp,
                                        )
                                    };
                                }
                            }
                        }
                    }
                    PipHostInputEvent::MouseMove { x, y, .. } => {
                        saw_leave_without_subsequent_move = false;
                        if let Some(gesture) = self.active_left_gestures.get_mut(&target_hwnd) {
                            match gesture {
                                ActiveLeftGesture::TargetTextOrControlDrag {
                                    leaf_hwnd,
                                    is_button,
                                    is_win32_edit,
                                    edit_anchor_char,
                                } => {
                                    if !*is_button && is_valid_window(*leaf_hwnd) {
                                        let mapped = inverse_map_pip_to_source(
                                            (x, y),
                                            pip_size,
                                            crop_px,
                                            target_raw_rect,
                                        );
                                        let raw_leaf = hwnd_from_id(*leaf_hwnd);
                                        if let Some((lx, ly)) = screen_to_client_xy(
                                            raw_leaf,
                                            (mapped.target_screen_x, mapped.target_screen_y),
                                        ) {
                                            let lp = pack_client_lparam(lx, ly);
                                            let _ = unsafe {
                                                PostMessageW(
                                                    raw_leaf,
                                                    WM_MOUSEMOVE,
                                                    WPARAM(MK_LBUTTON_FLAG),
                                                    lp,
                                                )
                                            };
                                            if *is_win32_edit {
                                                if let (Some(anchor), Some(cur_idx)) = (
                                                    *edit_anchor_char,
                                                    query_win32_edit_char_index(raw_leaf, lx, ly),
                                                ) {
                                                    let sel_lo = anchor.min(cur_idx);
                                                    let sel_hi = anchor.max(cur_idx);
                                                    let _ = unsafe {
                                                        PostMessageW(
                                                            raw_leaf,
                                                            EM_SETSEL_MSG,
                                                            WPARAM(sel_lo),
                                                            LPARAM(sel_hi as isize),
                                                        )
                                                    };
                                                }
                                            }
                                        }
                                    }
                                }
                                ActiveLeftGesture::SmartWindowMoveOrClick {
                                    press_screen_x,
                                    press_screen_y,
                                    grab_offset_x,
                                    grab_offset_y,
                                    dragging,
                                    latest_origin,
                                    ..
                                } => {
                                    let screen_x = batch_rect.left.saturating_add(x);
                                    let screen_y = batch_rect.top.saturating_add(y);
                                    let dx = screen_x.saturating_sub(*press_screen_x) as f32;
                                    let dy = screen_y.saturating_sub(*press_screen_y) as f32;
                                    if *dragging || (dx * dx + dy * dy) >= drag_threshold_sq {
                                        *dragging = true;
                                        let origin = (
                                            screen_x.saturating_sub(*grab_offset_x),
                                            screen_y.saturating_sub(*grab_offset_y),
                                        );
                                        *latest_origin = Some(origin);
                                        pending_pip_move = Some(origin);
                                    }
                                }
                            }
                        }
                    }
                    PipHostInputEvent::MouseUp { button, x, y, .. } => {
                        saw_leave_without_subsequent_move = false;
                        match button {
                            OverlayMouseButton::Left => {
                                if let Some(gesture) =
                                    self.active_left_gestures.remove(&target_hwnd)
                                {
                                    match gesture {
                                        ActiveLeftGesture::TargetTextOrControlDrag {
                                            leaf_hwnd,
                                            is_button,
                                            is_win32_edit,
                                            edit_anchor_char,
                                        } => {
                                            if is_valid_window(leaf_hwnd) {
                                                let raw_leaf = hwnd_from_id(leaf_hwnd);
                                                if is_button {
                                                    let _ = unsafe {
                                                        PostMessageW(
                                                            raw_leaf,
                                                            BM_CLICK_MSG,
                                                            WPARAM(0),
                                                            LPARAM(0),
                                                        )
                                                    };
                                                } else {
                                                    let mapped = inverse_map_pip_to_source(
                                                        (x, y),
                                                        pip_size,
                                                        crop_px,
                                                        target_raw_rect,
                                                    );
                                                    if let Some((lx, ly)) = screen_to_client_xy(
                                                        raw_leaf,
                                                        (
                                                            mapped.target_screen_x,
                                                            mapped.target_screen_y,
                                                        ),
                                                    ) {
                                                        let lp = pack_client_lparam(lx, ly);
                                                        let _ = unsafe {
                                                            PostMessageW(
                                                                raw_leaf,
                                                                WM_LBUTTONUP,
                                                                WPARAM(0),
                                                                lp,
                                                            )
                                                        };
                                                        if is_win32_edit {
                                                            if let (Some(anchor), Some(end_idx)) = (
                                                                edit_anchor_char,
                                                                query_win32_edit_char_index(
                                                                    raw_leaf, lx, ly,
                                                                ),
                                                            ) {
                                                                let sel_lo = anchor.min(end_idx);
                                                                let sel_hi = anchor.max(end_idx);
                                                                let _ = unsafe {
                                                                    PostMessageW(
                                                                        raw_leaf,
                                                                        EM_SETSEL_MSG,
                                                                        WPARAM(sel_lo),
                                                                        LPARAM(sel_hi as isize),
                                                                    )
                                                                };
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        ActiveLeftGesture::SmartWindowMoveOrClick {
                                            press_screen_x,
                                            press_screen_y,
                                            grab_offset_x,
                                            grab_offset_y,
                                            press_resolved,
                                            dragging,
                                            latest_origin,
                                        } => {
                                            let screen_x = batch_rect.left.saturating_add(x);
                                            let screen_y = batch_rect.top.saturating_add(y);
                                            let dx = screen_x.saturating_sub(press_screen_x) as f32;
                                            let dy = screen_y.saturating_sub(press_screen_y) as f32;
                                            if dragging || (dx * dx + dy * dy) >= drag_threshold_sq
                                            {
                                                let final_origin = latest_origin.unwrap_or((
                                                    screen_x.saturating_sub(grab_offset_x),
                                                    screen_y.saturating_sub(grab_offset_y),
                                                ));
                                                pending_pip_move = Some(final_origin);
                                            } else {
                                                self.deliver_left_click(
                                                    target_hwnd,
                                                    press_resolved,
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                            OverlayMouseButton::Right => {
                                let mapped = inverse_map_pip_to_source(
                                    (x, y),
                                    pip_size,
                                    crop_px,
                                    target_raw_rect,
                                );
                                if let Ok(resolved) = resolve_deepest_child_control(
                                    target_hwnd,
                                    (mapped.target_screen_x, mapped.target_screen_y),
                                ) {
                                    if is_valid_window(resolved.leaf_hwnd) {
                                        let lp = pack_client_lparam(
                                            resolved.leaf_client_x,
                                            resolved.leaf_client_y,
                                        );
                                        let _ = unsafe {
                                            PostMessageW(
                                                hwnd_from_id(resolved.leaf_hwnd),
                                                WM_RBUTTONUP,
                                                WPARAM(0),
                                                lp,
                                            )
                                        };
                                    }
                                }
                            }
                            OverlayMouseButton::Middle => {
                                let mapped = inverse_map_pip_to_source(
                                    (x, y),
                                    pip_size,
                                    crop_px,
                                    target_raw_rect,
                                );
                                if let Ok(resolved) = resolve_deepest_child_control(
                                    target_hwnd,
                                    (mapped.target_screen_x, mapped.target_screen_y),
                                ) {
                                    if is_valid_window(resolved.leaf_hwnd) {
                                        let lp = pack_client_lparam(
                                            resolved.leaf_client_x,
                                            resolved.leaf_client_y,
                                        );
                                        let _ = unsafe {
                                            PostMessageW(
                                                hwnd_from_id(resolved.leaf_hwnd),
                                                WM_MBUTTONUP,
                                                WPARAM(0),
                                                lp,
                                            )
                                        };
                                    }
                                }
                            }
                        }
                    }
                    PipHostInputEvent::MouseWheel {
                        delta,
                        key_flags,
                        x_screen,
                        y_screen,
                    } => {
                        let pip_cx = x_screen.saturating_sub(batch_rect.left);
                        let pip_cy = y_screen.saturating_sub(batch_rect.top);
                        let mapped = inverse_map_pip_to_source(
                            (pip_cx, pip_cy),
                            pip_size,
                            crop_px,
                            target_raw_rect,
                        );
                        if let Ok(resolved) = resolve_deepest_child_control(
                            target_hwnd,
                            (mapped.target_screen_x, mapped.target_screen_y),
                        ) {
                            if is_valid_window(resolved.leaf_hwnd) {
                                let wp = WPARAM(
                                    (((delta as u16) as usize) << 16) | (key_flags as usize),
                                );
                                let lp = pack_client_lparam(
                                    mapped.target_screen_x,
                                    mapped.target_screen_y,
                                );
                                let _ = unsafe {
                                    PostMessageW(
                                        hwnd_from_id(resolved.leaf_hwnd),
                                        WM_MOUSEWHEEL,
                                        wp,
                                        lp,
                                    )
                                };
                            }
                        }
                    }
                    PipHostInputEvent::Char {
                        ch_utf16,
                        repeat_and_flags,
                    } => {
                        let dest = self.effective_focused_leaf(target_hwnd);
                        if is_valid_window(dest) {
                            let lp = if repeat_and_flags == 0 {
                                LPARAM(1)
                            } else {
                                LPARAM(repeat_and_flags)
                            };
                            let _ = unsafe {
                                PostMessageW(
                                    hwnd_from_id(dest),
                                    WM_CHAR,
                                    WPARAM(ch_utf16 as usize),
                                    lp,
                                )
                            };
                        }
                    }
                    PipHostInputEvent::KeyDown { vk, scan_and_flags } => {
                        let dest = self.effective_focused_leaf(target_hwnd);
                        if is_valid_window(dest) {
                            let _ = unsafe {
                                PostMessageW(
                                    hwnd_from_id(dest),
                                    WM_KEYDOWN,
                                    WPARAM(vk as usize),
                                    LPARAM(scan_and_flags),
                                )
                            };
                        }
                    }
                    PipHostInputEvent::KeyUp { vk, scan_and_flags } => {
                        let dest = self.effective_focused_leaf(target_hwnd);
                        if is_valid_window(dest) {
                            let _ = unsafe {
                                PostMessageW(
                                    hwnd_from_id(dest),
                                    WM_KEYUP,
                                    WPARAM(vk as usize),
                                    LPARAM(scan_and_flags),
                                )
                            };
                        }
                    }
                }
            }

            if saw_leave_without_subsequent_move {
                left_pip_this_tick.insert(target_hwnd);
            }

            if let Some((next_x, next_y)) = pending_pip_move {
                pip.set_pip_window_position(target_hwnd, next_x, next_y)?;
            }
        }

        // Update cursor-following MagnifierOverlay state.
        if !config.pip.magnifier_enabled {
            self.magnifier.hide();
            return Ok(());
        }

        let hovered_session = active_targets
            .iter()
            .filter(|&&t| !left_pip_this_tick.contains(&t) && is_valid_window(t))
            .filter_map(|&t| pip.pip_session_snapshot(t))
            .find(|snap| {
                snap.interact_enabled
                    && !snap.minimized_to_anchor
                    && !snap.pip_click_through
                    && snap
                        .displayed_rect
                        .contains_point(cursor_screen.0, cursor_screen.1)
            });

        if let Some(ref snap) = hovered_session {
            self.magnifier
                .update_and_present(d2d, now_ms, cursor_screen, config, snap)?;
        } else {
            self.magnifier.hide();
        }

        Ok(())
    }

    /// Posts UTF-16 `WM_CHAR` messages for `text` to the last clicked child control of `target_hwnd`
    /// (or `target_hwnd` itself when no child has been clicked yet).
    pub fn forward_text_to_pip(&mut self, target_hwnd: HwndId, text: &str) -> Win32Result<usize> {
        if !is_valid_window(target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        let dest = self.effective_focused_leaf(target_hwnd);
        if !is_valid_window(dest) {
            return Err(Win32Error::InvalidWindow(dest));
        }

        let raw_dest = hwnd_from_id(dest);
        let mut posted = 0_usize;
        for unit in text.encode_utf16() {
            unsafe { PostMessageW(raw_dest, WM_CHAR, WPARAM(unit as usize), LPARAM(1)) }.map_err(
                |source| Win32Error::WinApi {
                    context: "PostMessageW(WM_CHAR)",
                    source,
                },
            )?;
            posted += 1;
        }

        trace!(
            module = MODULE_NAME,
            action = "forward_text_to_pip",
            target_hwnd = target_hwnd.as_i64(),
            dest_hwnd = dest.as_i64(),
            utf16_units = posted,
            "Forwarded UTF-16 text stream into PiP focused control"
        );
        Ok(posted)
    }

    /// Returns the last clicked leaf control tracked for keyboard forwarding on `target_hwnd`.
    #[must_use]
    pub fn focused_leaf_hwnd(&self, target_hwnd: HwndId) -> Option<HwndId> {
        self.focused_leaf_by_target
            .get(&target_hwnd)
            .copied()
            .filter(|&id| is_valid_window(id))
    }

    /// Returns the owned `LumaPane.PipMagnifier` window handle if allocated.
    #[must_use]
    pub fn magnifier_hwnd(&self) -> Option<HwndId> {
        self.magnifier.hwnd()
    }

    /// Returns `true` when the cursor-following `MagnifierOverlay` is currently visible on screen.
    #[must_use]
    pub fn is_magnifier_visible(&self) -> bool {
        self.magnifier.is_visible()
    }

    /// Returns the current screen-space rectangle of the visible `MagnifierOverlay`.
    #[must_use]
    pub fn magnifier_screen_rect(&self) -> Option<RectI32> {
        self.magnifier.screen_rect()
    }

    /// Purges focus, drag, and cached source bitmap state when `target_hwnd` is destroyed.
    pub fn on_target_destroyed(&mut self, target_hwnd: HwndId) {
        self.focused_leaf_by_target.remove(&target_hwnd);
        self.active_left_gestures.remove(&target_hwnd);
        self.magnifier.invalidate_target(target_hwnd);
        debug!(
            module = MODULE_NAME,
            action = "on_target_destroyed",
            target_hwnd = target_hwnd.as_i64(),
            "Purged PiP interact focus, drag, and magnifier cache for destroyed target"
        );
    }

    /// Destroys the `MagnifierOverlay` window and clears all cached DIBs and per-target state.
    pub fn shutdown_all(&mut self) {
        self.focused_leaf_by_target.clear();
        self.active_left_gestures.clear();
        self.magnifier.shutdown();
    }

    fn effective_focused_leaf(&self, target_hwnd: HwndId) -> HwndId {
        self.focused_leaf_hwnd(target_hwnd).unwrap_or(target_hwnd)
    }

    fn deliver_left_click(&mut self, target_hwnd: HwndId, resolved: ResolvedChildControl) {
        self.focused_leaf_by_target
            .insert(target_hwnd, resolved.leaf_hwnd);
        if !is_valid_window(resolved.leaf_hwnd) {
            return;
        }

        let raw_leaf = hwnd_from_id(resolved.leaf_hwnd);
        let class_name = get_window_class_name(resolved.leaf_hwnd);

        if class_name.eq_ignore_ascii_case("Button") {
            let _ = unsafe { PostMessageW(raw_leaf, BM_CLICK_MSG, WPARAM(0), LPARAM(0)) };
            return;
        }

        let lp = pack_client_lparam(resolved.leaf_client_x, resolved.leaf_client_y);
        if is_edit_like_class(&class_name) {
            let _ = unsafe { PostMessageW(raw_leaf, WM_LBUTTONDOWN, WPARAM(MK_LBUTTON_FLAG), lp) };
            let _ = unsafe { PostMessageW(raw_leaf, WM_LBUTTONUP, WPARAM(0), lp) };
            if class_name.eq_ignore_ascii_case("Edit") {
                if let Some(idx) = query_win32_edit_char_index(
                    raw_leaf,
                    resolved.leaf_client_x,
                    resolved.leaf_client_y,
                ) {
                    let _ = unsafe {
                        PostMessageW(raw_leaf, EM_SETSEL_MSG, WPARAM(idx), LPARAM(idx as isize))
                    };
                }
            }
            return;
        }

        let _ = unsafe { PostMessageW(raw_leaf, WM_MOUSEMOVE, WPARAM(0), lp) };
        let _ = unsafe { PostMessageW(raw_leaf, WM_LBUTTONDOWN, WPARAM(MK_LBUTTON_FLAG), lp) };
        let _ = unsafe { PostMessageW(raw_leaf, WM_LBUTTONUP, WPARAM(0), lp) };
    }
}

fn screen_to_client_xy(hwnd: HWND, screen_pt: (i32, i32)) -> Option<(i32, i32)> {
    let mut pt = POINT {
        x: screen_pt.0,
        y: screen_pt.1,
    };
    if unsafe { ScreenToClient(hwnd, &mut pt).as_bool() } {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

fn query_win32_edit_char_index(raw_edit: HWND, client_x: i32, client_y: i32) -> Option<usize> {
    let mut client_rc = RECT::default();
    let (qx, qy) = if unsafe { GetClientRect(raw_edit, &mut client_rc) }.is_ok() {
        let max_x = client_rc
            .right
            .saturating_sub(client_rc.left)
            .saturating_sub(1)
            .max(0);
        let max_y = client_rc
            .bottom
            .saturating_sub(client_rc.top)
            .saturating_sub(1)
            .max(0);
        (client_x.clamp(0, max_x), client_y.clamp(0, max_y))
    } else {
        (client_x.max(0), client_y.max(0))
    };

    let mut raw_res: usize = 0;
    let send_ok = unsafe {
        SendMessageTimeoutW(
            raw_edit,
            EM_CHARFROMPOS_MSG,
            WPARAM(0),
            pack_client_lparam(qx, qy),
            SMTO_ABORTIFHUNG,
            EDIT_MSG_TIMEOUT_MS,
            Some(&raw mut raw_res),
        )
    };
    if send_ok.0 == 0 {
        return None;
    }

    let low_word = raw_res & 0xFFFF;
    if low_word != 0xFFFF {
        return Some(low_word);
    }

    // Fallback when EM_CHARFROMPOS reports 0xFFFF outside formatting bounds.
    if client_x <= 0 {
        return Some(0);
    }
    let mut text_len: usize = 0;
    let len_ok = unsafe {
        SendMessageTimeoutW(
            raw_edit,
            WM_GETTEXTLENGTH,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            EDIT_MSG_TIMEOUT_MS,
            Some(&raw mut text_len),
        )
    };
    if len_ok.0 != 0 {
        Some(text_len)
    } else {
        Some(0)
    }
}

fn capture_source_into_dib(target_hwnd: HwndId, dib: &mut PremultipliedDibSurface) {
    dib.clear_zero();
    let raw_hwnd = hwnd_from_id(target_hwnd);
    let ok_full = unsafe { PrintWindow(raw_hwnd, dib.hdc(), PW_RENDERFULLCONTENT_FLAG).as_bool() };
    if !ok_full {
        let _ = unsafe { PrintWindow(raw_hwnd, dib.hdc(), PW_DEFAULT_FLAG) };
    }
    unsafe {
        let _ = GdiFlush();
    }
}

fn extract_opaque_neighborhood_bgra(
    source_dib: &PremultipliedDibSurface,
    center_offset: (i32, i32),
    sample_size: (u32, u32),
    out_bgra: &mut Vec<u8>,
) {
    let sample_w = sample_size.0.max(1) as usize;
    let sample_h = sample_size.1.max(1) as usize;
    let total_bytes = sample_w.saturating_mul(sample_h).saturating_mul(4);
    out_bgra.resize(total_bytes, 0);

    let src_sz = source_dib.size();
    let src_w = src_sz.width as i32;
    let src_h = src_sz.height as i32;
    let src_stride = source_dib.stride_bytes();
    let src_bytes = source_dib.as_bytes();

    let start_x = center_offset.0.saturating_sub((sample_w as i32) / 2);
    let start_y = center_offset.1.saturating_sub((sample_h as i32) / 2);

    for dy in 0..sample_h {
        let sy = start_y.saturating_add(dy as i32);
        let dst_row = dy.saturating_mul(sample_w).saturating_mul(4);

        for dx in 0..sample_w {
            let sx = start_x.saturating_add(dx as i32);
            let dst_off = dst_row.saturating_add(dx.saturating_mul(4));
            let Some(dst_px) = out_bgra.get_mut(dst_off..dst_off.saturating_add(4)) else {
                continue;
            };

            if sx >= 0 && sx < src_w && sy >= 0 && sy < src_h {
                let src_off = (sy as usize)
                    .saturating_mul(src_stride)
                    .saturating_add((sx as usize).saturating_mul(4));
                if let Some(src_px) = src_bytes.get(src_off..src_off.saturating_add(4)) {
                    // GDI PrintWindow writes RGB with alpha=0; forcing alpha=255 yields valid premultiplied BGRA.
                    dst_px.copy_from_slice(&[src_px[0], src_px[1], src_px[2], 0xFF]);
                    continue;
                }
            }

            dst_px.copy_from_slice(&BACKDROP_BGRA);
        }
    }
}

fn create_solid_brush(
    rt: &ID2D1DCRenderTarget,
    color: D2D1_COLOR_F,
) -> Win32Result<ID2D1SolidColorBrush> {
    unsafe { rt.CreateSolidColorBrush(&color, None) }.map_err(|source| Win32Error::WinApi {
        context: "ID2D1RenderTarget::CreateSolidColorBrush",
        source,
    })
}

fn draw_magnifier_lens(
    rt: &ID2D1DCRenderTarget,
    canvas_size: PixelSize,
    dpi: u32,
    sample_bgra: &[u8],
    sample_dims: (u32, u32),
    zoom_label: &str,
    badge_format: &IDWriteTextFormat,
) -> Win32Result<()> {
    unsafe {
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }

    let w_f = canvas_size.width as f32;
    let h_f = canvas_size.height as f32;
    let inset = scale_dip_to_px_f32(2.5, dpi).clamp(2.0, 6.0);
    let lens_rect = D2D_RECT_F {
        left: inset,
        top: inset,
        right: (w_f - inset).max(inset + 4.0),
        bottom: (h_f - inset).max(inset + 4.0),
    };
    let lens_w = (lens_rect.right - lens_rect.left).max(1.0);
    let lens_h = (lens_rect.bottom - lens_rect.top).max(1.0);
    let corner_r = scale_dip_to_px_f32(20.0, dpi)
        .min(lens_w * 0.5)
        .min(lens_h * 0.5)
        .max(8.0);
    let lens_rr = D2D1_ROUNDED_RECT {
        rect: lens_rect,
        radiusX: corner_r,
        radiusY: corner_r,
    };

    // 1. Ambient outer shadow & dark backdrop shell.
    let shadow_brush = create_solid_brush(rt, d2d_color_rgba(0, 0, 0, 0.36))?;
    let backdrop_brush = create_solid_brush(rt, d2d_color_rgba(17, 24, 39, 0.98))?;
    let shadow_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: (lens_rect.left - 1.0).max(0.0),
            top: (lens_rect.top - 0.5).max(0.0),
            right: (lens_rect.right + 1.0).min(w_f),
            bottom: (lens_rect.bottom + 1.5).min(h_f),
        },
        radiusX: corner_r + 1.0,
        radiusY: corner_r + 1.0,
    };
    unsafe {
        rt.FillRoundedRectangle(&shadow_rr, &shadow_brush);
        rt.FillRoundedRectangle(&lens_rr, &backdrop_brush);
    }

    // 2. Upload cropped 1:1 native neighborhood to ID2D1Bitmap and fill rounded lens via ID2D1BitmapBrush.
    let sw = sample_dims.0.max(1);
    let sh = sample_dims.1.max(1);
    let expected_bytes = (sw as usize).saturating_mul(sh as usize).saturating_mul(4);
    if sample_bgra.len() >= expected_bytes {
        let bmp_props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        if let Ok(bitmap) = unsafe {
            rt.CreateBitmap(
                D2D_SIZE_U {
                    width: sw,
                    height: sh,
                },
                Some(sample_bgra.as_ptr().cast::<c_void>()),
                sw.saturating_mul(4),
                &bmp_props,
            )
        } {
            let bbp = D2D1_BITMAP_BRUSH_PROPERTIES {
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            };
            let bp = D2D1_BRUSH_PROPERTIES {
                opacity: 1.0,
                transform: Matrix3x2 {
                    M11: lens_w / (sw as f32),
                    M12: 0.0,
                    M21: 0.0,
                    M22: lens_h / (sh as f32),
                    M31: lens_rect.left,
                    M32: lens_rect.top,
                },
            };
            if let Ok(bmp_brush) = unsafe { rt.CreateBitmapBrush(&bitmap, Some(&bbp), Some(&bp)) } {
                unsafe {
                    rt.FillRoundedRectangle(&lens_rr, &bmp_brush);
                }
            }
        }
    }

    // 3. Subtle center crosshair reticle leaving the exact center pixel unobstructed.
    let cx = (lens_rect.left + lens_rect.right) * 0.5;
    let cy = (lens_rect.top + lens_rect.bottom) * 0.5;
    let gap = scale_dip_to_px_f32(3.5, dpi).max(3.0);
    let arm = scale_dip_to_px_f32(10.0, dpi).max(8.0);
    let reticle_shadow = create_solid_brush(rt, d2d_color_rgba(15, 23, 42, 0.55))?;
    let reticle_fg = create_solid_brush(rt, d2d_color_rgba(96, 165, 250, 0.88))?;
    let stroke_thin = scale_dip_to_px_f32(1.0, dpi).max(1.0);

    for (brush, width) in [
        (&reticle_shadow, stroke_thin + 1.0),
        (&reticle_fg, stroke_thin),
    ] {
        unsafe {
            rt.DrawLine(
                D2D_POINT_2F { x: cx - arm, y: cy },
                D2D_POINT_2F { x: cx - gap, y: cy },
                brush,
                width,
                None,
            );
            rt.DrawLine(
                D2D_POINT_2F { x: cx + gap, y: cy },
                D2D_POINT_2F { x: cx + arm, y: cy },
                brush,
                width,
                None,
            );
            rt.DrawLine(
                D2D_POINT_2F { x: cx, y: cy - arm },
                D2D_POINT_2F { x: cx, y: cy - gap },
                brush,
                width,
                None,
            );
            rt.DrawLine(
                D2D_POINT_2F { x: cx, y: cy + gap },
                D2D_POINT_2F { x: cx, y: cy + arm },
                brush,
                width,
                None,
            );
        }
    }

    let center_ring = D2D1_ELLIPSE {
        point: D2D_POINT_2F { x: cx, y: cy },
        radiusX: gap,
        radiusY: gap,
    };
    unsafe {
        rt.DrawEllipse(&center_ring, &reticle_fg, stroke_thin, None);
    }

    // 4. Crisp dual-tone lens border ring.
    let outer_ring_brush = create_solid_brush(rt, d2d_color_rgba(59, 130, 246, 0.94))?;
    let inner_rim_brush = create_solid_brush(rt, d2d_color_rgba(255, 255, 255, 0.28))?;
    let ring_stroke = scale_dip_to_px_f32(1.75, dpi).max(1.5);
    let inner_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: lens_rect.left + ring_stroke,
            top: lens_rect.top + ring_stroke,
            right: (lens_rect.right - ring_stroke).max(lens_rect.left + 2.0),
            bottom: (lens_rect.bottom - ring_stroke).max(lens_rect.top + 2.0),
        },
        radiusX: (corner_r - ring_stroke).max(4.0),
        radiusY: (corner_r - ring_stroke).max(4.0),
    };
    unsafe {
        rt.DrawRoundedRectangle(&inner_rr, &inner_rim_brush, 1.0, None);
        rt.DrawRoundedRectangle(&lens_rr, &outer_ring_brush, ring_stroke, None);
    }

    // 5. Bottom-right zoom factor pill badge (e.g. "2.5×").
    let pad = scale_dip_to_px_f32(6.0, dpi).max(5.0);
    let badge_w = scale_dip_to_px_f32(38.0, dpi).max(32.0);
    let badge_h = scale_dip_to_px_f32(18.0, dpi).max(15.0);
    let badge_rect = D2D_RECT_F {
        left: (lens_rect.right - pad - badge_w).max(lens_rect.left + 2.0),
        top: (lens_rect.bottom - pad - badge_h).max(lens_rect.top + 2.0),
        right: (lens_rect.right - pad).max(lens_rect.left + 6.0),
        bottom: (lens_rect.bottom - pad).max(lens_rect.top + 6.0),
    };
    let badge_rr = D2D1_ROUNDED_RECT {
        rect: badge_rect,
        radiusX: badge_h * 0.5,
        radiusY: badge_h * 0.5,
    };
    let badge_fill = create_solid_brush(rt, d2d_color_rgba(15, 23, 42, 0.86))?;
    let badge_border = create_solid_brush(rt, d2d_color_rgba(96, 165, 250, 0.72))?;
    let badge_text = create_solid_brush(rt, d2d_color_rgba(248, 250, 252, 0.98))?;

    let _ = unsafe { badge_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) };
    let _ = unsafe { badge_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };
    let label_wide: Vec<u16> = zoom_label.encode_utf16().collect();

    unsafe {
        rt.FillRoundedRectangle(&badge_rr, &badge_fill);
        rt.DrawRoundedRectangle(&badge_rr, &badge_border, 1.0, None);
        rt.DrawText(
            &label_wide,
            badge_format,
            &badge_rect,
            &badge_text,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_map_handles_degenerate_zero_or_inverted_rects_without_panic() {
        let degenerate_crop = RectI32::new(50, 40, 10, 20);
        let mapped = inverse_map_pip_to_source(
            (100, 100),
            (0, -5),
            degenerate_crop,
            RectI32::new(-1000, -2000, -900, -1900),
        );
        assert_eq!(mapped.source_raw_offset_x, 50);
        assert_eq!(mapped.source_raw_offset_y, 40);
        assert_eq!(mapped.target_screen_x, -950);
        assert_eq!(mapped.target_screen_y, -1960);
    }

    #[test]
    fn magnifier_rect_never_covers_cursor_even_in_tiny_work_area() {
        let tiny_work = RectI32::new(0, 0, 120, 120);
        for &(cx, cy) in &[(10, 10), (60, 60), (110, 110)] {
            let rc = compute_magnifier_screen_rect((cx, cy), 180, 96, tiny_work);
            assert!(!rc.contains_point(cx, cy));
        }
    }
}
