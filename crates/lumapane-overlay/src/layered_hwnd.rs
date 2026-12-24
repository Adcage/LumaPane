//! Non-activating Win32 layered window (`UpdateLayeredWindow`) with re-entrancy-safe input queue.
//!
//! All windows created by [`LayeredSurfaceWindow`] enforce:
//! - Class name prefixed with [`LUMAPANE_OVERLAY_CLASS_PREFIX`] (`"LumaPane."`), ensuring
//!   [`lumapane_win32::is_eligible_target_window`] always ignores LumaPane's own overlays;
//! - Base style `WS_POPUP` and mandatory extended styles `WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`;
//! - `WM_MOUSEACTIVATE` returning `MA_NOACTIVATE` (`3`) so clicking interactive overlays
//!   (toolbars, sub-panels, anchors, crop selectors) never steals foreground focus;
//! - Strict isolation: only mutates its own owned `LumaPane.*` `HWND`, never external user windows.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::mem::size_of;
use std::panic::{catch_unwind, AssertUnwindSafe};

use lumapane_core::{CoreError, HwndId};
use lumapane_win32::{
    id_from_hwnd, is_valid_window, is_window_visible, Win32Error, Win32Result,
    LUMAPANE_OVERLAY_CLASS_PREFIX,
};
use tracing::{debug, trace, warn};
use windows::core::{Error as WinError, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, SetLastError, COLORREF, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM,
    LRESULT, POINT, SIZE, WIN32_ERROR, WPARAM,
};
use windows::Win32::Graphics::Direct2D::ID2D1DCRenderTarget;
use windows::Win32::Graphics::DirectWrite::IDWriteFactory;
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, HDC};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW, RegisterClassW,
    SetCursor, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, UpdateLayeredWindow,
    GWL_EXSTYLE, HTCLIENT, IDC_ARROW, IDC_HAND, MA_NOACTIVATE, SWP_FRAMECHANGED, SWP_HIDEWINDOW,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, ULW_ALPHA,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WINDOW_EX_STYLE, WM_ACTIVATE, WM_CAPTURECHANGED,
    WM_ERASEBKGND, WM_HOTKEY, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCACTIVATE, WM_NCDESTROY, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::d2d::{D2dContext, PixelSize, PremultipliedDibSurface};

const MODULE_NAME: &str = "overlay::layered_hwnd";

/// Maximum unread input events buffered per [`LayeredSurfaceWindow`] before oldest events drop.
pub const MAX_INPUT_QUEUE_CAPACITY: usize = 256;

const MAX_WIN32_CLASS_NAME_LEN: usize = 256;

/// Creation parameters for [`LayeredSurfaceWindow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayeredWindowOptions {
    /// Class suffix combined with `"LumaPane."` (e.g. `"TopmostBorder"` -> `"LumaPane.TopmostBorder"`),
    /// or a full literal class name already starting with `"LumaPane."`.
    pub class_suffix: &'static str,
    /// When `true`, adds `WS_EX_TRANSPARENT` so mouse input passes straight through to windows below.
    pub click_through: bool,
    /// When `true`, adds `WS_EX_TOPMOST` on creation.
    pub topmost: bool,
    /// When `true`, applies `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)`.
    pub exclude_from_capture: bool,
}

impl Default for LayeredWindowOptions {
    fn default() -> Self {
        Self {
            class_suffix: "LayeredOverlay",
            click_through: true,
            topmost: true,
            exclude_from_capture: false,
        }
    }
}

/// Mouse button reported in interactive overlay click events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OverlayMouseButton {
    /// Primary (left) mouse button.
    Left,
    /// Secondary (right) mouse button.
    Right,
    /// Middle (wheel) mouse button.
    Middle,
}

/// Cursor shape displayed when the pointer hovers over an interactive [`LayeredSurfaceWindow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OverlayCursorKind {
    /// Standard system arrow cursor (`IDC_ARROW`).
    #[default]
    Arrow,
    /// Clickable pointing-hand cursor (`IDC_HAND`).
    Hand,
}

/// Non-activating input or timer event captured by a [`LayeredSurfaceWindow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayeredInputEvent {
    /// Pointer moved inside the overlay client area (automatically arms `TrackMouseEvent(TME_LEAVE)`).
    MouseMove {
        /// Signed client-area X physical pixel coordinate.
        x: i32,
        /// Signed client-area Y physical pixel coordinate.
        y: i32,
    },
    /// Pointer left the overlay client area (`WM_MOUSELEAVE`).
    MouseLeave,
    /// Mouse button pressed at signed client coordinates.
    MouseDown {
        /// Pressed button.
        button: OverlayMouseButton,
        /// Signed client-area X physical pixel coordinate.
        x: i32,
        /// Signed client-area Y physical pixel coordinate.
        y: i32,
    },
    /// Mouse button released at signed client coordinates.
    MouseUp {
        /// Released button.
        button: OverlayMouseButton,
        /// Signed client-area X physical pixel coordinate.
        x: i32,
        /// Signed client-area Y physical pixel coordinate.
        y: i32,
    },
    /// Mouse wheel rotated over the overlay window.
    MouseWheel {
        /// Signed wheel delta (multiples of `WHEEL_DELTA = 120`).
        delta: i16,
        /// Signed virtual-screen X physical pixel coordinate.
        x_screen: i32,
        /// Signed virtual-screen Y physical pixel coordinate.
        y_screen: i32,
    },
    /// Win32 timer fired on this overlay `HWND`.
    Timer {
        /// Timer identifier (`WPARAM`).
        timer_id: usize,
    },
    /// Win32 mouse capture was lost (`WM_CAPTURECHANGED`).
    CaptureLost,
    /// Scoped Win32 hotkey fired (`WM_HOTKEY`).
    HotKey {
        /// Registered hotkey identifier from `wParam`.
        id: i32,
    },
}

#[derive(Default)]
struct WindowInputState {
    events: VecDeque<LayeredInputEvent>,
    tracking_mouse_leave: bool,
    cursor: OverlayCursorKind,
}

impl WindowInputState {
    fn push_bounded(&mut self, event: LayeredInputEvent) {
        if self.events.len() >= MAX_INPUT_QUEUE_CAPACITY {
            let _ = self.events.pop_front();
        }
        self.events.push_back(event);
    }
}

thread_local! {
    static OVERLAY_INPUT_STATES: RefCell<HashMap<isize, WindowInputState>> =
        RefCell::new(HashMap::new());
}

/// Owned non-activating layered overlay `HWND` backed by `UpdateLayeredWindow` and an optional reusable DIB.
pub struct LayeredSurfaceWindow {
    hwnd: HWND,
    pos_px: (i32, i32),
    size_px: Option<PixelSize>,
    visible: bool,
    click_through: bool,
    exclude_from_capture: bool,
    dib: Option<PremultipliedDibSurface>,
}

impl LayeredSurfaceWindow {
    /// Registers the `"LumaPane.<suffix>"` window class (idempotent) and creates a hidden non-activating popup `HWND`.
    pub fn create(options: LayeredWindowOptions) -> Win32Result<Self> {
        let full_class_name = resolve_overlay_class_name(options.class_suffix)?;
        let class_wide: Vec<u16> = full_class_name
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        let hinstance = query_module_hinstance()?;
        register_overlay_window_class(hinstance, &class_wide)?;

        let mut ex_style = mandatory_overlay_ex_style();
        if options.click_through {
            ex_style |= WS_EX_TRANSPARENT;
        }
        if options.topmost {
            ex_style |= WS_EX_TOPMOST;
        }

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
            context: "CreateWindowExW(LayeredSurfaceWindow)",
            source,
        })?;

        register_input_state(hwnd);

        let mut window = Self {
            hwnd,
            pos_px: (0, 0),
            size_px: None,
            visible: false,
            click_through: options.click_through,
            exclude_from_capture: false,
            dib: None,
        };

        if options.exclude_from_capture {
            window.set_exclude_from_capture(true)?;
        }

        debug!(
            module = MODULE_NAME,
            action = "create_layered_window",
            hwnd = window.hwnd_id().as_i64(),
            class_name = %full_class_name,
            click_through = options.click_through,
            topmost = options.topmost,
            exclude_from_capture = options.exclude_from_capture,
            "Created non-activating layered overlay window"
        );

        Ok(window)
    }

    /// Returns the raw Win32 `HWND` of this owned overlay window.
    #[must_use]
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Returns the platform-neutral [`HwndId`] of this owned overlay window.
    #[must_use]
    pub fn hwnd_id(&self) -> HwndId {
        id_from_hwnd(self.hwnd)
    }

    /// Returns the last committed or translated top-left screen position in physical pixels.
    #[must_use]
    pub fn position_px(&self) -> (i32, i32) {
        self.pos_px
    }

    /// Returns the last committed physical pixel size, or `None` before the first [`Self::commit_dib`].
    #[must_use]
    pub fn size_px(&self) -> Option<PixelSize> {
        self.size_px
    }

    /// Returns `true` if this overlay window is currently visible on screen.
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.visible && is_window_visible(self.hwnd_id())
    }

    /// Returns `true` when `WS_EX_TRANSPARENT` click-through mode is enabled on this overlay.
    #[must_use]
    pub fn is_click_through(&self) -> bool {
        self.click_through
    }

    /// Returns `true` when `WDA_EXCLUDEFROMCAPTURE` display affinity is active on this overlay.
    #[must_use]
    pub fn is_excluded_from_capture(&self) -> bool {
        self.exclude_from_capture
    }

    /// Returns a reference to the internally cached [`PremultipliedDibSurface`], if allocated via [`Self::render_and_commit`].
    #[must_use]
    pub fn dib(&self) -> Option<&PremultipliedDibSurface> {
        self.dib.as_ref()
    }

    /// Drains all buffered [`LayeredInputEvent`]s captured since the previous drain in FIFO order.
    #[must_use]
    pub fn drain_input_events(&self) -> Vec<LayeredInputEvent> {
        let key = self.hwnd.0 as isize;
        let mut drained = Vec::new();
        let _ = OVERLAY_INPUT_STATES.try_with(|cell| {
            if let Ok(mut map) = cell.try_borrow_mut() {
                if let Some(state) = map.get_mut(&key) {
                    drained.extend(state.events.drain(..));
                }
            }
        });
        drained
    }

    /// Captures Win32 mouse input to this overlay `HWND` so fast drags outside window bounds continue receiving `WM_MOUSEMOVE` and `WM_LBUTTONUP`.
    pub fn begin_mouse_capture(&self) {
        if !self.hwnd.is_invalid() && !self.hwnd.0.is_null() {
            unsafe {
                let _ = SetCapture(self.hwnd);
            }
        }
    }

    /// Releases Win32 mouse capture if this overlay `HWND` currently owns capture.
    pub fn end_mouse_capture(&self) {
        if !self.hwnd.is_invalid() && !self.hwnd.0.is_null() {
            unsafe {
                if GetCapture() == self.hwnd {
                    let _ = ReleaseCapture();
                }
            }
        }
    }

    /// Updates the Win32 cursor shape shown by `WM_SETCURSOR` while the pointer hovers this surface.
    pub fn set_cursor(&self, cursor: OverlayCursorKind) {
        let key = self.hwnd.0 as isize;
        let _ = OVERLAY_INPUT_STATES.try_with(|cell| {
            if let Ok(mut map) = cell.try_borrow_mut() {
                if let Some(state) = map.get_mut(&key) {
                    state.cursor = cursor;
                }
            }
        });
    }

    /// Returns the configured [`OverlayCursorKind`] for this surface.
    #[must_use]
    pub fn cursor(&self) -> OverlayCursorKind {
        query_window_cursor(self.hwnd)
    }

    /// Toggles `WS_EX_TRANSPARENT` on **this owned overlay `HWND`** while preserving
    /// `WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`.
    pub fn set_click_through(&mut self, click_through: bool) -> Win32Result<()> {
        self.ensure_valid_hwnd()?;

        let current_bits = unsafe { GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) } as usize;
        let mandatory_bits = mandatory_overlay_ex_style().0 as usize;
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
                    context: "SetWindowLongPtrW(LayeredSurfaceWindow::GWL_EXSTYLE)",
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
                context: "SetWindowPos(set_click_through)",
                source,
            })?;
        }

        self.click_through = click_through;
        Ok(())
    }

    /// Applies `WDA_EXCLUDEFROMCAPTURE` (when `exclude == true`) or `WDA_NONE` on this owned overlay `HWND`.
    pub fn set_exclude_from_capture(&mut self, exclude: bool) -> Win32Result<()> {
        self.ensure_valid_hwnd()?;

        let affinity = if exclude {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };

        unsafe { SetWindowDisplayAffinity(self.hwnd, affinity) }.map_err(|source| {
            Win32Error::WinApi {
                context: "SetWindowDisplayAffinity",
                source,
            }
        })?;

        self.exclude_from_capture = exclude;
        Ok(())
    }

    /// Uploads a 32-bit premultiplied BGRA [`PremultipliedDibSurface`] to DWM via `UpdateLayeredWindow`,
    /// optionally updating Z-order (`insert_after`) and window visibility (`show`) without stealing focus.
    pub fn commit_dib(
        &mut self,
        dib: &PremultipliedDibSurface,
        x: i32,
        y: i32,
        master_alpha: u8,
        insert_after: Option<HWND>,
        show: bool,
    ) -> Win32Result<()> {
        self.ensure_valid_hwnd()?;

        let size = dib.size();
        let dst_pt = POINT { x, y };
        let win_size = SIZE {
            cx: size.width as i32,
            cy: size.height as i32,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: master_alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };

        unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                HDC::default(),
                Some(&raw const dst_pt),
                Some(&raw const win_size),
                dib.hdc(),
                Some(&raw const src_pt),
                COLORREF(0),
                Some(&raw const blend),
                ULW_ALPHA,
            )
        }
        .map_err(|source| Win32Error::WinApi {
            context: "UpdateLayeredWindow",
            source,
        })?;

        self.pos_px = (x, y);
        self.size_px = Some(size);

        let currently_visible = is_window_visible(self.hwnd_id());
        if insert_after.is_some() || show != currently_visible {
            let mut flags = SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE;
            let after_hwnd = match insert_after {
                Some(after) => after,
                None => {
                    flags |= SWP_NOZORDER;
                    HWND::default()
                }
            };
            if show && !currently_visible {
                flags |= SWP_SHOWWINDOW;
            } else if !show && currently_visible {
                flags |= SWP_HIDEWINDOW;
            }

            unsafe { SetWindowPos(self.hwnd, after_hwnd, 0, 0, 0, 0, flags) }.map_err(
                |source| Win32Error::WinApi {
                    context: "SetWindowPos(commit_dib)",
                    source,
                },
            )?;
        }

        self.visible = show;
        Ok(())
    }

    /// Resizes or reuses the window's internal [`PremultipliedDibSurface`], renders a Direct2D frame
    /// via [`D2dContext::render_to_dib`], and commits it via [`Self::commit_dib`].
    #[allow(clippy::too_many_arguments)]
    pub fn render_and_commit<F>(
        &mut self,
        d2d: &mut D2dContext,
        x: i32,
        y: i32,
        size: PixelSize,
        master_alpha: u8,
        insert_after: Option<HWND>,
        show: bool,
        draw_fn: F,
    ) -> Win32Result<()>
    where
        F: FnOnce(&ID2D1DCRenderTarget, &IDWriteFactory, PixelSize) -> Win32Result<()>,
    {
        self.ensure_valid_hwnd()?;

        let mut dib = match self.dib.take() {
            Some(mut existing) => {
                if let Err(err) = existing.ensure_size(size) {
                    self.dib = Some(existing);
                    return Err(err);
                }
                existing
            }
            None => PremultipliedDibSurface::new(size)?,
        };

        if let Err(render_err) = d2d.render_to_dib(&mut dib, draw_fn) {
            self.dib = Some(dib);
            return Err(render_err);
        }

        let commit_res = self.commit_dib(&dib, x, y, master_alpha, insert_after, show);
        self.dib = Some(dib);
        commit_res
    }

    /// Zero-pixel-redraw fast path: translates `(x, y)` (and optional Z-order / visibility) via
    /// `SetWindowPos` alone without invoking Direct2D or `UpdateLayeredWindow`.
    pub fn move_without_redraw(
        &mut self,
        x: i32,
        y: i32,
        insert_after: Option<HWND>,
        show: bool,
    ) -> Win32Result<()> {
        self.ensure_valid_hwnd()?;

        let currently_visible = is_window_visible(self.hwnd_id());
        let mut flags = SWP_NOSIZE | SWP_NOACTIVATE;
        let after_hwnd = match insert_after {
            Some(after) => after,
            None => {
                flags |= SWP_NOZORDER;
                HWND::default()
            }
        };

        if show && !currently_visible {
            flags |= SWP_SHOWWINDOW;
        } else if !show && currently_visible {
            flags |= SWP_HIDEWINDOW;
        }

        unsafe { SetWindowPos(self.hwnd, after_hwnd, x, y, 0, 0, flags) }.map_err(|source| {
            Win32Error::WinApi {
                context: "SetWindowPos(move_without_redraw)",
                source,
            }
        })?;

        self.pos_px = (x, y);
        self.visible = show;
        trace!(
            module = MODULE_NAME,
            action = "move_without_redraw",
            hwnd = self.hwnd_id().as_i64(),
            x,
            y,
            show,
            "Translated layered window via 0-pixel SetWindowPos fast path"
        );
        Ok(())
    }

    /// Hides the overlay window without activating or altering position, size, or Z-order.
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
            context: "SetWindowPos(hide)",
            source,
        })?;

        self.visible = false;
        Ok(())
    }

    fn ensure_valid_hwnd(&self) -> Win32Result<()> {
        let id = self.hwnd_id();
        if !is_valid_window(id) {
            return Err(Win32Error::InvalidWindow(id));
        }
        Ok(())
    }
}

impl Drop for LayeredSurfaceWindow {
    fn drop(&mut self) {
        unregister_input_state(self.hwnd);
        if is_valid_window(self.hwnd_id()) {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

const fn mandatory_overlay_ex_style() -> WINDOW_EX_STYLE {
    WINDOW_EX_STYLE(WS_EX_LAYERED.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0)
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

fn resolve_overlay_class_name(class_suffix: &str) -> Win32Result<String> {
    let trimmed = class_suffix.trim();
    if trimmed.is_empty()
        || trimmed == LUMAPANE_OVERLAY_CLASS_PREFIX
        || trimmed
            .chars()
            .any(|ch| ch == '\0' || ch.is_control() || ch.is_whitespace())
    {
        return Err(CoreError::Validation {
            field: "overlay.classSuffix",
            message: format!("浮层窗口类名后缀 \"{class_suffix}\" 无效"),
        }
        .into());
    }

    let full = if trimmed.starts_with(LUMAPANE_OVERLAY_CLASS_PREFIX) {
        trimmed.to_string()
    } else {
        format!("{LUMAPANE_OVERLAY_CLASS_PREFIX}{trimmed}")
    };

    if !full.starts_with(LUMAPANE_OVERLAY_CLASS_PREFIX)
        || full.encode_utf16().count() > MAX_WIN32_CLASS_NAME_LEN
    {
        return Err(CoreError::Validation {
            field: "overlay.classSuffix",
            message: format!("浮层窗口类名 \"{full}\" 超出 Win32 长度限制或缺少 LumaPane. 前缀"),
        }
        .into());
    }

    Ok(full)
}

fn query_module_hinstance() -> Win32Result<HINSTANCE> {
    let module =
        unsafe { GetModuleHandleW(PCWSTR::null()) }.map_err(|source| Win32Error::WinApi {
            context: "GetModuleHandleW",
            source,
        })?;
    Ok(HINSTANCE(module.0))
}

fn register_overlay_window_class(hinstance: HINSTANCE, class_wide: &[u16]) -> Win32Result<()> {
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(overlay_wnd_proc),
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
                context: "RegisterClassW(LayeredSurfaceWindow)",
                source: WinError::from_win32(),
            });
        }
    }
    Ok(())
}

fn register_input_state(hwnd: HWND) {
    let key = hwnd.0 as isize;
    let _ = OVERLAY_INPUT_STATES.try_with(|cell| {
        if let Ok(mut map) = cell.try_borrow_mut() {
            map.insert(key, WindowInputState::default());
        }
    });
}

fn unregister_input_state(hwnd: HWND) {
    let key = hwnd.0 as isize;
    let _ = OVERLAY_INPUT_STATES.try_with(|cell| {
        if let Ok(mut map) = cell.try_borrow_mut() {
            map.remove(&key);
        }
    });
}

fn record_input_event(hwnd: HWND, event: LayeredInputEvent) {
    let key = hwnd.0 as isize;
    let _ = OVERLAY_INPUT_STATES.try_with(|cell| {
        if let Ok(mut map) = cell.try_borrow_mut() {
            if let Some(state) = map.get_mut(&key) {
                state.push_bounded(event);
            }
        }
    });
}

fn query_window_cursor(hwnd: HWND) -> OverlayCursorKind {
    let key = hwnd.0 as isize;
    OVERLAY_INPUT_STATES
        .try_with(|cell| {
            cell.try_borrow()
                .ok()
                .and_then(|map| map.get(&key).map(|state| state.cursor))
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

fn handle_mouse_move(hwnd: HWND, lparam: LPARAM) {
    let (x, y) = unpack_signed_lparam_xy(lparam);
    let key = hwnd.0 as isize;
    let mut should_arm_track_leave = false;

    let _ = OVERLAY_INPUT_STATES.try_with(|cell| {
        if let Ok(mut map) = cell.try_borrow_mut() {
            if let Some(state) = map.get_mut(&key) {
                state.push_bounded(LayeredInputEvent::MouseMove { x, y });
                if !state.tracking_mouse_leave {
                    state.tracking_mouse_leave = true;
                    should_arm_track_leave = true;
                }
            }
        }
    });

    if should_arm_track_leave {
        let mut tme = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        if unsafe { TrackMouseEvent(&mut tme) }.is_err() {
            let _ = OVERLAY_INPUT_STATES.try_with(|cell| {
                if let Ok(mut map) = cell.try_borrow_mut() {
                    if let Some(state) = map.get_mut(&key) {
                        state.tracking_mouse_leave = false;
                    }
                }
            });
        }
    }
}

fn handle_mouse_leave(hwnd: HWND) {
    let key = hwnd.0 as isize;
    let _ = OVERLAY_INPUT_STATES.try_with(|cell| {
        if let Ok(mut map) = cell.try_borrow_mut() {
            if let Some(state) = map.get_mut(&key) {
                state.tracking_mouse_leave = false;
                state.push_bounded(LayeredInputEvent::MouseLeave);
            }
        }
    });
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match catch_unwind(AssertUnwindSafe(|| {
        overlay_wnd_proc_inner(hwnd, msg, wparam, lparam)
    })) {
        Ok(result) => result,
        Err(_) => {
            warn!(
                module = MODULE_NAME,
                action = "wnd_proc_panic",
                msg,
                "Caught panic inside overlay WndProc; suppressing unwind across FFI boundary"
            );
            LRESULT(0)
        }
    }
}

fn overlay_wnd_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCACTIVATE => LRESULT(1),
        WM_ACTIVATE => LRESULT(0),
        WM_ERASEBKGND => LRESULT(1),
        WM_SETCURSOR => {
            let hit_test = (lparam.0 & 0xFFFF) as u32;
            if hit_test == HTCLIENT {
                let cursor_id = match query_window_cursor(hwnd) {
                    OverlayCursorKind::Arrow => IDC_ARROW,
                    OverlayCursorKind::Hand => IDC_HAND,
                };
                if let Ok(hcursor) = unsafe { LoadCursorW(None, cursor_id) } {
                    unsafe {
                        SetCursor(hcursor);
                    }
                    return LRESULT(1);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEMOVE => {
            handle_mouse_move(hwnd, lparam);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            handle_mouse_leave(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = unpack_signed_lparam_xy(lparam);
            record_input_event(
                hwnd,
                LayeredInputEvent::MouseDown {
                    button: OverlayMouseButton::Left,
                    x,
                    y,
                },
            );
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = unpack_signed_lparam_xy(lparam);
            record_input_event(
                hwnd,
                LayeredInputEvent::MouseUp {
                    button: OverlayMouseButton::Left,
                    x,
                    y,
                },
            );
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let (x, y) = unpack_signed_lparam_xy(lparam);
            record_input_event(
                hwnd,
                LayeredInputEvent::MouseDown {
                    button: OverlayMouseButton::Right,
                    x,
                    y,
                },
            );
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = unpack_signed_lparam_xy(lparam);
            record_input_event(
                hwnd,
                LayeredInputEvent::MouseUp {
                    button: OverlayMouseButton::Right,
                    x,
                    y,
                },
            );
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            let (x, y) = unpack_signed_lparam_xy(lparam);
            record_input_event(
                hwnd,
                LayeredInputEvent::MouseDown {
                    button: OverlayMouseButton::Middle,
                    x,
                    y,
                },
            );
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            let (x, y) = unpack_signed_lparam_xy(lparam);
            record_input_event(
                hwnd,
                LayeredInputEvent::MouseUp {
                    button: OverlayMouseButton::Middle,
                    x,
                    y,
                },
            );
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = unpack_wheel_delta(wparam);
            let (x_screen, y_screen) = unpack_signed_lparam_xy(lparam);
            record_input_event(
                hwnd,
                LayeredInputEvent::MouseWheel {
                    delta,
                    x_screen,
                    y_screen,
                },
            );
            LRESULT(0)
        }
        WM_TIMER => {
            record_input_event(hwnd, LayeredInputEvent::Timer { timer_id: wparam.0 });
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            record_input_event(hwnd, LayeredInputEvent::CaptureLost);
            LRESULT(0)
        }
        WM_HOTKEY => {
            record_input_event(
                hwnd,
                LayeredInputEvent::HotKey {
                    id: wparam.0 as i32,
                },
            );
            LRESULT(0)
        }
        WM_NCDESTROY => {
            unregister_input_state(hwnd);
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_overlay_class_name_normalizes_prefix_and_rejects_invalid_suffixes() {
        assert_eq!(
            resolve_overlay_class_name("TopmostBorder").expect("suffix"),
            "LumaPane.TopmostBorder"
        );
        assert_eq!(
            resolve_overlay_class_name("LumaPane.AnchorPill").expect("prefixed"),
            "LumaPane.AnchorPill"
        );
        assert!(resolve_overlay_class_name("").is_err());
        assert!(resolve_overlay_class_name("   ").is_err());
        assert!(resolve_overlay_class_name("LumaPane.").is_err());
        assert!(resolve_overlay_class_name("Bad Space").is_err());
        assert!(resolve_overlay_class_name("Bad\0Null").is_err());
    }

    #[test]
    fn unpack_signed_coordinates_and_wheel_deltas_preserve_extremes() {
        let pack_xy = |x: i16, y: i16| -> LPARAM {
            let lo = (x as u16) as usize;
            let hi = ((y as u16) as usize) << 16;
            LPARAM((hi | lo) as isize)
        };
        assert_eq!(unpack_signed_lparam_xy(pack_xy(-1, -1)), (-1, -1));
        assert_eq!(
            unpack_signed_lparam_xy(pack_xy(i16::MIN, i16::MAX)),
            (i32::from(i16::MIN), i32::from(i16::MAX))
        );
        assert_eq!(
            unpack_wheel_delta(WPARAM(((120u16 as usize) << 16) | 0x0008)),
            120
        );
        assert_eq!(
            unpack_wheel_delta(WPARAM((((-240i16 as u16) as usize) << 16) | 0x0004)),
            -240
        );
    }
}
