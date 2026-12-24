//! High-FPS hardware Picture-in-Picture (`LumaPane.PipHost`) and top mini-control bar
//! (`LumaPane.PipMiniBar`) subsystem.
//!
//! Combines zero-copy `DwmRegisterThumbnail` hardware live composition (with normalized `rcSource`
//! region cropping), `PrintWindow` static freeze-frame snapshots, non-`SW_HIDE` original window
//! keep-alive hiding delegated strictly to [`lumapane_win32::WindowStateRegistry`], 4-corner
//! aspect-ratio-locked resizing, non-interact hover temporary zoom, Direct2D vector mini-controls,
//! per-PiP independent ghost opacity / click-through rescue, and desktop batch macros.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::mem::size_of;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

use lumapane_core::{
    AppConfig, CompiledAppRules, HwndId, NormalizedCropRect, RectI32, ToolbarTheme,
    WindowMatchTarget,
};
use lumapane_win32::{
    enumerate_visible_top_level_windows, get_dpi_for_hwnd, get_extended_frame_bounds,
    get_monitor_bounds_for_hwnd, get_virtual_screen_bounds, get_window_class_name,
    get_window_process_info, get_window_rect_raw, get_window_title, hwnd_from_id, id_from_hwnd,
    is_shell_or_system_blacklisted_class, is_valid_window, is_window_cloaked, is_window_minimized,
    is_window_visible, is_windows_11_or_newer, scale_dip_to_px, scale_dip_to_px_f32, Win32Error,
    Win32Result, WindowStateRegistry, BASE_DPI,
};
use tracing::{debug, info, warn};
use windows::core::{Error as WinError, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, SetLastError, BOOL, COLORREF, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND,
    LPARAM, LRESULT, POINT, RECT, WIN32_ERROR, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmSetWindowAttribute,
    DwmUnregisterThumbnail, DwmUpdateThumbnailProperties, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
    DWM_TNP_RECTSOURCE, DWM_TNP_VISIBLE, DWM_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, GdiFlush, InvalidateRect,
    SetBrushOrgEx, SetStretchBltMode, StretchBlt, UpdateWindow, HALFTONE, HBRUSH, HDC, HGDIOBJ,
    PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos,
    GetForegroundWindow, GetWindowLongPtrW, GetWindowThreadProcessId, LoadCursorW, RegisterClassW,
    SetCursor, SetForegroundWindow, SetLayeredWindowAttributes, SetWindowDisplayAffinity,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, HTCLIENT, HWND_TOP, HWND_TOPMOST,
    IDC_ARROW, IDC_SIZENESW, IDC_SIZENWSE, LWA_ALPHA, MA_ACTIVATE, MA_NOACTIVATE, SWP_FRAMECHANGED,
    SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SW_RESTORE, WDA_EXCLUDEFROMCAPTURE, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_ERASEBKGND,
    WM_IME_CHAR, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCACTIVATE, WM_NCDESTROY,
    WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::anchors::AnchorOverlayManager;
use crate::d2d::{d2d_color_rgba, D2dContext, PixelSize, PremultipliedDibSurface};
use crate::layered_hwnd::{
    LayeredInputEvent, LayeredSurfaceWindow, LayeredWindowOptions, OverlayMouseButton,
    MAX_INPUT_QUEUE_CAPACITY,
};

const MODULE_NAME: &str = "overlay::pip";

/// Win32 window class name registered for hardware Picture-in-Picture host windows.
pub const PIP_HOST_CLASS_NAME: &str = "LumaPane.PipHost";

/// Win32 window class suffix registered for the top Picture-in-Picture mini-control bar.
pub const PIP_MINIBAR_CLASS_SUFFIX: &str = "PipMiniBar";

/// Hit-test size (`14.0` DIP) at each of the four corners of [`PipHostWindow`] for aspect-locked resizing.
pub const PIP_CORNER_HIT_SIZE_DIP: f32 = 14.0;

/// Movement threshold (`5.0` DIP) distinguishing non-interact click-to-restore from window drag.
pub const PIP_DRAG_THRESHOLD_DIP: f32 = 5.0;

/// Minimum resized PiP window width (`140.0` DIP).
pub const PIP_MIN_WIDTH_DIP: f32 = 140.0;

/// Minimum default spawned PiP window width (`220.0` DIP).
pub const PIP_DEFAULT_MIN_WIDTH_DIP: f32 = 220.0;

/// Maximum default spawned PiP window width (`520.0` DIP).
pub const PIP_DEFAULT_MAX_WIDTH_DIP: f32 = 520.0;

/// Top hover rescue strip height (`36.0` DIP) revealing `PipMiniBar` when a PiP window is click-through.
pub const PIP_RESCUE_TOP_ZONE_DIP: f32 = 36.0;

/// Independent semi-transparent PiP host alpha (`70%` of `255` = `179`).
pub const PIP_GHOST_ALPHA: u8 = 179;

const PIP_OPAQUE_ALPHA: u8 = 255;
const PIP_DEFAULT_WIDTH_RATIO: f32 = 0.36;
const PIP_WORK_AREA_MAX_WIDTH_RATIO: f32 = 0.90;
const PIP_WORK_AREA_MAX_HEIGHT_RATIO: f32 = 0.85;
const PIP_DOCK_MARGIN_DIP: f32 = 20.0;
const PIP_CASCADE_STEP_DIP: f32 = 28.0;
const PIP_MINIBAR_TOP_INSET_DIP: f32 = 6.0;

/// `#111827` dark backdrop painted behind the live DWM thumbnail (`COLORREF` is `0x00BBGGRR`).
const PIP_BACKDROP_COLORREF: COLORREF = COLORREF(0x0027_1811);

const PW_RENDERFULLCONTENT_FLAG: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
const PW_DEFAULT_FLAG: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(0);

const PIP_MINIBAR_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: PIP_MINIBAR_CLASS_SUFFIX,
    click_through: false,
    topmost: true,
    exclude_from_capture: true,
};

/// Four-corner resize handle identifiers on a [`PipHostWindow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PipCorner {
    /// Top-left corner (anchors bottom-right corner).
    TopLeft,
    /// Top-right corner (anchors bottom-left corner).
    TopRight,
    /// Bottom-left corner (anchors top-right corner).
    BottomLeft,
    /// Bottom-right corner (anchors top-left corner).
    BottomRight,
}

/// Clickable buttons on the top Picture-in-Picture mini-control bar (`LumaPane.PipMiniBar`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PipMiniBarButton {
    /// Restores and activates the original full window and exits PiP.
    Restore,
    /// Toggles interactive input forwarding (`interact_enabled`).
    Interact,
    /// Requests region cropping (`PipCommand::StartCrop`).
    Crop,
    /// Toggles static `PrintWindow` freeze-frame mode (`frozen`).
    Freeze,
    /// Left-click toggles PiP independent `70% <-> 100%` alpha; right-click toggles PiP click-through.
    GhostOpacity,
    /// Closes this PiP window and restores the original window's saved placement.
    Close,
}

impl PipMiniBarButton {
    /// Canonical left-to-right button order on `LumaPane.PipMiniBar`.
    pub const ALL: [Self; 6] = [
        Self::Restore,
        Self::Interact,
        Self::Crop,
        Self::Freeze,
        Self::GhostOpacity,
        Self::Close,
    ];

    #[must_use]
    const fn index(self) -> usize {
        match self {
            Self::Restore => 0,
            Self::Interact => 1,
            Self::Crop => 2,
            Self::Freeze => 3,
            Self::GhostOpacity => 4,
            Self::Close => 5,
        }
    }
}

/// Command emitted by [`PipManager`] for higher-level overlay or kernel orchestration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PipCommand {
    /// User requested interactive region cropping on the given PiP target window.
    StartCrop(HwndId),
}

/// Signed mouse, wheel, and keyboard input events captured by [`PipHostWindow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipHostInputEvent {
    /// Pointer moved inside the PiP host client area.
    MouseMove {
        /// Signed client X physical pixel coordinate.
        x: i32,
        /// Signed client Y physical pixel coordinate.
        y: i32,
        /// Win32 modifier/button flags (`WPARAM`).
        key_flags: usize,
    },
    /// Pointer left the PiP host client area (`WM_MOUSELEAVE`).
    MouseLeave,
    /// Mouse button pressed at signed client coordinates.
    MouseDown {
        /// Pressed mouse button.
        button: OverlayMouseButton,
        /// Signed client X physical pixel coordinate.
        x: i32,
        /// Signed client Y physical pixel coordinate.
        y: i32,
        /// Win32 modifier/button flags (`WPARAM`).
        key_flags: usize,
    },
    /// Mouse button released at signed client coordinates.
    MouseUp {
        /// Released mouse button.
        button: OverlayMouseButton,
        /// Signed client X physical pixel coordinate.
        x: i32,
        /// Signed client Y physical pixel coordinate.
        y: i32,
        /// Win32 modifier/button flags (`WPARAM`).
        key_flags: usize,
    },
    /// Mouse wheel rotated over the PiP host window.
    MouseWheel {
        /// Signed wheel delta (multiples of `120`).
        delta: i16,
        /// Modifier/button flags (`LOWORD(wParam)`).
        key_flags: u16,
        /// Signed virtual-screen X physical pixel coordinate.
        x_screen: i32,
        /// Signed virtual-screen Y physical pixel coordinate.
        y_screen: i32,
    },
    /// UTF-16 character message (`WM_CHAR`).
    Char {
        /// UTF-16 code unit.
        ch_utf16: u16,
        /// Raw Win32 repeat/scan/flag payload (`LPARAM`).
        repeat_and_flags: isize,
    },
    /// Virtual-key press (`WM_KEYDOWN` / `WM_SYSKEYDOWN`).
    KeyDown {
        /// Virtual-key code (`LOWORD(wParam)`).
        vk: u16,
        /// Raw Win32 scan-code and key-state payload (`LPARAM`).
        scan_and_flags: isize,
    },
    /// Virtual-key release (`WM_KEYUP` / `WM_SYSKEYUP`).
    KeyUp {
        /// Virtual-key code (`LOWORD(wParam)`).
        vk: u16,
        /// Raw Win32 scan-code and key-state payload (`LPARAM`).
        scan_and_flags: isize,
    },
    /// Win32 mouse capture was lost (`WM_CAPTURECHANGED`).
    CaptureLost,
}

/// Diagnostic snapshot of a live (or anchor-minimized) Picture-in-Picture session.
#[derive(Debug, Clone, PartialEq)]
pub struct PipSessionSnapshot {
    /// External source window handle.
    pub target_hwnd: HwndId,
    /// Owned `LumaPane.PipHost` overlay window handle.
    pub pip_hwnd: HwndId,
    /// Owned `LumaPane.PipMiniBar` overlay window handle.
    pub minibar_hwnd: HwndId,
    /// Logical unzoomed PiP screen rectangle.
    pub base_rect: RectI32,
    /// Currently displayed PiP screen rectangle (equals `base_rect` unless hover-zoomed).
    pub displayed_rect: RectI32,
    /// Full source window dimensions `(width, height)` in physical pixels.
    pub source_size: (i32, i32),
    /// Active normalized crop rectangle, if cropped.
    pub crop_rect: Option<NormalizedCropRect>,
    /// Computed physical-pixel source crop rectangle (`rcSource`).
    pub crop_pixel_rect: RectI32,
    /// Locked width-to-height aspect ratio (`crop_width / crop_height`).
    pub aspect_ratio: f32,
    /// Whether interactive input-forwarding mode is active.
    pub interact_enabled: bool,
    /// Whether static `PrintWindow` freeze-frame mode is active.
    pub frozen: bool,
    /// Whether the original window is currently in non-`SW_HIDE` keep-alive hide via `WindowStateRegistry`.
    pub hide_original_active: bool,
    /// Whether non-interact hover temporary zoom is currently expanded.
    pub hover_zoomed: bool,
    /// Independent layered opacity of `PipHost` (`255` = 100%, `179` = 70%).
    pub pip_alpha: u8,
    /// Whether independent click-through (`WS_EX_TRANSPARENT`) is active on `PipHost`.
    pub pip_click_through: bool,
    /// Whether the top mini-control bar (`LumaPane.PipMiniBar`) is currently visible.
    pub minibar_visible: bool,
    /// Whether this PiP window is temporarily hidden into `AnchorOverlayManager` (`MinimizeAllPip`).
    pub minimized_to_anchor: bool,
}

/// Computes a validated physical-pixel source crop rectangle (`>= 1x1`) clamped within
/// `[0..source_w, 0..source_h]`.
#[must_use]
pub fn compute_crop_pixel_rect(
    source_w: i32,
    source_h: i32,
    crop_rect: Option<NormalizedCropRect>,
) -> RectI32 {
    let sw = source_w.max(1);
    let sh = source_h.max(1);

    let Some(crop) = crop_rect else {
        return RectI32::new(0, 0, sw, sh);
    };

    let nx = if crop.x.is_finite() {
        crop.x.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let ny = if crop.y.is_finite() {
        crop.y.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let nw = if crop.width.is_finite() && crop.width > 0.0 {
        crop.width.clamp(0.0, 1.0 - nx)
    } else {
        (1.0 - nx).max(0.0)
    };
    let nh = if crop.height.is_finite() && crop.height > 0.0 {
        crop.height.clamp(0.0, 1.0 - ny)
    } else {
        (1.0 - ny).max(0.0)
    };

    let sw_f = sw as f32;
    let sh_f = sh as f32;

    let left = ((nx * sw_f).round() as i32).clamp(0, sw - 1);
    let top = ((ny * sh_f).round() as i32).clamp(0, sh - 1);
    let right = (((nx + nw) * sw_f).round() as i32).clamp(left + 1, sw);
    let bottom = (((ny + nh) * sh_f).round() as i32).clamp(top + 1, sh);

    RectI32::new(left, top, right, bottom)
}

/// Hit-tests client coordinates `(client_x, client_y)` against the four `14dp x 14dp` corners
/// of a [`PipHostWindow`].
#[must_use]
pub fn hit_test_pip_corner(
    client_w: i32,
    client_h: i32,
    client_x: i32,
    client_y: i32,
    dpi: u32,
) -> Option<PipCorner> {
    if client_w <= 0
        || client_h <= 0
        || client_x < 0
        || client_y < 0
        || client_x >= client_w
        || client_y >= client_h
    {
        return None;
    }

    let zone = scale_dip_to_px(PIP_CORNER_HIT_SIZE_DIP, dpi)
        .max(4)
        .min((client_w / 3).max(4))
        .min((client_h / 3).max(4));

    let in_left = client_x < zone;
    let in_right = client_x >= client_w.saturating_sub(zone);
    let in_top = client_y < zone;
    let in_bottom = client_y >= client_h.saturating_sub(zone);

    match (in_left, in_right, in_top, in_bottom) {
        (true, _, true, _) => Some(PipCorner::TopLeft),
        (_, true, true, _) => Some(PipCorner::TopRight),
        (true, _, _, true) => Some(PipCorner::BottomLeft),
        (_, true, _, true) => Some(PipCorner::BottomRight),
        _ => None,
    }
}

/// Computes an aspect-ratio-locked rectangle when dragging `corner` to `(corner_screen_x, corner_screen_y)`
/// while keeping the opposite corner strictly anchored.
#[must_use]
pub fn compute_aspect_locked_corner_resize(
    start_rect: RectI32,
    corner: PipCorner,
    corner_screen_x: i32,
    corner_screen_y: i32,
    aspect_ratio: f32,
    min_width: i32,
    max_width: i32,
) -> RectI32 {
    let safe_aspect = sanitize_aspect_ratio(aspect_ratio);
    let lo_w = min_width.max(1);
    let hi_w = max_width.max(lo_w);
    let start_w = start_rect.width().max(1) as f32;

    let (anchor_x, anchor_y, span_x, span_y) = match corner {
        PipCorner::BottomRight => (
            start_rect.left,
            start_rect.top,
            corner_screen_x.saturating_sub(start_rect.left),
            corner_screen_y.saturating_sub(start_rect.top),
        ),
        PipCorner::BottomLeft => (
            start_rect.right,
            start_rect.top,
            start_rect.right.saturating_sub(corner_screen_x),
            corner_screen_y.saturating_sub(start_rect.top),
        ),
        PipCorner::TopRight => (
            start_rect.left,
            start_rect.bottom,
            corner_screen_x.saturating_sub(start_rect.left),
            start_rect.bottom.saturating_sub(corner_screen_y),
        ),
        PipCorner::TopLeft => (
            start_rect.right,
            start_rect.bottom,
            start_rect.right.saturating_sub(corner_screen_x),
            start_rect.bottom.saturating_sub(corner_screen_y),
        ),
    };

    let w_from_x = span_x as f32;
    let w_from_y = (span_y as f32) * safe_aspect;
    let chosen_w_f = if (w_from_x - start_w).abs() >= (w_from_y - start_w).abs() {
        w_from_x
    } else {
        w_from_y
    };

    let new_w = (chosen_w_f.round() as i32).clamp(lo_w, hi_w);
    let new_h = ((new_w as f32 / safe_aspect).round() as i32).max(1);

    match corner {
        PipCorner::BottomRight => RectI32::new(
            anchor_x,
            anchor_y,
            anchor_x.saturating_add(new_w),
            anchor_y.saturating_add(new_h),
        ),
        PipCorner::BottomLeft => RectI32::new(
            anchor_x.saturating_sub(new_w),
            anchor_y,
            anchor_x,
            anchor_y.saturating_add(new_h),
        ),
        PipCorner::TopRight => RectI32::new(
            anchor_x,
            anchor_y.saturating_sub(new_h),
            anchor_x.saturating_add(new_w),
            anchor_y,
        ),
        PipCorner::TopLeft => RectI32::new(
            anchor_x.saturating_sub(new_w),
            anchor_y.saturating_sub(new_h),
            anchor_x,
            anchor_y,
        ),
    }
}

/// Computes the temporarily expanded PiP rectangle around `base_rect` center for non-interact hover zoom,
/// preserving aspect ratio and clamping cleanly inside `work_rect`.
#[must_use]
pub fn compute_hover_zoom_rect(
    base_rect: RectI32,
    hover_zoom_scale: f32,
    work_rect: RectI32,
) -> RectI32 {
    let base_w = base_rect.width();
    let base_h = base_rect.height();
    if base_w <= 0 || base_h <= 0 || !hover_zoom_scale.is_finite() || hover_zoom_scale <= 1.01 {
        return base_rect;
    }

    let mut scale = hover_zoom_scale.clamp(1.0, 4.0);
    if work_rect.width() > 0 {
        scale = scale.min((work_rect.width() as f32) / (base_w as f32));
    }
    if work_rect.height() > 0 {
        scale = scale.min((work_rect.height() as f32) / (base_h as f32));
    }
    if scale <= 1.01 {
        return base_rect;
    }

    let zoomed_w = ((base_w as f32) * scale).round().max(1.0) as i32;
    let zoomed_h = ((base_h as f32) * scale).round().max(1.0) as i32;

    let center_x = base_rect.left.saturating_add(base_w / 2);
    let center_y = base_rect.top.saturating_add(base_h / 2);
    let raw_left = center_x.saturating_sub(zoomed_w / 2);
    let raw_top = center_y.saturating_sub(zoomed_h / 2);

    let (clamped_left, clamped_top) =
        clamp_rect_top_left(raw_left, raw_top, zoomed_w, zoomed_h, work_rect);

    RectI32::new(
        clamped_left,
        clamped_top,
        clamped_left.saturating_add(zoomed_w),
        clamped_top.saturating_add(zoomed_h),
    )
}

/// RAII wrapper around a live `DwmRegisterThumbnail` handle (`HTHUMBNAIL`), guaranteeing
/// `DwmUnregisterThumbnail` on `Drop`.
pub struct DwmThumbnailGuard {
    handle: isize,
}

impl DwmThumbnailGuard {
    /// Registers a live DWM hardware thumbnail from `source_hwnd` onto top-level `dest_hwnd`.
    pub fn register(dest_hwnd: HWND, source_hwnd: HWND) -> Win32Result<Self> {
        let handle = unsafe { DwmRegisterThumbnail(dest_hwnd, source_hwnd) }.map_err(|source| {
            Win32Error::WinApi {
                context: "DwmRegisterThumbnail",
                source,
            }
        })?;
        Ok(Self { handle })
    }

    /// Queries the live source surface pixel size via `DwmQueryThumbnailSourceSize`,
    /// falling back to `get_window_rect_raw(target_hwnd)` when DWM reports `0x0`.
    pub fn query_source_size(&self, target_hwnd: HwndId) -> Win32Result<(i32, i32)> {
        if let Ok(sz) = unsafe { DwmQueryThumbnailSourceSize(self.handle) } {
            if sz.cx > 0 && sz.cy > 0 {
                return Ok((sz.cx, sz.cy));
            }
        }

        let raw = get_window_rect_raw(target_hwnd)?;
        Ok((raw.width().max(1), raw.height().max(1)))
    }

    /// Updates DWM thumbnail `rcSource`, `rcDestination`, `fVisible`, and `opacity = 255`.
    pub fn update_properties(
        &self,
        rc_source: RectI32,
        dest_width: i32,
        dest_height: i32,
        visible: bool,
    ) -> Win32Result<()> {
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_RECTSOURCE
                | DWM_TNP_VISIBLE
                | DWM_TNP_OPACITY,
            rcDestination: RECT {
                left: 0,
                top: 0,
                right: dest_width.max(1),
                bottom: dest_height.max(1),
            },
            rcSource: RECT {
                left: rc_source.left,
                top: rc_source.top,
                right: rc_source.right,
                bottom: rc_source.bottom,
            },
            opacity: PIP_OPAQUE_ALPHA,
            fVisible: BOOL::from(visible),
            fSourceClientAreaOnly: BOOL(0),
        };

        unsafe { DwmUpdateThumbnailProperties(self.handle, &raw const props) }.map_err(|source| {
            Win32Error::WinApi {
                context: "DwmUpdateThumbnailProperties",
                source,
            }
        })
    }
}

impl Drop for DwmThumbnailGuard {
    fn drop(&mut self) {
        if self.handle != 0 {
            unsafe {
                let _ = DwmUnregisterThumbnail(self.handle);
            }
            self.handle = 0;
        }
    }
}

#[derive(Default)]
struct PipHostTlsEntry {
    events: VecDeque<PipHostInputEvent>,
    tracking_mouse_leave: bool,
    frozen: bool,
    crop_rect: Option<NormalizedCropRect>,
    frozen_surface: Option<Rc<PremultipliedDibSurface>>,
    allow_keyboard_activate: bool,
}

impl PipHostTlsEntry {
    fn push_bounded(&mut self, event: PipHostInputEvent) {
        if self.events.len() >= MAX_INPUT_QUEUE_CAPACITY {
            let _ = self.events.pop_front();
        }
        self.events.push_back(event);
    }
}

thread_local! {
    static PIP_HOST_STATES: RefCell<HashMap<isize, PipHostTlsEntry>> =
        RefCell::new(HashMap::new());
}

/// Owned non-activating `LumaPane.PipHost` top-level `WS_POPUP` window compatible with both
/// `DwmRegisterThumbnail` hardware live composition (`SetLayeredWindowAttributes`) and
/// `WM_PAINT` `StretchBlt` frozen-frame rendering.
pub struct PipHostWindow {
    hwnd: HWND,
    bounds: RectI32,
    visible: bool,
    alpha: u8,
    click_through: bool,
}

impl PipHostWindow {
    /// Registers `"LumaPane.PipHost"` (idempotent) and creates a hidden non-activating popup window
    /// configured with `SetLayeredWindowAttributes(..., 255, LWA_ALPHA)`, `WDA_EXCLUDEFROMCAPTURE`,
    /// and Windows 11 `DWMWCP_ROUND` hardware rounded corners.
    pub fn create() -> Win32Result<Self> {
        let class_wide: Vec<u16> = PIP_HOST_CLASS_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let hinstance = query_module_hinstance()?;
        register_pip_host_window_class(hinstance, &class_wide)?;

        let ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED;
        let empty_title = [0u16];

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                PCWSTR(class_wide.as_ptr()),
                PCWSTR(empty_title.as_ptr()),
                WS_POPUP,
                0,
                0,
                1,
                1,
                HWND::default(),
                None,
                hinstance,
                None,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "CreateWindowExW(LumaPane.PipHost)",
            source,
        })?;

        register_pip_host_tls(hwnd);

        if let Err(err) =
            unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), PIP_OPAQUE_ALPHA, LWA_ALPHA) }
        {
            unregister_pip_host_tls(hwnd);
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(Win32Error::WinApi {
                context: "SetLayeredWindowAttributes(LumaPane.PipHost)",
                source: err,
            });
        }

        if let Err(err) = unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) } {
            unregister_pip_host_tls(hwnd);
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(Win32Error::WinApi {
                context: "SetWindowDisplayAffinity(LumaPane.PipHost)",
                source: err,
            });
        }

        if is_windows_11_or_newer() {
            let corner_pref: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
            let _ = unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    (&raw const corner_pref).cast::<c_void>(),
                    size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
                )
            };
        }

        Ok(Self {
            hwnd,
            bounds: RectI32::new(0, 0, 1, 1),
            visible: false,
            alpha: PIP_OPAQUE_ALPHA,
            click_through: false,
        })
    }

    /// Returns the raw Win32 `HWND` of this owned PiP host window.
    #[must_use]
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Returns the platform-neutral [`HwndId`] of this owned PiP host window.
    #[must_use]
    pub fn hwnd_id(&self) -> HwndId {
        id_from_hwnd(self.hwnd)
    }

    /// Returns `true` if this PiP host window is currently visible.
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.visible && is_window_visible(self.hwnd_id())
    }

    /// Drains all buffered [`PipHostInputEvent`]s captured since the previous drain in FIFO order.
    #[must_use]
    pub fn drain_input_events(&self) -> Vec<PipHostInputEvent> {
        let key = self.hwnd.0 as isize;
        let mut drained = Vec::new();
        let _ = PIP_HOST_STATES.try_with(|cell| {
            if let Ok(mut map) = cell.try_borrow_mut() {
                if let Some(entry) = map.get_mut(&key) {
                    drained.extend(entry.events.drain(..));
                }
            }
        });
        drained
    }

    /// Captures Win32 mouse input to this PiP host window so fast drags/resizes never drop outside bounds.
    pub fn begin_mouse_capture(&self) {
        if !self.hwnd.is_invalid() && !self.hwnd.0.is_null() {
            unsafe {
                let _ = SetCapture(self.hwnd);
            }
        }
    }

    /// Releases Win32 mouse capture if this PiP host window currently owns capture.
    pub fn end_mouse_capture(&self) {
        if !self.hwnd.is_invalid() && !self.hwnd.0.is_null() {
            unsafe {
                if GetCapture() == self.hwnd {
                    let _ = ReleaseCapture();
                }
            }
        }
    }

    /// Updates position, size, and visibility of this owned `PipHostWindow` without stealing focus.
    pub fn set_bounds(&mut self, rect: RectI32, show: bool) -> Win32Result<()> {
        self.ensure_valid_hwnd()?;

        let w = rect.width().max(1);
        let h = rect.height().max(1);
        let currently_visible = is_window_visible(self.hwnd_id());

        let mut flags = SWP_NOACTIVATE;
        if rect.left == self.bounds.left && rect.top == self.bounds.top {
            flags |= SWP_NOMOVE;
        }
        if w == self.bounds.width() && h == self.bounds.height() {
            flags |= SWP_NOSIZE;
        }
        if show && !currently_visible {
            flags |= SWP_SHOWWINDOW;
        } else if !show && currently_visible {
            flags |= SWP_HIDEWINDOW;
        } else {
            flags |= SWP_NOZORDER;
        }

        let after_hwnd = if (flags & SWP_NOZORDER) == Default::default() {
            HWND_TOPMOST
        } else {
            HWND::default()
        };

        unsafe { SetWindowPos(self.hwnd, after_hwnd, rect.left, rect.top, w, h, flags) }.map_err(
            |source| Win32Error::WinApi {
                context: "SetWindowPos(PipHostWindow::set_bounds)",
                source,
            },
        )?;

        self.bounds = RectI32::new(
            rect.left,
            rect.top,
            rect.left.saturating_add(w),
            rect.top.saturating_add(h),
        );
        self.visible = show;
        Ok(())
    }

    /// Translates `(x, y)` without changing size, Z-order, or focus.
    pub fn move_to(&mut self, x: i32, y: i32) -> Win32Result<()> {
        self.ensure_valid_hwnd()?;

        let w = self.bounds.width().max(1);
        let h = self.bounds.height().max(1);
        unsafe {
            SetWindowPos(
                self.hwnd,
                HWND::default(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "SetWindowPos(PipHostWindow::move_to)",
            source,
        })?;

        self.bounds = RectI32::new(x, y, x.saturating_add(w), y.saturating_add(h));
        Ok(())
    }

    /// Hides this owned `PipHostWindow` without activating or altering size/position.
    pub fn hide(&mut self) -> Win32Result<()> {
        self.ensure_valid_hwnd()?;

        unsafe {
            SetWindowPos(
                self.hwnd,
                HWND::default(),
                0,
                0,
                0,
                0,
                SWP_HIDEWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "SetWindowPos(PipHostWindow::hide)",
            source,
        })?;

        self.visible = false;
        Ok(())
    }

    /// Sets independent `LWA_ALPHA` opacity on **this owned `PipHostWindow`**.
    pub fn set_alpha(&mut self, alpha: u8) -> Win32Result<()> {
        self.ensure_valid_hwnd()?;
        unsafe { SetLayeredWindowAttributes(self.hwnd, COLORREF(0), alpha, LWA_ALPHA) }.map_err(
            |source| Win32Error::WinApi {
                context: "SetLayeredWindowAttributes(PipHostWindow::set_alpha)",
                source,
            },
        )?;
        self.alpha = alpha;
        Ok(())
    }

    /// Toggles `WS_EX_TRANSPARENT` click-through on **this owned `PipHostWindow`**.
    pub fn set_click_through(&mut self, click_through: bool) -> Win32Result<()> {
        self.ensure_valid_hwnd()?;

        let current_bits = unsafe { GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) } as usize;
        let mandatory_bits =
            (WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST).0 as usize;
        let transparent_bit = WS_EX_TRANSPARENT.0 as usize;

        let mut next_bits = current_bits | mandatory_bits;
        if click_through {
            next_bits |= transparent_bit;
        } else {
            next_bits &= !transparent_bit;
        }

        unsafe {
            SetLastError(WIN32_ERROR(0));
            let prev = SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, next_bits as isize);
            if prev == 0 && GetLastError() != WIN32_ERROR(0) {
                return Err(Win32Error::WinApi {
                    context: "SetWindowLongPtrW(PipHostWindow::GWL_EXSTYLE)",
                    source: WinError::from_win32(),
                });
            }

            SetWindowPos(
                self.hwnd,
                HWND::default(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )
            .map_err(|source| Win32Error::WinApi {
                context: "SetWindowPos(PipHostWindow::set_click_through)",
                source,
            })?;
        }

        self.click_through = click_through;
        if click_through {
            self.set_keyboard_activation_allowed(false);
        }
        Ok(())
    }

    /// Controls whether clicking non-corner client pixels on this owned `PipHostWindow` may acquire
    /// keyboard focus so physical `WM_KEYDOWN`/`WM_CHAR`/`WM_IME_CHAR` reach `PipInteractController`.
    pub fn set_keyboard_activation_allowed(&mut self, allow: bool) {
        let key = self.hwnd.0 as isize;
        let _ = PIP_HOST_STATES.try_with(|cell| {
            if let Ok(mut map) = cell.try_borrow_mut() {
                if let Some(entry) = map.get_mut(&key) {
                    entry.allow_keyboard_activate = allow;
                }
            }
        });
        if !allow && !self.hwnd.is_invalid() && !self.hwnd.0.is_null() {
            set_pip_host_noactivate_flag(self.hwnd, true);
        }
    }

    fn set_paint_state(
        &self,
        frozen: bool,
        crop_rect: Option<NormalizedCropRect>,
        surface: Option<Rc<PremultipliedDibSurface>>,
    ) {
        let key = self.hwnd.0 as isize;
        let mut incoming = surface;
        let _dropped_outside = PIP_HOST_STATES.try_with(|cell| {
            let mut outgoing = None;
            if let Ok(mut map) = cell.try_borrow_mut() {
                if let Some(entry) = map.get_mut(&key) {
                    entry.frozen = frozen;
                    entry.crop_rect = crop_rect;
                    outgoing = std::mem::replace(&mut entry.frozen_surface, incoming.take());
                }
            }
            outgoing
        });
        drop(_dropped_outside);
        drop(incoming);
        self.invalidate();
    }

    fn update_crop_in_paint_state(&self, crop_rect: Option<NormalizedCropRect>) {
        let key = self.hwnd.0 as isize;
        let mut is_frozen = false;
        let _ = PIP_HOST_STATES.try_with(|cell| {
            if let Ok(mut map) = cell.try_borrow_mut() {
                if let Some(entry) = map.get_mut(&key) {
                    entry.crop_rect = crop_rect;
                    is_frozen = entry.frozen;
                }
            }
        });
        if is_frozen {
            self.invalidate();
        }
    }

    fn invalidate(&self) {
        if is_valid_window(self.hwnd_id()) {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
                if self.visible {
                    let _ = UpdateWindow(self.hwnd);
                }
            }
        }
    }

    fn ensure_valid_hwnd(&self) -> Win32Result<()> {
        let id = self.hwnd_id();
        if !is_valid_window(id) {
            return Err(Win32Error::InvalidWindow(id));
        }
        Ok(())
    }
}

impl Drop for PipHostWindow {
    fn drop(&mut self) {
        unregister_pip_host_tls(self.hwnd);
        if is_valid_window(self.hwnd_id()) {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct PipDragSession {
    press_screen_x: i32,
    press_screen_y: i32,
    grab_base_offset_x: i32,
    grab_base_offset_y: i32,
    dragging: bool,
    latest_origin: Option<(i32, i32)>,
}

#[derive(Debug, Clone, Copy)]
struct PipResizeSession {
    corner: PipCorner,
    start_rect: RectI32,
    corner_offset_x: i32,
    corner_offset_y: i32,
    latest_rect: Option<RectI32>,
}

#[derive(Debug, Clone, Copy)]
struct MiniBarLayout {
    dpi: u32,
    size: PixelSize,
    screen_rect: RectI32,
    button_client_rects: [RectI32; 6],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct MiniBarCacheKey {
    size: PixelSize,
    dpi: u32,
    interact_enabled: bool,
    frozen: bool,
    ghost_translucent: bool,
    pip_click_through: bool,
    hovered_button: Option<PipMiniBarButton>,
}

struct PipSession {
    // Field declaration order matters: `thumbnail` drops FIRST so `DwmUnregisterThumbnail`
    // executes strictly before `minibar` and `host` call `DestroyWindow`.
    thumbnail: Option<DwmThumbnailGuard>,
    minibar: LayeredSurfaceWindow,
    host: PipHostWindow,
    target_hwnd: HwndId,
    source_size: (i32, i32),
    crop_rect: Option<NormalizedCropRect>,
    crop_pixel_rect: RectI32,
    aspect_ratio: f32,
    base_rect: RectI32,
    displayed_rect: RectI32,
    interact_enabled: bool,
    frozen: bool,
    hide_original_active: bool,
    hover_zoomed: bool,
    pip_alpha: u8,
    pip_click_through: bool,
    minimized_to_anchor: bool,
    minibar_visible: bool,
    minibar_layout: Option<MiniBarLayout>,
    minibar_hovered_btn: Option<PipMiniBarButton>,
    minibar_mouse_inside: bool,
    minibar_pressed_btn: Option<(OverlayMouseButton, PipMiniBarButton)>,
    last_minibar_key: Option<MiniBarCacheKey>,
    drag_session: Option<PipDragSession>,
    resize_session: Option<PipResizeSession>,
    interact_events: VecDeque<PipHostInputEvent>,
}

impl PipSession {
    fn snapshot(&self) -> PipSessionSnapshot {
        PipSessionSnapshot {
            target_hwnd: self.target_hwnd,
            pip_hwnd: self.host.hwnd_id(),
            minibar_hwnd: self.minibar.hwnd_id(),
            base_rect: self.base_rect,
            displayed_rect: self.displayed_rect,
            source_size: self.source_size,
            crop_rect: self.crop_rect.clone(),
            crop_pixel_rect: self.crop_pixel_rect,
            aspect_ratio: self.aspect_ratio,
            interact_enabled: self.interact_enabled,
            frozen: self.frozen,
            hide_original_active: self.hide_original_active,
            hover_zoomed: self.hover_zoomed,
            pip_alpha: self.pip_alpha,
            pip_click_through: self.pip_click_through,
            minibar_visible: self.minibar_visible && self.minibar.is_visible(),
            minimized_to_anchor: self.minimized_to_anchor,
        }
    }

    fn push_interact_event(&mut self, event: PipHostInputEvent) {
        if self.interact_events.len() >= MAX_INPUT_QUEUE_CAPACITY {
            let _ = self.interact_events.pop_front();
        }
        self.interact_events.push_back(event);
    }

    fn sync_dwm_thumbnail(&self) -> Win32Result<()> {
        if let Some(ref thumb) = self.thumbnail {
            let visible = !self.frozen && !self.minimized_to_anchor;
            thumb.update_properties(
                self.crop_pixel_rect,
                self.displayed_rect.width(),
                self.displayed_rect.height(),
                visible,
            )?;
        }
        Ok(())
    }

    fn hide_minibar(&mut self) {
        if self.minibar_visible || self.minibar.is_visible() {
            let _ = self.minibar.hide();
        }
        self.minibar_visible = false;
        self.minibar_hovered_btn = None;
        self.minibar_mouse_inside = false;
        self.minibar_pressed_btn = None;
    }

    fn refresh_minibar(&mut self, d2d: &mut D2dContext, show: bool) -> Win32Result<()> {
        if !show || self.minimized_to_anchor {
            self.hide_minibar();
            return Ok(());
        }

        let dpi = get_dpi_for_hwnd(self.host.hwnd_id());
        let layout = compute_minibar_layout(self.displayed_rect, dpi);
        let key = MiniBarCacheKey {
            size: layout.size,
            dpi: layout.dpi,
            interact_enabled: self.interact_enabled,
            frozen: self.frozen,
            ghost_translucent: self.pip_alpha < PIP_OPAQUE_ALPHA,
            pip_click_through: self.pip_click_through,
            hovered_button: self.minibar_hovered_btn,
        };

        let sx = layout.screen_rect.left;
        let sy = layout.screen_rect.top;
        if self.last_minibar_key != Some(key) {
            self.minibar.render_and_commit(
                d2d,
                sx,
                sy,
                layout.size,
                PIP_OPAQUE_ALPHA,
                Some(HWND_TOPMOST),
                true,
                |rt, _dw, _sz| draw_minibar_frame(rt, &layout, key),
            )?;
            self.last_minibar_key = Some(key);
        } else if self.minibar.position_px() != (sx, sy) || !self.minibar.is_visible() {
            self.minibar
                .move_without_redraw(sx, sy, Some(HWND_TOPMOST), true)?;
        }

        self.minibar_layout = Some(layout);
        self.minibar_visible = true;
        Ok(())
    }

    fn teardown_windows(&mut self) {
        self.host.set_keyboard_activation_allowed(false);
        self.host.end_mouse_capture();
        self.minibar.end_mouse_capture();
        // Explicitly unregister DWM thumbnail before windows are destroyed.
        let _ = self.thumbnail.take();
        let _ = self.minibar.hide();
        let _ = self.host.hide();
    }
}

impl Drop for PipSession {
    fn drop(&mut self) {
        let _ = self.thumbnail.take();
    }
}

enum PendingMiniBarAction {
    RestoreAndExit(HwndId),
    ToggleInteract(HwndId),
    StartCrop(HwndId),
    ToggleFreeze(HwndId),
    ToggleGhostAlpha(HwndId),
    ToggleClickThrough(HwndId),
    ClosePip(HwndId),
}

/// Manages all active hardware Picture-in-Picture windows (`LumaPane.PipHost`), their top
/// mini-control bars (`LumaPane.PipMiniBar`), non-`SW_HIDE` keep-alive source hiding, and batch macros.
const PIP_MINIBAR_TOOLTIP_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "PipMiniBarTooltip",
    click_through: true,
    topmost: true,
    exclude_from_capture: false,
};

const fn pip_minibar_tooltip_label(btn: PipMiniBarButton) -> &'static str {
    match btn {
        PipMiniBarButton::Restore => "还原窗口",
        PipMiniBarButton::Interact => "穿透交互模式",
        PipMiniBarButton::Crop => "区域裁剪",
        PipMiniBarButton::Freeze => "冻结画面",
        PipMiniBarButton::GhostOpacity => "左键半透明 · 右键点击穿透",
        PipMiniBarButton::Close => "关闭画中画",
    }
}

#[derive(Default)]
pub struct PipManager {
    sessions: HashMap<HwndId, PipSession>,
    session_order: Vec<HwndId>,
    hide_original_override: Option<bool>,
    tooltip_window: Option<LayeredSurfaceWindow>,
    tooltip_hover_target: Option<(HwndId, PipMiniBarButton)>,
    tooltip_hover_started_ms: Option<u64>,
    tooltip_visible_text: Option<String>,
    tooltip_screen_rect: Option<RectI32>,
}

impl PipManager {
    /// Creates an empty Picture-in-Picture manager.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` when periodic UI ticks are needed to drive active PiP hover/mini-bar states.
    #[must_use]
    pub fn needs_periodic_tick(&self) -> bool {
        !self.sessions.is_empty()
    }

    /// Returns the total number of active PiP sessions (including anchor-minimized PiP sessions).
    #[must_use]
    pub fn active_pip_count(&self) -> usize {
        self.sessions.len()
    }

    /// Returns the number of currently visible (non-anchor-minimized) PiP windows.
    #[must_use]
    pub fn visible_pip_count(&self) -> usize {
        self.sessions
            .values()
            .filter(|s| !s.minimized_to_anchor)
            .count()
    }

    /// Returns `true` if `target_hwnd` currently has an active PiP session.
    #[must_use]
    pub fn has_pip(&self, target_hwnd: HwndId) -> bool {
        self.sessions.contains_key(&target_hwnd)
    }

    /// Returns a diagnostic snapshot of `target_hwnd`'s active PiP session, if any.
    #[must_use]
    pub fn pip_session_snapshot(&self, target_hwnd: HwndId) -> Option<PipSessionSnapshot> {
        self.sessions.get(&target_hwnd).map(PipSession::snapshot)
    }

    /// Returns all target window handles currently managed in PiP sessions.
    #[must_use]
    pub fn active_target_hwnds(&self) -> Vec<HwndId> {
        self.sessions.keys().copied().collect()
    }

    /// Returns the source window handle whose visible PiP host or mini-bar covers `cursor`,
    /// searching most recently created/interacted sessions first.
    #[must_use]
    pub fn target_hwnd_at_point(&self, cursor: (i32, i32)) -> Option<HwndId> {
        for &target_hwnd in self.session_order.iter().rev() {
            let Some(session) = self.sessions.get(&target_hwnd) else {
                continue;
            };
            if session.minimized_to_anchor {
                continue;
            }
            if session.displayed_rect.contains_point(cursor.0, cursor.1) {
                return Some(target_hwnd);
            }
            if session.minibar_visible
                && session
                    .minibar_layout
                    .is_some_and(|layout| layout.screen_rect.contains_point(cursor.0, cursor.1))
            {
                return Some(target_hwnd);
            }
        }
        None
    }

    /// Returns the most recently created/restored visible PiP session's source window handle,
    /// falling back to any active PiP session when all sessions are anchor-minimized.
    #[must_use]
    pub fn most_recent_active_target_hwnd(&self) -> Option<HwndId> {
        for &target_hwnd in self.session_order.iter().rev() {
            if let Some(session) = self.sessions.get(&target_hwnd) {
                if !session.minimized_to_anchor {
                    return Some(target_hwnd);
                }
            }
        }
        self.session_order
            .iter()
            .rev()
            .copied()
            .find(|hwnd| self.sessions.contains_key(hwnd))
    }

    /// Returns `true` if `target_hwnd`'s PiP window is actively being dragged or corner-resized.
    #[must_use]
    pub fn is_user_interacting(&self, target_hwnd: HwndId) -> bool {
        self.sessions
            .get(&target_hwnd)
            .is_some_and(|s| s.drag_session.is_some() || s.resize_session.is_some())
    }

    /// Returns the active runtime `hide_original_window` override, if set via toolbar or settings.
    #[must_use]
    pub fn hide_original_override(&self) -> Option<bool> {
        self.hide_original_override
    }

    /// Returns the currently displayed native tooltip text for a hovered `PipMiniBar` button, if any.
    #[must_use]
    pub fn active_tooltip_text(&self) -> Option<&str> {
        self.tooltip_visible_text.as_deref()
    }

    /// Returns the screen-space bounding rectangle of the currently visible `PipMiniBar` tooltip, if any.
    #[must_use]
    pub fn tooltip_screen_rect(&self) -> Option<RectI32> {
        self.tooltip_screen_rect
    }

    fn hide_minibar_tooltip(&mut self) {
        self.tooltip_hover_target = None;
        self.tooltip_hover_started_ms = None;
        self.tooltip_visible_text = None;
        self.tooltip_screen_rect = None;
        if let Some(tip) = self.tooltip_window.as_mut() {
            let _ = tip.hide();
        }
    }

    /// Returns the screen-space bounding box of `btn` on `target_hwnd`'s top mini-control bar,
    /// when the session exists and its mini-bar layout has been computed.
    #[must_use]
    pub fn minibar_button_screen_rect(
        &self,
        target_hwnd: HwndId,
        btn: PipMiniBarButton,
    ) -> Option<RectI32> {
        let session = self.sessions.get(&target_hwnd)?;
        if !session.minibar_visible {
            return None;
        }
        let layout = session.minibar_layout?;
        let client_rc = layout.button_client_rects[btn.index()];
        let ox = layout.screen_rect.left;
        let oy = layout.screen_rect.top;
        Some(RectI32::new(
            ox.saturating_add(client_rc.left),
            oy.saturating_add(client_rc.top),
            ox.saturating_add(client_rc.right),
            oy.saturating_add(client_rc.bottom),
        ))
    }

    /// Updates the runtime `hide_original_window` override (`ToolbarCommand::SetPipHideOriginal(bool)`)
    /// and live-hides or live-restores all active PiP source windows through [`WindowStateRegistry`].
    pub fn set_hide_original_override(
        &mut self,
        hide: bool,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        self.hide_original_override = Some(hide);
        let targets: Vec<HwndId> = self.sessions.keys().copied().collect();

        for target_hwnd in targets {
            if !is_valid_window(target_hwnd) {
                self.on_target_destroyed(target_hwnd, registry);
                continue;
            }

            let currently_hidden = self
                .sessions
                .get(&target_hwnd)
                .is_some_and(|s| s.hide_original_active)
                || registry
                    .entry(target_hwnd)
                    .is_some_and(|e| e.pip_hidden_active);

            if hide && !currently_hidden {
                registry.enter_pip_keepalive_hide(target_hwnd)?;
                if let Some(session) = self.sessions.get_mut(&target_hwnd) {
                    session.hide_original_active = true;
                }
            } else if !hide && currently_hidden {
                registry.exit_pip_restore(target_hwnd)?;
                if let Some(session) = self.sessions.get_mut(&target_hwnd) {
                    session.hide_original_active = false;
                }
            }
        }

        Ok(())
    }

    /// Toggles Picture-in-Picture mode for `target_hwnd`:
    /// spawns a new PiP window and returns `Ok(true)` when inactive, or exits PiP and restores
    /// `target_hwnd` returning `Ok(false)` when already active.
    pub fn toggle_pip(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        initial_crop: Option<NormalizedCropRect>,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<bool> {
        if self.sessions.contains_key(&target_hwnd) {
            let _ = self.exit_pip(target_hwnd, registry)?;
            return Ok(false);
        }

        self.create_pip_session(d2d, target_hwnd, initial_crop, config, registry)?;
        Ok(true)
    }

    /// Exits an active PiP session for `target_hwnd`, unregistering its DWM thumbnail, destroying
    /// `PipHost` and `PipMiniBar`, and restoring the original window via [`WindowStateRegistry::exit_pip_restore`].
    pub fn exit_pip(
        &mut self,
        target_hwnd: HwndId,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<bool> {
        self.exit_pip_internal(target_hwnd, false, registry)
    }

    /// Updates or clears the normalized `rcSource` crop region for an active PiP window,
    /// reshaping `base_rect` to preserve the cropped aspect ratio and updating DWM thumbnail properties.
    pub fn set_crop_rect(
        &mut self,
        target_hwnd: HwndId,
        crop: Option<NormalizedCropRect>,
    ) -> Win32Result<()> {
        if !is_valid_window(target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        let sanitized_crop = crop.map(|mut c| {
            c.clamp();
            c
        });

        let work_rect = query_work_rect_for_window(target_hwnd);
        let session = self
            .sessions
            .get_mut(&target_hwnd)
            .ok_or(Win32Error::InvalidWindow(target_hwnd))?;

        if let Some(ref thumb) = session.thumbnail {
            if let Ok(sz) = thumb.query_source_size(target_hwnd) {
                session.source_size = sz;
            }
        }

        let crop_px = compute_crop_pixel_rect(
            session.source_size.0,
            session.source_size.1,
            sanitized_crop.clone(),
        );
        let new_aspect = sanitize_aspect_ratio(
            (crop_px.width().max(1) as f32) / (crop_px.height().max(1) as f32),
        );

        let dpi = get_dpi_for_hwnd(session.host.hwnd_id());
        let (min_w, max_w) = compute_pip_width_limits(dpi, work_rect);
        let max_h =
            (((work_rect.height().max(200) as f32) * PIP_WORK_AREA_MAX_HEIGHT_RATIO).round()
                as i32)
                .max(64);

        let mut next_w = session.base_rect.width().clamp(min_w, max_w);
        let mut next_h = ((next_w as f32) / new_aspect).round().max(1.0) as i32;
        if next_h > max_h {
            next_h = max_h;
            next_w = ((next_h as f32) * new_aspect).round().max(1.0) as i32;
        }

        let center_x = session
            .base_rect
            .left
            .saturating_add(session.base_rect.width() / 2);
        let center_y = session
            .base_rect
            .top
            .saturating_add(session.base_rect.height() / 2);
        let (bx, by) = clamp_rect_top_left(
            center_x.saturating_sub(next_w / 2),
            center_y.saturating_sub(next_h / 2),
            next_w,
            next_h,
            work_rect,
        );
        let next_base = RectI32::new(bx, by, bx.saturating_add(next_w), by.saturating_add(next_h));

        session.crop_rect = sanitized_crop.clone();
        session.crop_pixel_rect = crop_px;
        session.aspect_ratio = new_aspect;
        session.base_rect = next_base;
        session.hover_zoomed = false;
        session.displayed_rect = next_base;

        session.host.update_crop_in_paint_state(sanitized_crop);
        if !session.minimized_to_anchor {
            session.host.set_bounds(session.displayed_rect, true)?;
        }
        session.sync_dwm_thumbnail()?;

        debug!(
            module = MODULE_NAME,
            action = "set_crop_rect",
            target_hwnd = target_hwnd.as_i64(),
            crop_w = crop_px.width(),
            crop_h = crop_px.height(),
            "Updated PiP DWM rcSource crop region and aspect-locked window dimensions"
        );
        Ok(())
    }

    /// Explicitly sets Interact mode on an active PiP session, returning the updated state.
    pub fn set_interact(&mut self, target_hwnd: HwndId, enabled: bool) -> Win32Result<bool> {
        let session = self
            .sessions
            .get_mut(&target_hwnd)
            .ok_or(Win32Error::InvalidWindow(target_hwnd))?;

        session.interact_enabled = enabled;
        session.drag_session = None;
        session.host.set_keyboard_activation_allowed(enabled && !session.pip_click_through);
        if !enabled {
            session.interact_events.clear();
        } else if session.hover_zoomed {
            session.hover_zoomed = false;
            session.displayed_rect = session.base_rect;
            if !session.minimized_to_anchor {
                session.host.set_bounds(session.displayed_rect, true)?;
                session.sync_dwm_thumbnail()?;
            }
        }

        Ok(session.interact_enabled)
    }

    /// Toggles Interact input-forwarding mode on `target_hwnd`'s PiP window and refreshes its mini-bar.
    pub fn toggle_interact(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
    ) -> Win32Result<bool> {
        let current = self
            .sessions
            .get(&target_hwnd)
            .ok_or(Win32Error::InvalidWindow(target_hwnd))?
            .interact_enabled;
        let next = self.set_interact(target_hwnd, !current)?;

        if let Some(session) = self.sessions.get_mut(&target_hwnd) {
            if session.minibar_visible {
                session.refresh_minibar(d2d, true)?;
            }
        }
        Ok(next)
    }

    /// Sets static freeze-frame mode (`PrintWindow` snapshot + DWM thumbnail `fVisible = FALSE`)
    /// or resumes live zero-copy DWM composition (`fVisible = TRUE`).
    pub fn set_frozen(&mut self, target_hwnd: HwndId, frozen: bool) -> Win32Result<bool> {
        if !is_valid_window(target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        if !self.sessions.contains_key(&target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        if frozen {
            let captured_dib = capture_window_print_surface(target_hwnd)?;
            let session = self
                .sessions
                .get_mut(&target_hwnd)
                .ok_or(Win32Error::InvalidWindow(target_hwnd))?;

            let prev_frozen = session.frozen;
            let prev_source_size = session.source_size;
            let prev_crop_px = session.crop_pixel_rect;

            let sz = captured_dib.size();
            session.source_size = (sz.width as i32, sz.height as i32);
            session.crop_pixel_rect = compute_crop_pixel_rect(
                session.source_size.0,
                session.source_size.1,
                session.crop_rect.clone(),
            );
            session.frozen = true;
            if let Err(err) = session.sync_dwm_thumbnail() {
                session.frozen = prev_frozen;
                session.source_size = prev_source_size;
                session.crop_pixel_rect = prev_crop_px;
                return Err(err);
            }
            session.host.set_paint_state(
                true,
                session.crop_rect.clone(),
                Some(Rc::new(captured_dib)),
            );
        } else {
            let session = self
                .sessions
                .get_mut(&target_hwnd)
                .ok_or(Win32Error::InvalidWindow(target_hwnd))?;

            let prev_frozen = session.frozen;
            let prev_source_size = session.source_size;
            let prev_crop_px = session.crop_pixel_rect;

            if let Some(ref thumb) = session.thumbnail {
                if let Ok(sz) = thumb.query_source_size(target_hwnd) {
                    session.source_size = sz;
                    session.crop_pixel_rect =
                        compute_crop_pixel_rect(sz.0, sz.1, session.crop_rect.clone());
                }
            }
            session.frozen = false;
            if let Err(err) = session.sync_dwm_thumbnail() {
                session.frozen = prev_frozen;
                session.source_size = prev_source_size;
                session.crop_pixel_rect = prev_crop_px;
                return Err(err);
            }
            session.host.set_paint_state(false, None, None);
        }

        debug!(
            module = MODULE_NAME,
            action = "set_frozen",
            target_hwnd = target_hwnd.as_i64(),
            frozen,
            "Switched PiP session between live DWM composition and static PrintWindow snapshot"
        );
        Ok(frozen)
    }

    /// Toggles static `PrintWindow` freeze-frame mode on `target_hwnd`'s PiP session and updates its mini-bar.
    pub fn toggle_freeze(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
    ) -> Win32Result<bool> {
        let current = self
            .sessions
            .get(&target_hwnd)
            .ok_or(Win32Error::InvalidWindow(target_hwnd))?
            .frozen;
        let next = self.set_frozen(target_hwnd, !current)?;

        if let Some(session) = self.sessions.get_mut(&target_hwnd) {
            if session.minibar_visible {
                session.refresh_minibar(d2d, true)?;
            }
        }
        Ok(next)
    }

    /// Repositions `target_hwnd`'s PiP window to `(x, y)` (clamped within desktop bounds)
    /// without pixel redraw — used by manual drag and `Auto-Move` content avoidance.
    pub fn set_pip_window_position(
        &mut self,
        target_hwnd: HwndId,
        x: i32,
        y: i32,
    ) -> Win32Result<()> {
        let session = self
            .sessions
            .get_mut(&target_hwnd)
            .ok_or(Win32Error::InvalidWindow(target_hwnd))?;

        let w = session.base_rect.width().max(1);
        let h = session.base_rect.height().max(1);
        let work_rect = query_work_rect_for_window(session.host.hwnd_id());
        let clamp_bounds = resolve_clamp_bounds_for_point(
            x.saturating_add(w / 2),
            y.saturating_add(h / 2),
            work_rect,
        );
        let (cx, cy) = clamp_rect_top_left(x, y, w, h, clamp_bounds);

        let next_base = RectI32::new(cx, cy, cx.saturating_add(w), cy.saturating_add(h));
        session.base_rect = next_base;
        session.hover_zoomed = false;
        session.displayed_rect = next_base;

        if !session.minimized_to_anchor {
            if session.host.bounds.width() == w && session.host.bounds.height() == h {
                session.host.move_to(cx, cy)?;
            } else {
                session.host.set_bounds(next_base, true)?;
                session.sync_dwm_thumbnail()?;
            }

            if session.minibar_visible {
                let dpi = get_dpi_for_hwnd(session.host.hwnd_id());
                let layout = compute_minibar_layout(session.displayed_rect, dpi);
                session.minibar.move_without_redraw(
                    layout.screen_rect.left,
                    layout.screen_rect.top,
                    Some(HWND_TOPMOST),
                    true,
                )?;
                session.minibar_layout = Some(layout);
            }
        }

        Ok(())
    }

    /// Drains queued [`PipHostInputEvent`]s captured on `target_hwnd`'s PiP window while
    /// `interact_enabled == true`.
    pub fn drain_interact_events(&mut self, target_hwnd: HwndId) -> Vec<PipHostInputEvent> {
        let Some(session) = self.sessions.get_mut(&target_hwnd) else {
            return Vec::new();
        };

        if !session.interact_enabled {
            session.interact_events.clear();
            return Vec::new();
        }

        let mut out: Vec<PipHostInputEvent> = session.interact_events.drain(..).collect();
        let fresh = session.host.drain_input_events();
        out.extend(fresh);
        out
    }

    /// Shrinks all eligible non-minimized desktop windows into PiP previews (`BatchMacroAction::ShrinkAll`),
    /// returning the count of newly created PiP sessions.
    pub fn shrink_all_non_minimized(
        &mut self,
        d2d: &mut D2dContext,
        candidate_windows: Option<&[HwndId]>,
        excluded_pid: Option<u32>,
        config: &AppConfig,
        rules: &CompiledAppRules,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<usize> {
        let raw_candidates: Vec<HwndId> = match candidate_windows {
            Some(slice) => slice.to_vec(),
            None => enumerate_visible_top_level_windows(excluded_pid),
        };

        let mut seen = HashSet::with_capacity(raw_candidates.len());
        let mut shrunk_count = 0_usize;

        for hwnd in raw_candidates {
            if !seen.insert(hwnd) || self.sessions.contains_key(&hwnd) {
                continue;
            }
            if !is_valid_window(hwnd)
                || !is_window_visible(hwnd)
                || is_window_minimized(hwnd)
                || is_window_cloaked(hwnd)
            {
                continue;
            }

            let class_name = get_window_class_name(hwnd);
            if class_name.is_empty() || is_shell_or_system_blacklisted_class(&class_name) {
                continue;
            }

            let proc_info = get_window_process_info(hwnd);
            if let Some(ex_pid) = excluded_pid {
                if proc_info.as_ref().is_some_and(|p| p.pid == ex_pid) {
                    continue;
                }
            }

            let exe_name = proc_info.as_ref().map_or("", |info| info.exe_name.as_str());
            if !exe_name.is_empty() && !rules.is_process_allowed(exe_name) {
                continue;
            }
            if exe_name.is_empty()
                && rules.filter_mode() == lumapane_core::RuleFilterMode::Whitelist
            {
                continue;
            }

            let title = get_window_title(hwnd);
            let initial_crop = rules
                .match_saved_profile(&WindowMatchTarget {
                    exe_name,
                    class_name: &class_name,
                    title: &title,
                })
                .and_then(|profile| profile.pip_crop_norm.clone());

            match self.create_pip_session(d2d, hwnd, initial_crop, config, registry) {
                Ok(()) => {
                    shrunk_count += 1;
                }
                Err(err) => {
                    warn!(
                        module = MODULE_NAME,
                        action = "shrink_all_skip_window",
                        target_hwnd = hwnd.as_i64(),
                        error = %err,
                        "Skipped window during ShrinkAll batch PiP creation"
                    );
                }
            }
        }

        info!(
            module = MODULE_NAME,
            action = "shrink_all_non_minimized",
            shrunk_count,
            total_pip_count = self.sessions.len(),
            "Completed ShrinkAll batch PiP operation"
        );
        Ok(shrunk_count)
    }

    /// Hides all currently visible PiP windows into floating desktop anchors with PiP badges
    /// (`BatchMacroAction::MinimizeAllPip`), returning the number of minimized PiP windows.
    pub fn minimize_all_pip_to_anchors(
        &mut self,
        anchors: &mut AnchorOverlayManager,
    ) -> Win32Result<usize> {
        let mut minimized_count = 0_usize;

        for (&target_hwnd, session) in &mut self.sessions {
            if session.minimized_to_anchor {
                continue;
            }

            session.hide_minibar();
            session.hover_zoomed = false;
            session.displayed_rect = session.base_rect;
            session.drag_session = None;
            session.resize_session = None;
            session.minimized_to_anchor = true;
            let _ = session.sync_dwm_thumbnail();
            session.host.hide()?;
            anchors.set_pip_anchor_state(target_hwnd, true, true);
            minimized_count += 1;
        }

        info!(
            module = MODULE_NAME,
            action = "minimize_all_pip_to_anchors",
            minimized_count,
            "Minimized active PiP sessions into floating desktop anchors"
        );
        Ok(minimized_count)
    }

    /// Restores a previously anchor-minimized PiP window when `AnchorCommand::RestorePip(target_hwnd)` fires.
    pub fn restore_minimized_pip(
        &mut self,
        _d2d: &mut D2dContext,
        target_hwnd: HwndId,
        anchors: &mut AnchorOverlayManager,
    ) -> Win32Result<bool> {
        if !is_valid_window(target_hwnd) {
            self.sessions.remove(&target_hwnd);
            self.session_order.retain(|&id| id != target_hwnd);
            anchors.set_pip_anchor_state(target_hwnd, false, false);
            return Ok(false);
        }

        let Some(session) = self.sessions.get_mut(&target_hwnd) else {
            anchors.set_pip_anchor_state(target_hwnd, false, false);
            return Ok(false);
        };

        if !session.minimized_to_anchor {
            anchors.set_pip_anchor_state(target_hwnd, false, false);
            return Ok(false);
        }

        session.minimized_to_anchor = false;
        session.hover_zoomed = false;
        session.displayed_rect = session.base_rect;
        session.host.set_bounds(session.displayed_rect, true)?;
        session.sync_dwm_thumbnail()?;
        if session.frozen {
            session.host.invalidate();
        }
        self.session_order.retain(|&id| id != target_hwnd);
        self.session_order.push(target_hwnd);
        anchors.set_pip_anchor_state(target_hwnd, false, false);

        info!(
            module = MODULE_NAME,
            action = "restore_minimized_pip",
            target_hwnd = target_hwnd.as_i64(),
            "Restored anchor-minimized PiP window"
        );
        Ok(true)
    }

    /// Exits all active and anchor-minimized PiP sessions (`BatchMacroAction::ExitAllPip`) and
    /// restores all original source windows back to their pre-PiP screen placements.
    pub fn exit_all_pip(
        &mut self,
        registry: &mut WindowStateRegistry,
        mut anchors: Option<&mut AnchorOverlayManager>,
    ) -> Win32Result<usize> {
        let targets: Vec<HwndId> = self.sessions.keys().copied().collect();
        let mut exited_count = 0_usize;

        for target_hwnd in targets {
            if let Some(ref mut anchor_mgr) = anchors {
                anchor_mgr.set_pip_anchor_state(target_hwnd, false, false);
            }
            if self.exit_pip_internal(target_hwnd, false, registry)? {
                exited_count += 1;
            }
        }

        info!(
            module = MODULE_NAME,
            action = "exit_all_pip",
            exited_count,
            "Exited all PiP sessions and restored source windows"
        );
        Ok(exited_count)
    }

    /// Queries the live physical cursor position via `GetCursorPos` and advances PiP gestures,
    /// hover zoom, and top mini-control bars.
    pub fn tick(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Vec<PipCommand>> {
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt) }.map_err(|source| Win32Error::WinApi {
            context: "GetCursorPos(PipManager::tick)",
            source,
        })?;
        self.tick_with_cursor(d2d, now_ms, (pt.x, pt.y), config, registry)
    }

    /// Deterministic cursor-driven tick processing PiP corner resizing, non-interact drag vs
    /// quick-restore click, hover temporary zoom, click-through top-strip rescue, and mini-bar buttons.
    pub fn tick_with_cursor(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Vec<PipCommand>> {
        let mut commands: Vec<PipCommand> = Vec::new();
        let mut quick_restore_exits: Vec<HwndId> = Vec::new();
        let mut minibar_actions: Vec<PendingMiniBarAction> = Vec::new();
        let mut hovered_tooltip_candidate: Option<(HwndId, PipMiniBarButton, RectI32, RectI32, u32)> =
            None;

        let active_targets: Vec<HwndId> = self.sessions.keys().copied().collect();

        for target_hwnd in active_targets {
            if !is_valid_window(target_hwnd) {
                self.on_target_destroyed(target_hwnd, registry);
                continue;
            }

            let Some(session) = self.sessions.get_mut(&target_hwnd) else {
                continue;
            };

            if session.minimized_to_anchor {
                let _ = session.host.drain_input_events();
                let _ = session.minibar.drain_input_events();
                continue;
            }

            // 1. Drain and process PipMiniBar button events first.
            let mb_events = session.minibar.drain_input_events();
            for ev in mb_events {
                match ev {
                    LayeredInputEvent::MouseMove { x, y } => {
                        session.minibar_mouse_inside = true;
                        session.minibar_hovered_btn = session
                            .minibar_layout
                            .as_ref()
                            .and_then(|layout| hit_test_minibar_button(layout, x, y));
                    }
                    LayeredInputEvent::MouseLeave => {
                        session.minibar_mouse_inside = false;
                        session.minibar_hovered_btn = None;
                        session.minibar_pressed_btn = None;
                    }
                    LayeredInputEvent::MouseDown { button, x, y } => {
                        if let Some(btn) = session
                            .minibar_layout
                            .as_ref()
                            .and_then(|layout| hit_test_minibar_button(layout, x, y))
                        {
                            session.minibar_pressed_btn = Some((button, btn));
                        }
                    }
                    LayeredInputEvent::MouseUp { button, x, y } => {
                        let hit_btn = session
                            .minibar_layout
                            .as_ref()
                            .and_then(|layout| hit_test_minibar_button(layout, x, y));
                        if let Some((pressed_mouse_btn, pressed_btn)) =
                            session.minibar_pressed_btn.take()
                        {
                            if pressed_mouse_btn == button && hit_btn == Some(pressed_btn) {
                                match (button, pressed_btn) {
                                    (OverlayMouseButton::Left, PipMiniBarButton::Restore) => {
                                        minibar_actions.push(PendingMiniBarAction::RestoreAndExit(
                                            target_hwnd,
                                        ));
                                    }
                                    (OverlayMouseButton::Left, PipMiniBarButton::Interact) => {
                                        minibar_actions.push(PendingMiniBarAction::ToggleInteract(
                                            target_hwnd,
                                        ));
                                    }
                                    (OverlayMouseButton::Left, PipMiniBarButton::Crop) => {
                                        minibar_actions
                                            .push(PendingMiniBarAction::StartCrop(target_hwnd));
                                    }
                                    (OverlayMouseButton::Left, PipMiniBarButton::Freeze) => {
                                        minibar_actions
                                            .push(PendingMiniBarAction::ToggleFreeze(target_hwnd));
                                    }
                                    (OverlayMouseButton::Left, PipMiniBarButton::GhostOpacity) => {
                                        minibar_actions.push(
                                            PendingMiniBarAction::ToggleGhostAlpha(target_hwnd),
                                        );
                                    }
                                    (OverlayMouseButton::Right, PipMiniBarButton::GhostOpacity) => {
                                        minibar_actions.push(
                                            PendingMiniBarAction::ToggleClickThrough(target_hwnd),
                                        );
                                    }
                                    (OverlayMouseButton::Left, PipMiniBarButton::Close) => {
                                        minibar_actions
                                            .push(PendingMiniBarAction::ClosePip(target_hwnd));
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }

            // 2. Drain and process PipHostWindow input events.
            let host_events = session.host.drain_input_events();
            let batch_rect = session.displayed_rect;
            let dpi = get_dpi_for_hwnd(session.host.hwnd_id());
            let work_rect = query_work_rect_for_window(session.host.hwnd_id());
            let (min_w, max_w) = compute_pip_width_limits(dpi, work_rect);
            let drag_threshold_px = scale_dip_to_px_f32(PIP_DRAG_THRESHOLD_DIP, dpi);
            let drag_threshold_sq = drag_threshold_px * drag_threshold_px;

            let mut pending_resized_rect: Option<RectI32> = None;
            let mut pending_drag_origin: Option<(i32, i32)> = None;
            let mut just_finished_frame_gesture = false;
            let mut triggered_quick_restore = false;

            for ev in host_events {
                match ev {
                    PipHostInputEvent::MouseDown {
                        button: OverlayMouseButton::Left,
                        x,
                        y,
                        ..
                    } => {
                        let screen_x = batch_rect.left.saturating_add(x);
                        let screen_y = batch_rect.top.saturating_add(y);

                        if let Some(corner) =
                            hit_test_pip_corner(batch_rect.width(), batch_rect.height(), x, y, dpi)
                        {
                            session.host.begin_mouse_capture();
                            let start_rect = if session.hover_zoomed {
                                session.hover_zoomed = false;
                                session.displayed_rect = session.base_rect;
                                let _ = session.host.set_bounds(session.base_rect, true);
                                let _ = session.sync_dwm_thumbnail();
                                session.base_rect
                            } else {
                                batch_rect
                            };
                            let (corner_x, corner_y) = corner_point_of_rect(start_rect, corner);
                            let (offset_x, offset_y) = if start_rect == batch_rect {
                                (
                                    corner_x.saturating_sub(screen_x),
                                    corner_y.saturating_sub(screen_y),
                                )
                            } else {
                                (0, 0)
                            };
                            session.resize_session = Some(PipResizeSession {
                                corner,
                                start_rect,
                                corner_offset_x: offset_x,
                                corner_offset_y: offset_y,
                                latest_rect: None,
                            });
                            session.drag_session = None;
                            continue;
                        }

                        if session.interact_enabled {
                            session.push_interact_event(ev);
                        } else {
                            session.host.begin_mouse_capture();
                            let (grab_ox, grab_oy) = if session.hover_zoomed
                                && batch_rect.width() > 0
                                && batch_rect.height() > 0
                            {
                                let fx = (x as f32) / (batch_rect.width() as f32);
                                let fy = (y as f32) / (batch_rect.height() as f32);
                                (
                                    (fx * (session.base_rect.width() as f32)).round() as i32,
                                    (fy * (session.base_rect.height() as f32)).round() as i32,
                                )
                            } else {
                                (x, y)
                            };

                            session.drag_session = Some(PipDragSession {
                                press_screen_x: screen_x,
                                press_screen_y: screen_y,
                                grab_base_offset_x: grab_ox,
                                grab_base_offset_y: grab_oy,
                                dragging: false,
                                latest_origin: None,
                            });
                        }
                    }
                    PipHostInputEvent::MouseMove { x, y, .. } => {
                        let screen_x = batch_rect.left.saturating_add(x);
                        let screen_y = batch_rect.top.saturating_add(y);

                        if let Some(ref mut resize) = session.resize_session {
                            let target_corner_x = screen_x.saturating_add(resize.corner_offset_x);
                            let target_corner_y = screen_y.saturating_add(resize.corner_offset_y);
                            let next_rect = compute_aspect_locked_corner_resize(
                                resize.start_rect,
                                resize.corner,
                                target_corner_x,
                                target_corner_y,
                                session.aspect_ratio,
                                min_w,
                                max_w,
                            );
                            resize.latest_rect = Some(next_rect);
                            pending_resized_rect = Some(next_rect);
                            continue;
                        }

                        if !session.interact_enabled {
                            if let Some(ref mut drag) = session.drag_session {
                                let dx = screen_x.saturating_sub(drag.press_screen_x) as f32;
                                let dy = screen_y.saturating_sub(drag.press_screen_y) as f32;
                                if drag.dragging || (dx * dx + dy * dy) >= drag_threshold_sq {
                                    drag.dragging = true;
                                    let origin = (
                                        screen_x.saturating_sub(drag.grab_base_offset_x),
                                        screen_y.saturating_sub(drag.grab_base_offset_y),
                                    );
                                    drag.latest_origin = Some(origin);
                                    pending_drag_origin = Some(origin);
                                }
                            }
                        } else {
                            session.push_interact_event(ev);
                        }
                    }
                    PipHostInputEvent::MouseUp {
                        button: OverlayMouseButton::Left,
                        x,
                        y,
                        ..
                    } => {
                        session.host.end_mouse_capture();
                        let screen_x = batch_rect.left.saturating_add(x);
                        let screen_y = batch_rect.top.saturating_add(y);

                        if let Some(resize) = session.resize_session.take() {
                            let target_corner_x = screen_x.saturating_add(resize.corner_offset_x);
                            let target_corner_y = screen_y.saturating_add(resize.corner_offset_y);
                            let final_rect = resize.latest_rect.unwrap_or_else(|| {
                                compute_aspect_locked_corner_resize(
                                    resize.start_rect,
                                    resize.corner,
                                    target_corner_x,
                                    target_corner_y,
                                    session.aspect_ratio,
                                    min_w,
                                    max_w,
                                )
                            });
                            pending_resized_rect = Some(final_rect);
                            just_finished_frame_gesture = true;
                            continue;
                        }

                        if !session.interact_enabled {
                            if let Some(drag) = session.drag_session.take() {
                                let dx = screen_x.saturating_sub(drag.press_screen_x) as f32;
                                let dy = screen_y.saturating_sub(drag.press_screen_y) as f32;
                                if drag.dragging || (dx * dx + dy * dy) >= drag_threshold_sq {
                                    let final_origin = drag.latest_origin.unwrap_or((
                                        screen_x.saturating_sub(drag.grab_base_offset_x),
                                        screen_y.saturating_sub(drag.grab_base_offset_y),
                                    ));
                                    pending_drag_origin = Some(final_origin);
                                    just_finished_frame_gesture = true;
                                } else {
                                    triggered_quick_restore = true;
                                }
                            }
                        } else {
                            session.push_interact_event(ev);
                        }
                    }
                    PipHostInputEvent::CaptureLost => {
                        session.host.end_mouse_capture();
                        if let Some(resize) = session.resize_session.take() {
                            if let Some(final_rect) = resize.latest_rect {
                                pending_resized_rect = Some(final_rect);
                                just_finished_frame_gesture = true;
                            }
                        }
                        if let Some(drag) = session.drag_session.take() {
                            if drag.dragging {
                                if let Some(final_origin) = drag.latest_origin {
                                    pending_drag_origin = Some(final_origin);
                                    just_finished_frame_gesture = true;
                                }
                            }
                        }
                        if session.interact_enabled {
                            session.push_interact_event(PipHostInputEvent::CaptureLost);
                        }
                    }
                    other => {
                        if session.interact_enabled {
                            session.push_interact_event(other);
                        }
                    }
                }
            }

            if triggered_quick_restore {
                quick_restore_exits.push(target_hwnd);
                continue;
            }

            // Apply batched resize or drag updates to `base_rect` and `displayed_rect`.
            if let Some(resized) = pending_resized_rect {
                session.base_rect = resized;
                session.hover_zoomed = false;
                session.displayed_rect = resized;
                session.host.set_bounds(resized, true)?;
                session.sync_dwm_thumbnail()?;
            } else if let Some((raw_ox, raw_oy)) = pending_drag_origin {
                let bw = session.base_rect.width().max(1);
                let bh = session.base_rect.height().max(1);
                let clamp_bounds = resolve_clamp_bounds_for_point(
                    raw_ox.saturating_add(bw / 2),
                    raw_oy.saturating_add(bh / 2),
                    work_rect,
                );
                let (ox, oy) = clamp_rect_top_left(raw_ox, raw_oy, bw, bh, clamp_bounds);
                let next_base = RectI32::new(ox, oy, ox.saturating_add(bw), oy.saturating_add(bh));
                let size_changed =
                    session.displayed_rect.width() != bw || session.displayed_rect.height() != bh;
                session.base_rect = next_base;
                session.hover_zoomed = false;
                session.displayed_rect = next_base;
                if size_changed {
                    session.host.set_bounds(next_base, true)?;
                    session.sync_dwm_thumbnail()?;
                } else {
                    session.host.move_to(ox, oy)?;
                }
            }

            // Keep live DWM `rcSource` synchronized if the target window resized dynamically.
            if !session.frozen {
                if let Some(ref thumb) = session.thumbnail {
                    if let Ok(live_sz) = thumb.query_source_size(target_hwnd) {
                        if live_sz != session.source_size {
                            session.source_size = live_sz;
                            session.crop_pixel_rect = compute_crop_pixel_rect(
                                live_sz.0,
                                live_sz.1,
                                session.crop_rect.clone(),
                            );
                            session.sync_dwm_thumbnail()?;
                        }
                    }
                }
            }

            // 3. Evaluate cursor hover envelope, click-through top-36dp rescue, and non-interact hover zoom.
            let (cx, cy) = cursor_screen;
            let in_minibar = session.minibar_visible
                && session
                    .minibar_layout
                    .as_ref()
                    .is_some_and(|l| l.screen_rect.contains_point(cx, cy));

            if !in_minibar {
                session.minibar_mouse_inside = false;
            }

            let should_show_minibar = if session.pip_click_through {
                let rescue_h = scale_dip_to_px(PIP_RESCUE_TOP_ZONE_DIP, dpi)
                    .max(16)
                    .min(session.displayed_rect.height().max(16));
                let rescue_rect = RectI32::new(
                    session.displayed_rect.left,
                    session.displayed_rect.top,
                    session.displayed_rect.right,
                    session.displayed_rect.top.saturating_add(rescue_h),
                );
                rescue_rect.contains_point(cx, cy) || in_minibar
            } else {
                session.displayed_rect.contains_point(cx, cy) || in_minibar
            };

            let is_actively_manipulating = session.resize_session.is_some()
                || session.drag_session.as_ref().is_some_and(|d| d.dragging)
                || just_finished_frame_gesture;

            let can_hover_zoom = !session.interact_enabled
                && !session.pip_click_through
                && !is_actively_manipulating
                && config.pip.hover_zoom_scale.is_finite()
                && config.pip.hover_zoom_scale > 1.01;

            if can_hover_zoom && should_show_minibar {
                let target_zoom_rect = compute_hover_zoom_rect(
                    session.base_rect,
                    config.pip.hover_zoom_scale,
                    work_rect,
                );
                let zoomed_now = target_zoom_rect != session.base_rect;
                if session.displayed_rect != target_zoom_rect || session.hover_zoomed != zoomed_now
                {
                    session.displayed_rect = target_zoom_rect;
                    session.hover_zoomed = zoomed_now;
                    session.host.set_bounds(target_zoom_rect, true)?;
                    session.sync_dwm_thumbnail()?;
                }
            } else if session.hover_zoomed
                && (!should_show_minibar || (!can_hover_zoom && session.drag_session.is_none()))
            {
                session.hover_zoomed = false;
                session.displayed_rect = session.base_rect;
                session.host.set_bounds(session.base_rect, true)?;
                session.sync_dwm_thumbnail()?;
            }

            // Update hovered button on PipMiniBar from screen cursor so hover highlights respond crisply.
            if should_show_minibar {
                let preview_layout = compute_minibar_layout(session.displayed_rect, dpi);
                let local_x = cx.saturating_sub(preview_layout.screen_rect.left);
                let local_y = cy.saturating_sub(preview_layout.screen_rect.top);
                if let Some(btn) = hit_test_minibar_button(&preview_layout, local_x, local_y) {
                    session.minibar_hovered_btn = Some(btn);
                } else if !session.minibar_mouse_inside {
                    session.minibar_hovered_btn = None;
                }
            }

            session.refresh_minibar(d2d, should_show_minibar)?;

            if should_show_minibar
                && session.minibar_pressed_btn.is_none()
                && hovered_tooltip_candidate.is_none()
            {
                if let (Some(btn), Some(layout)) =
                    (session.minibar_hovered_btn, session.minibar_layout)
                {
                    let client_rc = layout.button_client_rects[btn.index()];
                    let ox = layout.screen_rect.left;
                    let oy = layout.screen_rect.top;
                    let btn_screen_rect = RectI32::new(
                        ox.saturating_add(client_rc.left),
                        oy.saturating_add(client_rc.top),
                        ox.saturating_add(client_rc.right),
                        oy.saturating_add(client_rc.bottom),
                    );
                    hovered_tooltip_candidate = Some((target_hwnd, btn, btn_screen_rect, work_rect, dpi));
                }
            }
        }

        if !quick_restore_exits.is_empty() || !minibar_actions.is_empty() {
            self.hide_minibar_tooltip();
        } else if let Some((target_hwnd, btn, anchor_rect, work_rect, dpi)) =
            hovered_tooltip_candidate
        {
            let hover_key = (target_hwnd, btn);
            let started_ms = if self.tooltip_hover_target == Some(hover_key) {
                *self.tooltip_hover_started_ms.get_or_insert(now_ms)
            } else {
                self.tooltip_hover_target = Some(hover_key);
                self.tooltip_hover_started_ms = Some(now_ms);
                self.tooltip_visible_text = None;
                self.tooltip_screen_rect = None;
                if let Some(tip) = self.tooltip_window.as_mut() {
                    let _ = tip.hide();
                }
                now_ms
            };

            if now_ms.saturating_sub(started_ms) >= crate::toolbar::TOOLTIP_HOVER_DELAY_MS {
                let label = pip_minibar_tooltip_label(btn);
                let rect = crate::toolbar::render_tooltip_pill(
                    &mut self.tooltip_window,
                    PIP_MINIBAR_TOOLTIP_WINDOW_OPTIONS,
                    d2d,
                    label,
                    anchor_rect,
                    work_rect,
                    dpi,
                    ToolbarTheme::Dark,
                    self.tooltip_visible_text.as_deref(),
                    self.tooltip_screen_rect,
                )?;
                self.tooltip_visible_text = Some(label.to_string());
                self.tooltip_screen_rect = Some(rect);
            }
        } else {
            self.hide_minibar_tooltip();
        }

        // Execute deferred quick-restore exits (`!interact_enabled` single left click).
        for target_hwnd in quick_restore_exits {
            let _ = self.exit_pip_internal(target_hwnd, true, registry)?;
        }

        // Execute deferred mini-control bar button commands.
        for action in minibar_actions {
            match action {
                PendingMiniBarAction::RestoreAndExit(hwnd) => {
                    let _ = self.exit_pip_internal(hwnd, true, registry)?;
                }
                PendingMiniBarAction::ClosePip(hwnd) => {
                    let _ = self.exit_pip_internal(hwnd, false, registry)?;
                }
                PendingMiniBarAction::ToggleInteract(hwnd) => {
                    if self.sessions.contains_key(&hwnd) {
                        let _ = self.toggle_interact(d2d, hwnd)?;
                    }
                }
                PendingMiniBarAction::StartCrop(hwnd) => {
                    if self.sessions.contains_key(&hwnd) {
                        commands.push(PipCommand::StartCrop(hwnd));
                    }
                }
                PendingMiniBarAction::ToggleFreeze(hwnd) => {
                    if self.sessions.contains_key(&hwnd) {
                        let _ = self.toggle_freeze(d2d, hwnd)?;
                    }
                }
                PendingMiniBarAction::ToggleGhostAlpha(hwnd) => {
                    if let Some(session) = self.sessions.get_mut(&hwnd) {
                        let next_alpha = if session.pip_alpha < PIP_OPAQUE_ALPHA {
                            PIP_OPAQUE_ALPHA
                        } else {
                            PIP_GHOST_ALPHA
                        };
                        session.host.set_alpha(next_alpha)?;
                        session.pip_alpha = next_alpha;
                        if session.minibar_visible {
                            session.refresh_minibar(d2d, true)?;
                        }
                    }
                }
                PendingMiniBarAction::ToggleClickThrough(hwnd) => {
                    if let Some(session) = self.sessions.get_mut(&hwnd) {
                        let next_ct = !session.pip_click_through;
                        session.host.set_click_through(next_ct)?;
                        session.pip_click_through = next_ct;
                        if next_ct && session.hover_zoomed {
                            session.hover_zoomed = false;
                            session.displayed_rect = session.base_rect;
                            session.host.set_bounds(session.base_rect, true)?;
                            session.sync_dwm_thumbnail()?;
                        }
                        if session.minibar_visible {
                            session.refresh_minibar(d2d, true)?;
                        }
                    }
                }
            }
        }

        Ok(commands)
    }

    /// Tears down any active PiP session when `target_hwnd` is destroyed externally (`EVENT_OBJECT_DESTROY`).
    pub fn on_target_destroyed(&mut self, target_hwnd: HwndId, registry: &mut WindowStateRegistry) {
        self.session_order.retain(|&id| id != target_hwnd);
        if let Some(mut session) = self.sessions.remove(&target_hwnd) {
            session.teardown_windows();
            debug!(
                module = MODULE_NAME,
                action = "on_target_destroyed",
                target_hwnd = target_hwnd.as_i64(),
                "Cleaned up PiP host, mini-bar, and DWM thumbnail for destroyed target window"
            );
        }
        registry.on_window_destroyed(target_hwnd);
    }

    /// Destroys all active PiP windows (unregistering DWM thumbnails first) and restores every
    /// valid PiP-hidden source window back to its pre-PiP screen placement.
    pub fn shutdown_all(&mut self, registry: &mut WindowStateRegistry) {
        self.hide_minibar_tooltip();
        self.tooltip_window = None;
        let targets: Vec<HwndId> = self.sessions.keys().copied().collect();
        for target_hwnd in targets {
            let _ = self.exit_pip_internal(target_hwnd, false, registry);
        }
    }

    fn create_pip_session(
        &mut self,
        _d2d: &mut D2dContext,
        target_hwnd: HwndId,
        initial_crop: Option<NormalizedCropRect>,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        if !is_valid_window(target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        // Snapshot extended frame bounds, DPI, and monitor work area BEFORE keep-alive hiding moves the source window!
        let initial_placement_rect = get_extended_frame_bounds(target_hwnd)?;
        let dpi = get_dpi_for_hwnd(target_hwnd);
        let work_rect = query_work_rect_for_window(target_hwnd);

        let sanitized_crop = initial_crop.map(|mut c| {
            c.clamp();
            c
        });

        let mut host = PipHostWindow::create()?;
        let minibar = LayeredSurfaceWindow::create(PIP_MINIBAR_WINDOW_OPTIONS)?;
        let thumbnail = DwmThumbnailGuard::register(host.hwnd(), hwnd_from_id(target_hwnd))?;
        let source_size = thumbnail.query_source_size(target_hwnd)?;
        let crop_pixel_rect =
            compute_crop_pixel_rect(source_size.0, source_size.1, sanitized_crop.clone());
        let aspect_ratio = sanitize_aspect_ratio(
            (crop_pixel_rect.width().max(1) as f32) / (crop_pixel_rect.height().max(1) as f32),
        );

        let base_rect = compute_initial_pip_base_rect(
            initial_placement_rect,
            aspect_ratio,
            dpi,
            work_rect,
            self.sessions.len(),
        );

        host.update_crop_in_paint_state(sanitized_crop.clone());
        host.set_bounds(base_rect, true)?;
        thumbnail.update_properties(
            crop_pixel_rect,
            base_rect.width(),
            base_rect.height(),
            true,
        )?;

        let should_hide_original = self
            .hide_original_override
            .unwrap_or(config.pip.hide_original_window);
        if should_hide_original {
            registry.enter_pip_keepalive_hide(target_hwnd)?;
        }

        let session = PipSession {
            thumbnail: Some(thumbnail),
            minibar,
            host,
            target_hwnd,
            source_size,
            crop_rect: sanitized_crop,
            crop_pixel_rect,
            aspect_ratio,
            base_rect,
            displayed_rect: base_rect,
            interact_enabled: false,
            frozen: false,
            hide_original_active: should_hide_original,
            hover_zoomed: false,
            pip_alpha: PIP_OPAQUE_ALPHA,
            pip_click_through: false,
            minimized_to_anchor: false,
            minibar_visible: false,
            minibar_layout: None,
            minibar_hovered_btn: None,
            minibar_mouse_inside: false,
            minibar_pressed_btn: None,
            last_minibar_key: None,
            drag_session: None,
            resize_session: None,
            interact_events: VecDeque::new(),
        };

        info!(
            module = MODULE_NAME,
            action = "create_pip_session",
            target_hwnd = target_hwnd.as_i64(),
            pip_hwnd = session.host.hwnd_id().as_i64(),
            hide_original = should_hide_original,
            pip_w = base_rect.width(),
            pip_h = base_rect.height(),
            "Created hardware DWM Picture-in-Picture session"
        );

        self.sessions.insert(target_hwnd, session);
        self.session_order.retain(|&id| id != target_hwnd);
        self.session_order.push(target_hwnd);
        Ok(())
    }

    fn exit_pip_internal(
        &mut self,
        target_hwnd: HwndId,
        activate_target: bool,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<bool> {
        let Some(mut session) = self.sessions.remove(&target_hwnd) else {
            self.session_order.retain(|&id| id != target_hwnd);
            return Ok(false);
        };
        self.session_order.retain(|&id| id != target_hwnd);

        let was_hidden = session.hide_original_active;
        // Unregister DWM thumbnail FIRST, then drop PipMiniBar and PipHostWindow.
        session.teardown_windows();
        drop(session);

        if is_valid_window(target_hwnd) {
            let needs_restore = was_hidden
                || registry
                    .entry(target_hwnd)
                    .is_some_and(|e| e.pip_hidden_active);
            if needs_restore {
                registry.exit_pip_restore(target_hwnd)?;
            }
            if activate_target {
                let _ = activate_restored_target_window(target_hwnd);
            }
        } else {
            registry.on_window_destroyed(target_hwnd);
        }

        info!(
            module = MODULE_NAME,
            action = "exit_pip_session",
            target_hwnd = target_hwnd.as_i64(),
            activate_target,
            "Destroyed PiP session and restored source window state"
        );
        Ok(true)
    }
}

impl Drop for PipManager {
    fn drop(&mut self) {
        for (_, mut session) in self.sessions.drain() {
            session.teardown_windows();
        }
    }
}

fn capture_window_print_surface(target_hwnd: HwndId) -> Win32Result<PremultipliedDibSurface> {
    let raw_rect = get_window_rect_raw(target_hwnd)?;
    let width = raw_rect.width().max(1) as u32;
    let height = raw_rect.height().max(1) as u32;
    let dib = PremultipliedDibSurface::new(PixelSize::new_clamped(width, height))?;

    let raw_hwnd = hwnd_from_id(target_hwnd);
    let ok_full = unsafe { PrintWindow(raw_hwnd, dib.hdc(), PW_RENDERFULLCONTENT_FLAG).as_bool() };
    if !ok_full {
        let _ = unsafe { PrintWindow(raw_hwnd, dib.hdc(), PW_DEFAULT_FLAG) };
    }
    unsafe {
        let _ = GdiFlush();
    }

    Ok(dib)
}

#[must_use]
fn sanitize_aspect_ratio(aspect: f32) -> f32 {
    if aspect.is_finite() && aspect > 0.01 {
        aspect.clamp(0.05, 20.0)
    } else {
        16.0 / 9.0
    }
}

#[must_use]
fn compute_pip_width_limits(dpi: u32, work_rect: RectI32) -> (i32, i32) {
    let min_w = scale_dip_to_px(PIP_MIN_WIDTH_DIP, dpi).max(64);
    let work_max = if work_rect.width() > 0 {
        ((work_rect.width() as f32) * PIP_WORK_AREA_MAX_WIDTH_RATIO).round() as i32
    } else {
        scale_dip_to_px(1200.0, dpi)
    };
    let max_w = work_max.max(min_w);
    (min_w, max_w)
}

#[must_use]
fn compute_initial_pip_base_rect(
    source_bounds: RectI32,
    aspect_ratio: f32,
    dpi: u32,
    work_rect: RectI32,
    cascade_index: usize,
) -> RectI32 {
    let (hard_min_w, hard_max_w) = compute_pip_width_limits(dpi, work_rect);
    let default_min_w =
        scale_dip_to_px(PIP_DEFAULT_MIN_WIDTH_DIP, dpi).clamp(hard_min_w, hard_max_w);
    let default_max_w =
        scale_dip_to_px(PIP_DEFAULT_MAX_WIDTH_DIP, dpi).clamp(default_min_w, hard_max_w);

    let desired_w =
        ((source_bounds.width().max(1) as f32) * PIP_DEFAULT_WIDTH_RATIO).round() as i32;
    let mut pip_w = desired_w.clamp(default_min_w, default_max_w);
    let mut pip_h = ((pip_w as f32) / aspect_ratio).round().max(1.0) as i32;

    let max_h = (((work_rect.height().max(240) as f32) * PIP_WORK_AREA_MAX_HEIGHT_RATIO).round()
        as i32)
        .max(64);
    if pip_h > max_h {
        pip_h = max_h;
        pip_w = ((pip_h as f32) * aspect_ratio).round().max(1.0) as i32;
    }

    let margin = scale_dip_to_px(PIP_DOCK_MARGIN_DIP, dpi).max(8);
    let cascade_step = scale_dip_to_px(PIP_CASCADE_STEP_DIP, dpi).max(12);
    let slot = (cascade_index % 6) as i32;

    let raw_x = work_rect
        .right
        .saturating_sub(margin)
        .saturating_sub(pip_w)
        .saturating_sub(slot.saturating_mul(cascade_step));
    let raw_y = work_rect
        .bottom
        .saturating_sub(margin)
        .saturating_sub(pip_h)
        .saturating_sub(slot.saturating_mul(cascade_step));

    let (x, y) = clamp_rect_top_left(raw_x, raw_y, pip_w, pip_h, work_rect);
    RectI32::new(x, y, x.saturating_add(pip_w), y.saturating_add(pip_h))
}

#[must_use]
const fn corner_point_of_rect(rect: RectI32, corner: PipCorner) -> (i32, i32) {
    match corner {
        PipCorner::TopLeft => (rect.left, rect.top),
        PipCorner::TopRight => (rect.right, rect.top),
        PipCorner::BottomLeft => (rect.left, rect.bottom),
        PipCorner::BottomRight => (rect.right, rect.bottom),
    }
}

#[must_use]
fn query_work_rect_for_window(hwnd: HwndId) -> RectI32 {
    get_monitor_bounds_for_hwnd(hwnd)
        .map(|m| m.work_rect)
        .unwrap_or_else(|_| get_virtual_screen_bounds())
}

#[must_use]
fn resolve_clamp_bounds_for_point(px: i32, py: i32, primary_work_rect: RectI32) -> RectI32 {
    if primary_work_rect.contains_point(px, py) {
        primary_work_rect
    } else {
        let vscreen = get_virtual_screen_bounds();
        if vscreen.width() > 0 && vscreen.height() > 0 {
            vscreen
        } else {
            primary_work_rect
        }
    }
}

#[must_use]
fn clamp_rect_top_left(x: i32, y: i32, width: i32, height: i32, bounds: RectI32) -> (i32, i32) {
    if bounds.width() <= 0 || bounds.height() <= 0 {
        return (x, y);
    }
    let max_x = bounds.right.saturating_sub(width).max(bounds.left);
    let max_y = bounds.bottom.saturating_sub(height).max(bounds.top);
    (x.clamp(bounds.left, max_x), y.clamp(bounds.top, max_y))
}

fn activate_restored_target_window(target_hwnd: HwndId) -> bool {
    if !is_valid_window(target_hwnd) {
        return false;
    }

    let raw_target = hwnd_from_id(target_hwnd);
    unsafe {
        if is_window_minimized(target_hwnd) {
            let _ = ShowWindow(raw_target, SW_RESTORE);
        }

        let fg_hwnd = GetForegroundWindow();
        let current_tid = GetCurrentThreadId();
        let fg_tid = if !fg_hwnd.0.is_null() {
            GetWindowThreadProcessId(fg_hwnd, None)
        } else {
            0
        };
        let target_tid = GetWindowThreadProcessId(raw_target, None);

        let attached_fg = if fg_tid != 0 && fg_tid != current_tid {
            AttachThreadInput(current_tid, fg_tid, true).as_bool()
        } else {
            false
        };
        let attached_target =
            if target_tid != 0 && target_tid != current_tid && target_tid != fg_tid {
                AttachThreadInput(current_tid, target_tid, true).as_bool()
            } else {
                false
            };

        let _ = SetWindowPos(raw_target, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = BringWindowToTop(raw_target);
        let activated = SetForegroundWindow(raw_target).as_bool();

        if attached_target {
            let _ = AttachThreadInput(current_tid, target_tid, false);
        }
        if attached_fg {
            let _ = AttachThreadInput(current_tid, fg_tid, false);
        }

        activated
    }
}

#[must_use]
fn compute_minibar_layout(pip_rect: RectI32, dpi: u32) -> MiniBarLayout {
    let effective_dpi = if dpi == 0 { BASE_DPI } else { dpi };
    let wide_enough = pip_rect.width() >= scale_dip_to_px(168.0, effective_dpi);

    let btn_w = scale_dip_to_px(if wide_enough { 22.0 } else { 20.0 }, effective_dpi).max(16);
    let btn_h = scale_dip_to_px(20.0, effective_dpi).max(16);
    let gap = scale_dip_to_px(if wide_enough { 3.0 } else { 2.0 }, effective_dpi).max(2);
    let pad_x = scale_dip_to_px(if wide_enough { 6.0 } else { 4.0 }, effective_dpi).max(3);
    let pad_y = scale_dip_to_px(4.0, effective_dpi).max(2);

    let total_w = pad_x * 2 + btn_w * 6 + gap * 5;
    let total_h = pad_y * 2 + btn_h;

    let mut button_client_rects = [RectI32::default(); 6];
    for (idx, slot) in button_client_rects.iter_mut().enumerate() {
        let bx = pad_x + (idx as i32) * (btn_w + gap);
        *slot = RectI32::new(bx, pad_y, bx + btn_w, pad_y + btn_h);
    }

    let center_x = pip_rect.left.saturating_add(pip_rect.width() / 2);
    let raw_x = center_x.saturating_sub(total_w / 2);
    let raw_y = pip_rect
        .top
        .saturating_add(scale_dip_to_px(PIP_MINIBAR_TOP_INSET_DIP, effective_dpi).max(2));

    let vscreen = get_virtual_screen_bounds();
    let (sx, sy) = clamp_rect_top_left(raw_x, raw_y, total_w, total_h, vscreen);

    MiniBarLayout {
        dpi: effective_dpi,
        size: PixelSize::new_clamped(total_w as u32, total_h as u32),
        screen_rect: RectI32::new(
            sx,
            sy,
            sx.saturating_add(total_w),
            sy.saturating_add(total_h),
        ),
        button_client_rects,
    }
}

#[must_use]
fn hit_test_minibar_button(
    layout: &MiniBarLayout,
    client_x: i32,
    client_y: i32,
) -> Option<PipMiniBarButton> {
    PipMiniBarButton::ALL
        .into_iter()
        .find(|&btn| layout.button_client_rects[btn.index()].contains_point(client_x, client_y))
}

fn create_solid_brush(
    rt: &ID2D1DCRenderTarget,
    color: D2D1_COLOR_F,
) -> Win32Result<ID2D1SolidColorBrush> {
    unsafe { rt.CreateSolidColorBrush(&color, None) }.map_err(|source| Win32Error::WinApi {
        context: "ID2D1DCRenderTarget::CreateSolidColorBrush(PipMiniBar)",
        source,
    })
}

fn draw_minibar_frame(
    rt: &ID2D1DCRenderTarget,
    layout: &MiniBarLayout,
    key: MiniBarCacheKey,
) -> Win32Result<()> {
    unsafe {
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }

    let dpi = layout.dpi;
    let w = layout.size.width as f32;
    let h = layout.size.height as f32;
    let stroke_1dp = scale_dip_to_px_f32(1.0, dpi).max(1.0);
    let icon_stroke = scale_dip_to_px_f32(1.45, dpi).max(1.2);

    let bg_brush = create_solid_brush(rt, d2d_color_rgba(0x11, 0x18, 0x27, 0.92))?;
    let border_brush = create_solid_brush(rt, d2d_color_rgba(0x4B, 0x55, 0x63, 0.88))?;
    let hover_brush = create_solid_brush(rt, d2d_color_rgba(0x37, 0x41, 0x51, 0.92))?;
    let close_hover_brush = create_solid_brush(rt, d2d_color_rgba(0xDC, 0x26, 0x26, 0.92))?;
    let active_brush = create_solid_brush(rt, d2d_color_rgba(0x3B, 0x82, 0xF6, 0.95))?;
    let fg_brush = create_solid_brush(rt, d2d_color_rgba(0xF9, 0xFA, 0xFB, 0.96))?;
    let badge_brush = create_solid_brush(rt, d2d_color_rgba(0x38, 0xBD, 0xF8, 1.0))?;

    let half_border = stroke_1dp * 0.5;
    let capsule_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: half_border,
            top: half_border,
            right: (w - half_border).max(half_border + 1.0),
            bottom: (h - half_border).max(half_border + 1.0),
        },
        radiusX: h * 0.5,
        radiusY: h * 0.5,
    };

    unsafe {
        rt.FillRoundedRectangle(&capsule_rr, &bg_brush);
        rt.DrawRoundedRectangle(&capsule_rr, &border_brush, stroke_1dp, None);
    }

    let pill_radius = scale_dip_to_px_f32(5.0, dpi).max(3.0);

    for btn in PipMiniBarButton::ALL {
        let rc = layout.button_client_rects[btn.index()];
        let btn_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rc.left as f32,
                top: rc.top as f32,
                right: rc.right as f32,
                bottom: rc.bottom as f32,
            },
            radiusX: pill_radius,
            radiusY: pill_radius,
        };

        let is_active = match btn {
            PipMiniBarButton::Interact => key.interact_enabled,
            PipMiniBarButton::Freeze => key.frozen,
            PipMiniBarButton::GhostOpacity => key.ghost_translucent || key.pip_click_through,
            PipMiniBarButton::Restore | PipMiniBarButton::Crop | PipMiniBarButton::Close => false,
        };
        let is_hovered = key.hovered_button == Some(btn);

        if is_active {
            unsafe {
                rt.FillRoundedRectangle(&btn_rr, &active_brush);
            }
        } else if is_hovered {
            let fill = if btn == PipMiniBarButton::Close {
                &close_hover_brush
            } else {
                &hover_brush
            };
            unsafe {
                rt.FillRoundedRectangle(&btn_rr, fill);
            }
        }

        let cx = (rc.left + rc.right) as f32 * 0.5;
        let cy = (rc.top + rc.bottom) as f32 * 0.5;
        let r = ((rc.width().min(rc.height())) as f32 * 0.28).max(3.5);

        draw_minibar_vector_icon(
            rt,
            btn,
            cx,
            cy,
            r,
            icon_stroke,
            key.pip_click_through,
            &fg_brush,
            &badge_brush,
        );
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_minibar_vector_icon(
    rt: &ID2D1DCRenderTarget,
    btn: PipMiniBarButton,
    cx: f32,
    cy: f32,
    r: f32,
    stroke: f32,
    pip_click_through: bool,
    fg: &ID2D1SolidColorBrush,
    badge: &ID2D1SolidColorBrush,
) {
    unsafe {
        match btn {
            PipMiniBarButton::Restore => {
                let box_rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - r,
                        top: cy - r * 0.7,
                        right: cx + r * 0.7,
                        bottom: cy + r,
                    },
                    radiusX: 1.5,
                    radiusY: 1.5,
                };
                rt.DrawRoundedRectangle(&box_rr, fg, stroke, None);
                let tip = D2D_POINT_2F {
                    x: cx + r,
                    y: cy - r,
                };
                rt.DrawLine(D2D_POINT_2F { x: cx, y: cy }, tip, fg, stroke, None);
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + r * 0.35,
                        y: cy - r,
                    },
                    tip,
                    fg,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + r,
                        y: cy - r * 0.35,
                    },
                    tip,
                    fg,
                    stroke,
                    None,
                );
            }
            PipMiniBarButton::Interact => {
                let p_top = D2D_POINT_2F {
                    x: cx - r * 0.55,
                    y: cy - r,
                };
                let p_bot = D2D_POINT_2F {
                    x: cx - r * 0.55,
                    y: cy + r * 0.85,
                };
                let p_mid = D2D_POINT_2F {
                    x: cx - r * 0.05,
                    y: cy + r * 0.35,
                };
                let p_right = D2D_POINT_2F {
                    x: cx + r * 0.75,
                    y: cy + r * 0.25,
                };
                rt.DrawLine(p_top, p_bot, fg, stroke, None);
                rt.DrawLine(p_bot, p_mid, fg, stroke, None);
                rt.DrawLine(p_mid, p_right, fg, stroke, None);
                rt.DrawLine(p_right, p_top, fg, stroke, None);
            }
            PipMiniBarButton::Crop => {
                // Top-left L bracket + bottom-right overlapping L bracket
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx - r * 0.65,
                        y: cy - r,
                    },
                    D2D_POINT_2F {
                        x: cx - r * 0.65,
                        y: cy + r * 0.65,
                    },
                    fg,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx - r * 0.65,
                        y: cy + r * 0.65,
                    },
                    D2D_POINT_2F {
                        x: cx + r,
                        y: cy + r * 0.65,
                    },
                    fg,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx - r,
                        y: cy - r * 0.65,
                    },
                    D2D_POINT_2F {
                        x: cx + r * 0.65,
                        y: cy - r * 0.65,
                    },
                    fg,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + r * 0.65,
                        y: cy - r * 0.65,
                    },
                    D2D_POINT_2F {
                        x: cx + r * 0.65,
                        y: cy + r,
                    },
                    fg,
                    stroke,
                    None,
                );
            }
            PipMiniBarButton::Freeze => {
                // Pause bars representing frozen static frame
                let dx = r * 0.48;
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx - dx,
                        y: cy - r * 0.85,
                    },
                    D2D_POINT_2F {
                        x: cx - dx,
                        y: cy + r * 0.85,
                    },
                    fg,
                    stroke * 1.25,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + dx,
                        y: cy - r * 0.85,
                    },
                    D2D_POINT_2F {
                        x: cx + dx,
                        y: cy + r * 0.85,
                    },
                    fg,
                    stroke * 1.25,
                    None,
                );
            }
            PipMiniBarButton::GhostOpacity => {
                let c1 = D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: cx - r * 0.3,
                        y: cy - r * 0.15,
                    },
                    radiusX: r * 0.68,
                    radiusY: r * 0.68,
                };
                let c2 = D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: cx + r * 0.3,
                        y: cy + r * 0.2,
                    },
                    radiusX: r * 0.68,
                    radiusY: r * 0.68,
                };
                rt.DrawEllipse(&c1, fg, stroke, None);
                rt.DrawEllipse(&c2, fg, stroke, None);

                if pip_click_through {
                    let dot = D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: cx + r * 0.85,
                            y: cy - r * 0.85,
                        },
                        radiusX: (stroke * 1.2).max(1.8),
                        radiusY: (stroke * 1.2).max(1.8),
                    };
                    rt.FillEllipse(&dot, badge);
                }
            }
            PipMiniBarButton::Close => {
                let d = r * 0.78;
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx - d,
                        y: cy - d,
                    },
                    D2D_POINT_2F {
                        x: cx + d,
                        y: cy + d,
                    },
                    fg,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx + d,
                        y: cy - d,
                    },
                    D2D_POINT_2F {
                        x: cx - d,
                        y: cy + d,
                    },
                    fg,
                    stroke,
                    None,
                );
            }
        }
    }
}

const fn unpack_signed_lparam_xy(lparam: LPARAM) -> (i32, i32) {
    let raw = lparam.0 as usize;
    let x = (raw & 0xFFFF) as u16 as i16 as i32;
    let y = ((raw >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

const fn unpack_wheel_delta(wparam: WPARAM) -> i16 {
    ((wparam.0 >> 16) & 0xFFFF) as u16 as i16
}

fn query_module_hinstance() -> Win32Result<HINSTANCE> {
    let module =
        unsafe { GetModuleHandleW(PCWSTR::null()) }.map_err(|source| Win32Error::WinApi {
            context: "GetModuleHandleW(PipHostWindow)",
            source,
        })?;
    Ok(HINSTANCE(module.0))
}

fn register_pip_host_window_class(hinstance: HINSTANCE, class_wide: &[u16]) -> Win32Result<()> {
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(pip_host_wnd_proc),
        hInstance: hinstance,
        hCursor: cursor,
        lpszClassName: PCWSTR(class_wide.as_ptr()),
        ..Default::default()
    };

    let atom = unsafe { RegisterClassW(&wc) };
    if atom == 0 {
        let last_err = unsafe { GetLastError() };
        if last_err != ERROR_CLASS_ALREADY_EXISTS {
            return Err(Win32Error::WinApi {
                context: "RegisterClassW(LumaPane.PipHost)",
                source: WinError::from_win32(),
            });
        }
    }
    Ok(())
}

fn register_pip_host_tls(hwnd: HWND) {
    let key = hwnd.0 as isize;
    let _dropped_outside = PIP_HOST_STATES.try_with(|cell| {
        cell.try_borrow_mut()
            .ok()
            .and_then(|mut map| map.insert(key, PipHostTlsEntry::default()))
    });
    drop(_dropped_outside);
}

fn unregister_pip_host_tls(hwnd: HWND) {
    let key = hwnd.0 as isize;
    let _dropped_outside = PIP_HOST_STATES.try_with(|cell| {
        cell.try_borrow_mut()
            .ok()
            .and_then(|mut map| map.remove(&key))
    });
    drop(_dropped_outside);
}

fn record_pip_host_event(hwnd: HWND, event: PipHostInputEvent) {
    let key = hwnd.0 as isize;
    let _ = PIP_HOST_STATES.try_with(|cell| {
        if let Ok(mut map) = cell.try_borrow_mut() {
            if let Some(entry) = map.get_mut(&key) {
                entry.push_bounded(event);
            }
        }
    });
}

fn handle_pip_host_mouse_move(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let (x, y) = unpack_signed_lparam_xy(lparam);
    let key = hwnd.0 as isize;
    let mut should_arm_leave = false;

    let _ = PIP_HOST_STATES.try_with(|cell| {
        if let Ok(mut map) = cell.try_borrow_mut() {
            if let Some(entry) = map.get_mut(&key) {
                entry.push_bounded(PipHostInputEvent::MouseMove {
                    x,
                    y,
                    key_flags: wparam.0,
                });
                if !entry.tracking_mouse_leave {
                    entry.tracking_mouse_leave = true;
                    should_arm_leave = true;
                }
            }
        }
    });

    if should_arm_leave {
        let mut tme = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        if unsafe { TrackMouseEvent(&mut tme) }.is_err() {
            let _ = PIP_HOST_STATES.try_with(|cell| {
                if let Ok(mut map) = cell.try_borrow_mut() {
                    if let Some(entry) = map.get_mut(&key) {
                        entry.tracking_mouse_leave = false;
                    }
                }
            });
        }
    }
}

fn handle_pip_host_mouse_leave(hwnd: HWND) {
    let key = hwnd.0 as isize;
    let _ = PIP_HOST_STATES.try_with(|cell| {
        if let Ok(mut map) = cell.try_borrow_mut() {
            if let Some(entry) = map.get_mut(&key) {
                entry.tracking_mouse_leave = false;
                entry.push_bounded(PipHostInputEvent::MouseLeave);
            }
        }
    });
}

struct PaintGuard<'a> {
    hwnd: HWND,
    ps: &'a PAINTSTRUCT,
    hdc: HDC,
}

impl<'a> PaintGuard<'a> {
    fn begin(hwnd: HWND, ps: &'a mut PAINTSTRUCT) -> Self {
        let hdc = unsafe { BeginPaint(hwnd, ps) };
        Self { hwnd, ps, hdc }
    }

    fn hdc(&self) -> Option<HDC> {
        if self.hdc.is_invalid() || self.hdc.0.is_null() {
            None
        } else {
            Some(self.hdc)
        }
    }
}

impl Drop for PaintGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = EndPaint(self.hwnd, self.ps);
        }
    }
}

struct OwnedBrush(HBRUSH);

impl OwnedBrush {
    fn solid(color: COLORREF) -> Option<Self> {
        let brush = unsafe { CreateSolidBrush(color) };
        if brush.is_invalid() || brush.0.is_null() {
            None
        } else {
            Some(Self(brush))
        }
    }

    fn raw(&self) -> HBRUSH {
        self.0
    }
}

impl Drop for OwnedBrush {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.0 .0));
            }
        }
    }
}

fn handle_pip_host_paint(hwnd: HWND) -> LRESULT {
    let mut ps = PAINTSTRUCT::default();
    let paint_guard = PaintGuard::begin(hwnd, &mut ps);
    let Some(hdc) = paint_guard.hdc() else {
        return LRESULT(0);
    };

    let mut client_rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut client_rc) };
    let dst_w = client_rc.right.saturating_sub(client_rc.left).max(1);
    let dst_h = client_rc.bottom.saturating_sub(client_rc.top).max(1);

    let key = hwnd.0 as isize;
    let paint_snapshot: Option<(
        bool,
        Option<NormalizedCropRect>,
        Option<Rc<PremultipliedDibSurface>>,
    )> = PIP_HOST_STATES
        .try_with(|cell| {
            cell.try_borrow().ok().and_then(|map| {
                map.get(&key).map(|entry| {
                    (
                        entry.frozen,
                        entry.crop_rect.clone(),
                        entry.frozen_surface.clone(),
                    )
                })
            })
        })
        .ok()
        .flatten();

    let mut painted_frozen = false;
    if let Some((true, ref crop_rect, Some(ref dib))) = paint_snapshot {
        let sz = dib.size();
        let crop_px = compute_crop_pixel_rect(sz.width as i32, sz.height as i32, crop_rect.clone());
        unsafe {
            let _ = SetStretchBltMode(hdc, HALFTONE);
            let _ = SetBrushOrgEx(hdc, 0, 0, None);
            let _ = StretchBlt(
                hdc,
                0,
                0,
                dst_w,
                dst_h,
                dib.hdc(),
                crop_px.left,
                crop_px.top,
                crop_px.width(),
                crop_px.height(),
                SRCCOPY,
            );
        }
        painted_frozen = true;
    }

    if !painted_frozen {
        if let Some(brush) = OwnedBrush::solid(PIP_BACKDROP_COLORREF) {
            unsafe {
                let _ = FillRect(hdc, &client_rc, brush.raw());
            }
        }
    }

    drop(paint_guard);
    drop(paint_snapshot);
    LRESULT(0)
}

fn handle_pip_host_set_cursor(hwnd: HWND, lparam: LPARAM) -> Option<LRESULT> {
    let hit_area = (lparam.0 as usize & 0xFFFF) as u32;
    if hit_area != HTCLIENT {
        return None;
    }

    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return None;
    }
    let Ok(win_rc) = get_window_rect_raw(id_from_hwnd(hwnd)) else {
        return None;
    };

    let cx = pt.x.saturating_sub(win_rc.left);
    let cy = pt.y.saturating_sub(win_rc.top);
    let dpi = get_dpi_for_hwnd(id_from_hwnd(hwnd));
    let cursor_id = match hit_test_pip_corner(win_rc.width(), win_rc.height(), cx, cy, dpi) {
        Some(PipCorner::TopLeft | PipCorner::BottomRight) => IDC_SIZENWSE,
        Some(PipCorner::TopRight | PipCorner::BottomLeft) => IDC_SIZENESW,
        None => IDC_ARROW,
    };

    if let Ok(hcursor) = unsafe { LoadCursorW(None, cursor_id) } {
        unsafe {
            let _ = SetCursor(hcursor);
        }
        return Some(LRESULT(1));
    }
    None
}

unsafe extern "system" fn pip_host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match catch_unwind(AssertUnwindSafe(|| {
        pip_host_wnd_proc_inner(hwnd, msg, wparam, lparam)
    })) {
        Ok(result) => result,
        Err(_) => {
            warn!(
                module = MODULE_NAME,
                action = "pip_wnd_proc_panic",
                msg,
                "Caught panic inside PipHost WndProc; suppressing unwind across FFI boundary"
            );
            LRESULT(0)
        }
    }
}

fn pip_host_allows_keyboard_activate(hwnd: HWND) -> bool {
    let key = hwnd.0 as isize;
    PIP_HOST_STATES
        .try_with(|cell| {
            cell.try_borrow()
                .ok()
                .and_then(|map| map.get(&key).map(|e| e.allow_keyboard_activate))
                .unwrap_or(false)
        })
        .unwrap_or(false)
}

fn is_cursor_in_pip_corner_now(hwnd: HWND) -> bool {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return false;
    }
    let Ok(win_rc) = get_window_rect_raw(id_from_hwnd(hwnd)) else {
        return false;
    };
    let cx = pt.x.saturating_sub(win_rc.left);
    let cy = pt.y.saturating_sub(win_rc.top);
    let dpi = get_dpi_for_hwnd(id_from_hwnd(hwnd));
    hit_test_pip_corner(win_rc.width(), win_rc.height(), cx, cy, dpi).is_some()
}

fn set_pip_host_noactivate_flag(hwnd: HWND, noactivate: bool) {
    let current_bits = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as usize;
    let mandatory_bits = (WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST).0 as usize;
    let noactivate_bit = WS_EX_NOACTIVATE.0 as usize;
    let mut next_bits = current_bits | mandatory_bits;
    if noactivate {
        next_bits |= noactivate_bit;
    } else {
        next_bits &= !noactivate_bit;
    }
    if next_bits != current_bits {
        unsafe {
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_bits as isize);
        }
    }
}

fn pip_host_wnd_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => {
            if pip_host_allows_keyboard_activate(hwnd) && !is_cursor_in_pip_corner_now(hwnd) {
                set_pip_host_noactivate_flag(hwnd, false);
                LRESULT(MA_ACTIVATE as isize)
            } else {
                LRESULT(MA_NOACTIVATE as isize)
            }
        }
        WM_KILLFOCUS => {
            set_pip_host_noactivate_flag(hwnd, true);
            LRESULT(0)
        }
        WM_NCACTIVATE => LRESULT(1),
        WM_ACTIVATE => LRESULT(0),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => handle_pip_host_paint(hwnd),
        WM_SETCURSOR => {
            if let Some(res) = handle_pip_host_set_cursor(hwnd, lparam) {
                res
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_MOUSEMOVE => {
            handle_pip_host_mouse_move(hwnd, wparam, lparam);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            handle_pip_host_mouse_leave(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = unpack_signed_lparam_xy(lparam);
            if pip_host_allows_keyboard_activate(hwnd) {
                let mut client_rc = RECT::default();
                let _ = unsafe { GetClientRect(hwnd, &mut client_rc) };
                let dpi = get_dpi_for_hwnd(id_from_hwnd(hwnd));
                let on_corner = hit_test_pip_corner(
                    client_rc.right.saturating_sub(client_rc.left),
                    client_rc.bottom.saturating_sub(client_rc.top),
                    x,
                    y,
                    dpi,
                )
                .is_some();
                if !on_corner {
                    set_pip_host_noactivate_flag(hwnd, false);
                    unsafe {
                        let _ = SetFocus(hwnd);
                    }
                }
            }
            record_pip_host_event(
                hwnd,
                PipHostInputEvent::MouseDown {
                    button: OverlayMouseButton::Left,
                    x,
                    y,
                    key_flags: wparam.0,
                },
            );
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = unpack_signed_lparam_xy(lparam);
            record_pip_host_event(
                hwnd,
                PipHostInputEvent::MouseUp {
                    button: OverlayMouseButton::Left,
                    x,
                    y,
                    key_flags: wparam.0,
                },
            );
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let (x, y) = unpack_signed_lparam_xy(lparam);
            record_pip_host_event(
                hwnd,
                PipHostInputEvent::MouseDown {
                    button: OverlayMouseButton::Right,
                    x,
                    y,
                    key_flags: wparam.0,
                },
            );
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = unpack_signed_lparam_xy(lparam);
            record_pip_host_event(
                hwnd,
                PipHostInputEvent::MouseUp {
                    button: OverlayMouseButton::Right,
                    x,
                    y,
                    key_flags: wparam.0,
                },
            );
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            let (x, y) = unpack_signed_lparam_xy(lparam);
            record_pip_host_event(
                hwnd,
                PipHostInputEvent::MouseDown {
                    button: OverlayMouseButton::Middle,
                    x,
                    y,
                    key_flags: wparam.0,
                },
            );
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            let (x, y) = unpack_signed_lparam_xy(lparam);
            record_pip_host_event(
                hwnd,
                PipHostInputEvent::MouseUp {
                    button: OverlayMouseButton::Middle,
                    x,
                    y,
                    key_flags: wparam.0,
                },
            );
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = unpack_wheel_delta(wparam);
            let key_flags = (wparam.0 & 0xFFFF) as u16;
            let (x_screen, y_screen) = unpack_signed_lparam_xy(lparam);
            record_pip_host_event(
                hwnd,
                PipHostInputEvent::MouseWheel {
                    delta,
                    key_flags,
                    x_screen,
                    y_screen,
                },
            );
            LRESULT(0)
        }
        WM_CHAR | WM_IME_CHAR => {
            record_pip_host_event(
                hwnd,
                PipHostInputEvent::Char {
                    ch_utf16: (wparam.0 & 0xFFFF) as u16,
                    repeat_and_flags: lparam.0,
                },
            );
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            record_pip_host_event(
                hwnd,
                PipHostInputEvent::KeyDown {
                    vk: (wparam.0 & 0xFFFF) as u16,
                    scan_and_flags: lparam.0,
                },
            );
            LRESULT(0)
        }
        WM_KEYUP | WM_SYSKEYUP => {
            record_pip_host_event(
                hwnd,
                PipHostInputEvent::KeyUp {
                    vk: (wparam.0 & 0xFFFF) as u16,
                    scan_and_flags: lparam.0,
                },
            );
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            record_pip_host_event(hwnd, PipHostInputEvent::CaptureLost);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            unregister_pip_host_tls(hwnd);
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_pixel_rect_handles_non_finite_and_tiny_sources() {
        let rc = compute_crop_pixel_rect(
            1,
            1,
            Some(NormalizedCropRect {
                x: f32::NAN,
                y: f32::INFINITY,
                width: -2.0,
                height: 0.0,
            }),
        );
        assert_eq!(rc, RectI32::new(0, 0, 1, 1));
    }

    #[test]
    fn corner_resize_clamps_to_min_and_max_widths() {
        let start = RectI32::new(300, 300, 500, 400); // 200x100, aspect 2.0
        let shrunk = compute_aspect_locked_corner_resize(
            start,
            PipCorner::BottomRight,
            310,
            305,
            2.0,
            140,
            600,
        );
        assert_eq!((shrunk.width(), shrunk.height()), (140, 70));

        let grown = compute_aspect_locked_corner_resize(
            start,
            PipCorner::TopRight,
            2000,
            -500,
            2.0,
            140,
            600,
        );
        assert_eq!((grown.left, grown.bottom), (300, 400));
        assert_eq!((grown.width(), grown.height()), (600, 300));
    }
}
