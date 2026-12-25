use std::collections::{HashMap, VecDeque};

use lumapane_core::{
    HwndId, NormalizedCropRect, RectI32,
};
use lumapane_win32::{
    get_dpi_for_hwnd,
    Win32Result,
};
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Storage::Xps::PRINT_WINDOW_FLAGS;
use windows::Win32::UI::WindowsAndMessaging::HWND_TOPMOST;

use crate::d2d::{D2dContext, PixelSize};
use crate::layered_hwnd::{
    LayeredSurfaceWindow, LayeredWindowOptions, OverlayMouseButton,
    MAX_INPUT_QUEUE_CAPACITY,
};


use super::geometry::compute_minibar_layout;
use super::render::draw_minibar_frame;
use super::{DwmThumbnailGuard, PipHostWindow};

pub(super) const MODULE_NAME: &str = "overlay::pip";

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

pub(super) const PIP_OPAQUE_ALPHA: u8 = 255;
pub(super) const PIP_DEFAULT_WIDTH_RATIO: f32 = 0.36;
pub(super) const PIP_WORK_AREA_MAX_WIDTH_RATIO: f32 = 0.90;
pub(super) const PIP_WORK_AREA_MAX_HEIGHT_RATIO: f32 = 0.85;
pub(super) const PIP_DOCK_MARGIN_DIP: f32 = 20.0;
pub(super) const PIP_CASCADE_STEP_DIP: f32 = 28.0;
pub(super) const PIP_MINIBAR_TOP_INSET_DIP: f32 = 6.0;

/// `#111827` dark backdrop painted behind the live DWM thumbnail (`COLORREF` is `0x00BBGGRR`).
pub(super) const PIP_BACKDROP_COLORREF: COLORREF = COLORREF(0x0027_1811);

pub(super) const PW_RENDERFULLCONTENT_FLAG: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
pub(super) const PW_DEFAULT_FLAG: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(0);

pub(super) const PIP_MINIBAR_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: PIP_MINIBAR_CLASS_SUFFIX,
    click_through: false,
    topmost: true,
    exclude_from_capture: false,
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
    pub(super) const fn index(self) -> usize {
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

#[derive(Debug, Clone, Copy)]
pub(super) struct PipDragSession {
    pub(super) press_screen_x: i32,
    pub(super) press_screen_y: i32,
    pub(super) grab_base_offset_x: i32,
    pub(super) grab_base_offset_y: i32,
    pub(super) dragging: bool,
    pub(super) latest_origin: Option<(i32, i32)>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct PipResizeSession {
    pub(super) corner: PipCorner,
    pub(super) start_rect: RectI32,
    pub(super) corner_offset_x: i32,
    pub(super) corner_offset_y: i32,
    pub(super) latest_rect: Option<RectI32>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct MiniBarLayout {
    pub(super) dpi: u32,
    pub(super) size: PixelSize,
    pub(super) screen_rect: RectI32,
    pub(super) button_client_rects: [RectI32; 6],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct MiniBarCacheKey {
    pub(super) size: PixelSize,
    pub(super) dpi: u32,
    pub(super) interact_enabled: bool,
    pub(super) frozen: bool,
    pub(super) ghost_translucent: bool,
    pub(super) pip_click_through: bool,
    pub(super) hovered_button: Option<PipMiniBarButton>,
}

pub(super) struct PipSession {
    // Field declaration order matters: `thumbnail` drops FIRST so `DwmUnregisterThumbnail`
    // executes strictly before `minibar` and `host` call `DestroyWindow`.
    pub(super) thumbnail: Option<DwmThumbnailGuard>,
    pub(super) minibar: LayeredSurfaceWindow,
    pub(super) host: PipHostWindow,
    pub(super) target_hwnd: HwndId,
    pub(super) source_size: (i32, i32),
    pub(super) crop_rect: Option<NormalizedCropRect>,
    pub(super) crop_pixel_rect: RectI32,
    pub(super) aspect_ratio: f32,
    pub(super) base_rect: RectI32,
    pub(super) displayed_rect: RectI32,
    pub(super) interact_enabled: bool,
    pub(super) frozen: bool,
    pub(super) hide_original_active: bool,
    pub(super) hover_zoomed: bool,
    pub(super) pip_alpha: u8,
    pub(super) pip_click_through: bool,
    pub(super) minimized_to_anchor: bool,
    pub(super) minibar_visible: bool,
    pub(super) minibar_layout: Option<MiniBarLayout>,
    pub(super) minibar_hovered_btn: Option<PipMiniBarButton>,
    pub(super) minibar_mouse_inside: bool,
    pub(super) minibar_pressed_btn: Option<(OverlayMouseButton, PipMiniBarButton)>,
    pub(super) last_minibar_key: Option<MiniBarCacheKey>,
    pub(super) drag_session: Option<PipDragSession>,
    pub(super) resize_session: Option<PipResizeSession>,
    pub(super) interact_events: VecDeque<PipHostInputEvent>,
}

impl PipSession {
    pub(super) fn snapshot(&self) -> PipSessionSnapshot {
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

    pub(super) fn push_interact_event(&mut self, event: PipHostInputEvent) {
        if self.interact_events.len() >= MAX_INPUT_QUEUE_CAPACITY {
            let _ = self.interact_events.pop_front();
        }
        self.interact_events.push_back(event);
    }

    pub(super) fn sync_dwm_thumbnail(&self) -> Win32Result<()> {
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

    pub(super) fn hide_minibar(&mut self) {
        if self.minibar_visible || self.minibar.is_visible() {
            let _ = self.minibar.hide();
        }
        self.minibar_visible = false;
        self.minibar_hovered_btn = None;
        self.minibar_mouse_inside = false;
        self.minibar_pressed_btn = None;
    }

    pub(super) fn refresh_minibar(&mut self, d2d: &mut D2dContext, show: bool) -> Win32Result<()> {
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

    pub(super) fn teardown_windows(&mut self) {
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

pub(super) enum PendingMiniBarAction {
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
pub(super) const PIP_MINIBAR_TOOLTIP_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "PipMiniBarTooltip",
    click_through: true,
    topmost: true,
    exclude_from_capture: false,
};

pub(super) const fn pip_minibar_tooltip_label(btn: PipMiniBarButton) -> &'static str {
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
    pub(super) sessions: HashMap<HwndId, PipSession>,
    pub(super) session_order: Vec<HwndId>,
    pub(super) hide_original_override: Option<bool>,
    pub(super) tooltip_window: Option<LayeredSurfaceWindow>,
    pub(super) tooltip_hover_target: Option<(HwndId, PipMiniBarButton)>,
    pub(super) tooltip_hover_started_ms: Option<u64>,
    pub(super) tooltip_visible_text: Option<String>,
    pub(super) tooltip_screen_rect: Option<RectI32>,
}
