//! High-FPS hardware Picture-in-Picture (`LumaPane.PipHost`) and top mini-control bar
//! (`LumaPane.PipMiniBar`) subsystem.
//!
//! Combines zero-copy `DwmRegisterThumbnail` hardware live composition (with normalized `rcSource`
//! region cropping), `PrintWindow` static freeze-frame snapshots, non-`SW_HIDE` original window
//! keep-alive hiding delegated strictly to [`lumapane_win32::WindowStateRegistry`], 4-corner
//! aspect-ratio-locked resizing, non-interact hover temporary zoom, Direct2D vector mini-controls,
//! per-PiP independent ghost opacity / click-through rescue, and desktop batch macros.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::mem::size_of;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

use lumapane_core::{
    HwndId, NormalizedCropRect, RectI32,
};
use lumapane_win32::{
    get_dpi_for_hwnd, get_window_rect_raw, id_from_hwnd, is_valid_window,
    is_window_visible, is_windows_11_or_newer, Win32Error,
    Win32Result,
};
use tracing::warn;
use windows::core::{Error as WinError, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, SetLastError, BOOL, COLORREF, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND,
    LPARAM, LRESULT, POINT, RECT, WIN32_ERROR, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmSetWindowAttribute,
    DwmUnregisterThumbnail, DwmUpdateThumbnailProperties, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
    DWM_TNP_RECTSOURCE, DWM_TNP_VISIBLE, DWM_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect,
    SetBrushOrgEx, SetStretchBltMode, StretchBlt, UpdateWindow, HALFTONE, HBRUSH, HDC, HGDIOBJ,
    PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, GetWindowLongPtrW, LoadCursorW, RegisterClassW,
    SetCursor, SetLayeredWindowAttributes, SetWindowDisplayAffinity,
    SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HTCLIENT, HWND_TOPMOST,
    IDC_ARROW, IDC_SIZENESW, IDC_SIZENWSE, LWA_ALPHA, MA_ACTIVATE, MA_NOACTIVATE, SWP_FRAMECHANGED,
    SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_ERASEBKGND,
    WM_IME_CHAR, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCACTIVATE, WM_NCDESTROY,
    WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::d2d::PremultipliedDibSurface;
use crate::layered_hwnd::{
    OverlayMouseButton,
    MAX_INPUT_QUEUE_CAPACITY,
};


#[path = "pip/geometry.rs"]
mod geometry;
#[path = "pip/manager.rs"]
mod manager;
#[path = "pip/render.rs"]
mod render;
#[path = "pip/tick.rs"]
mod tick;
#[path = "pip/types.rs"]
mod types;

pub use geometry::{
    compute_aspect_locked_corner_resize, compute_crop_pixel_rect, compute_hover_zoom_rect,
    hit_test_pip_corner,
};
pub use types::{
    PipCommand, PipCorner, PipHostInputEvent, PipManager, PipMiniBarButton, PipSessionSnapshot,
    PIP_CORNER_HIT_SIZE_DIP, PIP_DEFAULT_MAX_WIDTH_DIP, PIP_DEFAULT_MIN_WIDTH_DIP,
    PIP_DRAG_THRESHOLD_DIP, PIP_GHOST_ALPHA, PIP_HOST_CLASS_NAME, PIP_MINIBAR_CLASS_SUFFIX,
    PIP_MIN_WIDTH_DIP, PIP_RESCUE_TOP_ZONE_DIP,
};

use types::{MODULE_NAME, PIP_BACKDROP_COLORREF, PIP_OPAQUE_ALPHA};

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
    exclude_from_capture: bool,
}

impl PipHostWindow {
    /// Registers `"LumaPane.PipHost"` (idempotent) and creates a hidden non-activating popup window
    /// configured with `SetLayeredWindowAttributes(..., 255, LWA_ALPHA)`, configurable display
    /// capture affinity, and Windows 11 `DWMWCP_ROUND` hardware rounded corners.
    pub fn create_with_capture_exclusion(exclude_from_capture: bool) -> Win32Result<Self> {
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

        let affinity = if exclude_from_capture {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        if let Err(err) = unsafe { SetWindowDisplayAffinity(hwnd, affinity) } {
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
            exclude_from_capture,
        })
    }

    /// Registers `"LumaPane.PipHost"` (idempotent) and creates a hidden capturable (`WDA_NONE`)
    /// PiP host window.
    pub fn create() -> Win32Result<Self> {
        Self::create_with_capture_exclusion(false)
    }

    /// Returns `true` when `WDA_EXCLUDEFROMCAPTURE` is currently active on this `PipHostWindow`.
    #[must_use]
    pub const fn is_excluded_from_capture(&self) -> bool {
        self.exclude_from_capture
    }

    /// Applies `WDA_EXCLUDEFROMCAPTURE` (when `exclude == true`) or `WDA_NONE` on this `PipHostWindow`.
    pub fn set_exclude_from_capture(&mut self, exclude: bool) -> Win32Result<()> {
        if self.exclude_from_capture == exclude {
            return Ok(());
        }
        if !is_valid_window(self.hwnd_id()) {
            return Err(Win32Error::InvalidWindow(self.hwnd_id()));
        }
        let affinity = if exclude {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        unsafe { SetWindowDisplayAffinity(self.hwnd, affinity) }.map_err(|source| {
            Win32Error::WinApi {
                context: "SetWindowDisplayAffinity(LumaPane.PipHost)",
                source,
            }
        })?;
        self.exclude_from_capture = exclude;
        Ok(())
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
#[path = "pip/tests.rs"]
mod tests;
