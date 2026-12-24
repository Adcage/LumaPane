//! Non-activating top hover toolbar overlay (`LumaPane.HoverToolbar`) and interactive secondary
//! sub-panels (`LumaPane.HoverToolbarSubPanel`).
//!
//! Enforces zero foreground focus theft (`WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE |
//! WS_EX_TOPMOST` and `WM_MOUSEACTIVATE -> MA_NOACTIVATE`), three title-bar trigger modes
//! (`TopEdgeClick`, `CenterArrow`, and `MinimizeButton`), resize-border-tolerant top-edge probing,
//! click-through ghost-window rescue, three frosted palettes (`Dark`, `Light`, `Accent`),
//! Direct2D vector icons, and interactive secondary controls for `Opacity`, `Pip`, and `Glass`.

use lumapane_core::{
    AppConfig, CompiledAppRules, HwndId, RectI32, ToolbarButtonId, ToolbarTheme,
    ToolbarTriggerMode, WindowAction, GLASS_BLUR_MAX_PX, GLASS_BLUR_MIN_PX,
};
use lumapane_win32::{
    alpha_to_percent, get_caption_minimize_rect, get_dpi_for_hwnd, get_extended_frame_bounds,
    get_monitor_bounds_for_hwnd, get_virtual_screen_bounds, get_window_class_name,
    get_window_process_info, get_window_rect_raw, hwnd_from_id, id_from_hwnd,
    is_shell_or_system_blacklisted_class, is_valid_window, is_window_cloaked, is_window_maximized,
    is_window_minimized, is_window_visible, percent_to_alpha, scale_dip_to_px, scale_dip_to_px_f32,
    Win32Error, Win32Result, WindowStateRegistry,
};
use tracing::{debug, trace};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetCursorPos, GetLayeredWindowAttributes, GetTopWindow, GetWindow,
    GetWindowLongPtrW, WindowFromPoint, GA_ROOT, GWL_EXSTYLE, GWL_STYLE, GW_HWNDNEXT,
    GW_HWNDPREV, GW_OWNER, HWND_TOPMOST, LWA_ALPHA, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
    WS_THICKFRAME,
};

use crate::d2d::{d2d_color_rgba, D2dContext, PixelSize};
use crate::layered_hwnd::{
    LayeredInputEvent, LayeredSurfaceWindow, LayeredWindowOptions, OverlayCursorKind,
    OverlayMouseButton,
};

const MODULE_NAME: &str = "overlay::toolbar";
const UI_FONT_FAMILY: &str = "Microsoft YaHei UI";

/// Grace period (`220ms`) keeping the toolbar or sub-panel open during diagonal cursor travel.
pub const TOOLBAR_GRACE_PERIOD_MS: u64 = 220;

/// Hover dwell threshold (`260ms`) before displaying native Direct2D icon tooltips.
pub const TOOLTIP_HOVER_DELAY_MS: u64 = 260;

const SAFE_BRIDGE_MARGIN_DIP: f32 = 12.0;
/// Upward outer tolerance (DIP) covering the Win32/DWM top resize border (`HTTOP`).
pub const TOP_EDGE_OUTER_RESIZE_DIP: f32 = 6.0;
const TOP_EDGE_INNER_HEIGHT_DIP: f32 = 12.0;
const TOP_EDGE_CORNER_GUARD_DIP: f32 = 8.0;
const TOP_EDGE_MIN_SPAN_WIDTH_DIP: f32 = 48.0;
const TOP_EDGE_CUE_WIDTH_DIP: f32 = 42.0;
const TOP_EDGE_CUE_HEIGHT_DIP: f32 = 18.0;
/// Small vertical clearance below `bounds.top` on floating windows so the native top `↕`
/// resize border remains unobstructed while the pull-down tab glides cleanly right underneath.
const TOP_EDGE_CUE_RESIZE_CLEARANCE_DIP: f32 = 3.0;
const TOP_EDGE_CAPSULE_GAP_DIP: f32 = 6.0;
const CUE_SMOOTH_TAU_MS: f32 = 24.0;
const CUE_LEAVE_GRACE_MS: u64 = 120;
const MAX_Z_ORDER_PROBE_STEPS: usize = 1024;
const MIN_BORDERLESS_TOOLBAR_WIDTH_DIP: f32 = 120.0;
const MIN_BORDERLESS_TOOLBAR_HEIGHT_DIP: f32 = 64.0;
/// Minimum half-width (DIP) of the adaptive central top-edge trigger band for `CenterArrow`.
const TRIGGER_CENTER_MIN_HALF_WIDTH_DIP: f32 = 80.0;
/// Fraction of window width covered by the centered `CenterArrow` gliding band (`40%` = `±20%`).
const TRIGGER_CENTER_HALF_WIDTH_NUMERATOR: i32 = 1;
const TRIGGER_CENTER_HALF_WIDTH_DENOMINATOR: i32 = 5;
const MINIMIZE_CAPSULE_GAP_DIP: f32 = 4.0;
const SUBPANEL_GAP_DIP: f32 = 6.0;
const TOOLTIP_GAP_DIP: f32 = 6.0;

const fn uses_clickable_top_edge_cue(mode: ToolbarTriggerMode) -> bool {
    matches!(
        mode,
        ToolbarTriggerMode::TopEdgeClick | ToolbarTriggerMode::CenterArrow
    )
}

const MAIN_TOOLBAR_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "HoverToolbar",
    click_through: false,
    topmost: true,
    exclude_from_capture: false,
};

const SUBPANEL_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "HoverToolbarSubPanel",
    click_through: false,
    topmost: true,
    exclude_from_capture: false,
};

const TRIGGER_CUE_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "HoverToolbarCue",
    click_through: true,
    topmost: true,
    exclude_from_capture: false,
};

const TOOLBAR_TOOLTIP_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "HoverToolbarTooltip",
    click_through: true,
    topmost: true,
    exclude_from_capture: false,
};

/// Emitted command returned by [`HoverToolbarOverlay`] for the Win32 kernel or settings store.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolbarCommand {
    /// Target-window action routed through the Win32 kernel and [`WindowStateRegistry`].
    Window {
        /// Target window handle.
        hwnd: HwndId,
        /// Requested window action.
        action: WindowAction,
    },
    /// Updates global Picture-in-Picture `hide_original_window` preference.
    SetPipHideOriginal(bool),
    /// Updates global frosted-glass blur radius (`0.0..=60.0` px).
    SetGlassBlurRadius(f32),
}

/// Secondary interactive sub-panel category mounted below the main hover toolbar capsule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolbarSubPanelKind {
    /// Opacity slider (`10%..=100%`) and click-through rescue checkbox.
    Opacity,
    /// Picture-in-Picture quick controls (`StartCrop`, `ToggleInteract`, `ToggleHideOriginal`).
    Pip,
    /// Frosted-glass Gaussian blur radius slider (`0.0..=60.0` px).
    Glass,
}

impl ToolbarSubPanelKind {
    /// Maps a main toolbar button to its associated secondary sub-panel kind, if any.
    #[must_use]
    pub const fn for_button(button: ToolbarButtonId) -> Option<Self> {
        match button {
            ToolbarButtonId::Opacity => Some(Self::Opacity),
            ToolbarButtonId::Pip => Some(Self::Pip),
            ToolbarButtonId::Glass => Some(Self::Glass),
            ToolbarButtonId::Dark | ToolbarButtonId::Topmost | ToolbarButtonId::Anchor => None,
        }
    }

    /// Returns the main toolbar button that anchors this sub-panel.
    #[must_use]
    pub const fn anchor_button(self) -> ToolbarButtonId {
        match self {
            Self::Opacity => ToolbarButtonId::Opacity,
            Self::Pip => ToolbarButtonId::Pip,
            Self::Glass => ToolbarButtonId::Glass,
        }
    }
}

/// Clickable row items inside the [`ToolbarSubPanelKind::Pip`] sub-panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PipSubPanelItem {
    /// `"局部裁剪"` (`WindowAction::StartPipCrop`).
    StartCrop,
    /// `"交互模式"` (`WindowAction::TogglePipInteract`).
    ToggleInteract,
    /// `"隐藏原窗"` (`ToolbarCommand::SetPipHideOriginal`).
    ToggleHideOriginal,
}

/// Live per-window overlay subsystem flags combined with [`WindowStateRegistry`] state.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct OverlayFeatureFlags {
    /// Whether an active Picture-in-Picture preview exists for this target window.
    pub pip_active: bool,
    /// Whether interactive input forwarding is active on this window's PiP preview.
    pub pip_interact: bool,
    /// Whether dark-mode shader overlay is active on this target window.
    pub dark_active: bool,
    /// Whether frosted-glass shader overlay is active on this target window.
    pub glass_active: bool,
    /// Whether a desktop floating anchor is active for this target window.
    pub anchor_active: bool,
    /// Live override for `pip.hide_original_window` before host config roundtrip completes.
    pub pip_hide_original_override: Option<bool>,
    /// Live override for `filters.glass_blur_radius` (`2.0..=48.0` px) before host config roundtrip completes.
    pub glass_blur_override: Option<f32>,
}

/// Aggregated live status of the hovered target window rendered by [`HoverToolbarOverlay`].
#[derive(Debug, Clone, PartialEq)]
pub struct ToolbarTargetState {
    /// Whether Always-on-Top is active on the target window.
    pub topmost: bool,
    /// Effective target opacity percentage (`10..=100`).
    pub opacity_percent: u8,
    /// Whether click-through (`WS_EX_TRANSPARENT`) is active on the target window.
    pub click_through: bool,
    /// Whether Picture-in-Picture is active for the target window.
    pub pip_active: bool,
    /// Whether interactive mode is active for the target window's PiP session.
    pub pip_interact: bool,
    /// Whether dark-mode filter is active on the target window.
    pub dark_active: bool,
    /// Whether frosted-glass filter is active on the target window.
    pub glass_active: bool,
    /// Whether a desktop anchor is active for the target window.
    pub anchor_active: bool,
    /// Current `pip.hide_original_window` configuration flag.
    pub pip_hide_original: bool,
    /// Current `filters.glass_blur_radius` (`0.0..=60.0` px).
    pub glass_blur_radius: f32,
}

impl Default for ToolbarTargetState {
    fn default() -> Self {
        Self {
            topmost: false,
            opacity_percent: 100,
            click_through: false,
            pip_active: false,
            pip_interact: false,
            dark_active: false,
            glass_active: false,
            anchor_active: false,
            pip_hide_original: true,
            glass_blur_radius: 18.0,
        }
    }
}

impl ToolbarTargetState {
    /// Builds [`ToolbarTargetState`] from [`WindowStateRegistry`], [`AppConfig`], and [`OverlayFeatureFlags`].
    #[must_use]
    pub fn from_registry_and_overlays(
        hwnd: HwndId,
        config: &AppConfig,
        registry: &WindowStateRegistry,
        overlays: OverlayFeatureFlags,
    ) -> Self {
        let entry = registry.entry(hwnd);
        let topmost = entry.is_some_and(|e| e.topmost_enabled);
        let opacity_percent = entry.map_or(100, |e| {
            if e.opacity_enabled {
                alpha_to_percent(e.target_alpha)
            } else {
                100
            }
        });
        let click_through = entry.is_some_and(|e| e.click_through);
        let pip_active = overlays.pip_active || entry.is_some_and(|e| e.pip_hidden_active);
        let dark_active = overlays.dark_active || entry.is_some_and(|e| e.dark_mode);
        let glass_active = overlays.glass_active || entry.is_some_and(|e| e.glass_mode);
        let anchor_active = overlays.anchor_active || entry.is_some_and(|e| e.manual_anchor);
        let raw_blur = overlays
            .glass_blur_override
            .unwrap_or(config.filters.glass_blur_radius);
        let glass_blur_radius = if raw_blur.is_finite() {
            raw_blur.clamp(GLASS_BLUR_MIN_PX, GLASS_BLUR_MAX_PX)
        } else {
            18.0
        };
        let pip_hide_original = overlays
            .pip_hide_original_override
            .unwrap_or(config.pip.hide_original_window);

        Self {
            topmost,
            opacity_percent,
            click_through,
            pip_active,
            pip_interact: overlays.pip_interact,
            dark_active,
            glass_active,
            anchor_active,
            pip_hide_original,
            glass_blur_radius,
        }
    }

    /// Returns `true` if `button` should render in its active/highlighted pill state.
    #[must_use]
    pub const fn is_button_active(&self, button: ToolbarButtonId) -> bool {
        match button {
            ToolbarButtonId::Pip => self.pip_active,
            ToolbarButtonId::Dark => self.dark_active,
            ToolbarButtonId::Topmost => self.topmost,
            ToolbarButtonId::Anchor => self.anchor_active,
            ToolbarButtonId::Glass => self.glass_active,
            ToolbarButtonId::Opacity => self.opacity_percent < 100 || self.click_through,
        }
    }
}

/// Computes the screen-space trigger hotzone rectangle for `hwnd` under `mode`.
pub fn compute_trigger_hotzone(hwnd: HwndId, mode: ToolbarTriggerMode) -> Win32Result<RectI32> {
    match mode {
        ToolbarTriggerMode::TopEdgeClick => {
            let bounds = get_extended_frame_bounds(hwnd)?;
            let raw = get_window_rect_raw(hwnd).unwrap_or(bounds);
            let dpi = get_dpi_for_hwnd(hwnd);
            let caption_min_left = get_caption_minimize_rect(hwnd).ok().map(|r| r.left);
            Ok(compute_top_edge_hotzone(bounds, raw.top, caption_min_left, dpi))
        }
        ToolbarTriggerMode::CenterArrow => {
            let bounds = get_extended_frame_bounds(hwnd)?;
            let raw = get_window_rect_raw(hwnd).unwrap_or(bounds);
            let dpi = get_dpi_for_hwnd(hwnd);
            let caption_min_left = get_caption_minimize_rect(hwnd).ok().map(|r| r.left);
            let safe_top_edge = compute_top_edge_hotzone(bounds, raw.top, caption_min_left, dpi);
            let mut zone = compute_center_arrow_hotzone(bounds, dpi);
            zone.top = zone.top.min(raw.top);
            zone.left = zone.left.max(safe_top_edge.left);
            zone.right = zone.right.min(safe_top_edge.right).max(zone.left);
            Ok(zone)
        }
        ToolbarTriggerMode::MinimizeButton => get_caption_minimize_rect(hwnd),
    }
}

/// Pure DPI-aware geometry calculation for the `TopEdgeClick` full top-edge trigger hotzone,
/// including upward tolerance for the Win32/DWM top resize border while avoiding caption buttons.
#[must_use]
pub fn compute_top_edge_hotzone(
    bounds: RectI32,
    raw_top: i32,
    caption_minimize_left: Option<i32>,
    dpi: u32,
) -> RectI32 {
    let outer_pad = scale_dip_to_px(TOP_EDGE_OUTER_RESIZE_DIP, dpi).max(6);
    let inner_h = scale_dip_to_px(TOP_EDGE_INNER_HEIGHT_DIP, dpi).max(1);
    let corner_guard = scale_dip_to_px(TOP_EDGE_CORNER_GUARD_DIP, dpi).max(0);
    let min_span = scale_dip_to_px(TOP_EDGE_MIN_SPAN_WIDTH_DIP, dpi).max(16);

    let left = if bounds.width() > corner_guard.saturating_mul(3) {
        bounds.left.saturating_add(corner_guard)
    } else {
        bounds.left
    };
    let default_right = if bounds.width() > corner_guard.saturating_mul(3) {
        bounds.right.saturating_sub(corner_guard)
    } else {
        bounds.right
    };

    let right = match caption_minimize_left {
        Some(min_left)
            if min_left > left.saturating_add(min_span) && min_left <= bounds.right =>
        {
            min_left.min(default_right)
        }
        _ => default_right,
    };

    let top = bounds.top.saturating_sub(outer_pad).min(raw_top);
    let bottom = bounds.top.saturating_add(inner_h).min(bounds.bottom);

    RectI32::new(left, top, right.max(left), bottom.max(top))
}

/// Pure DPI-aware geometry calculation for the `CenterArrow` adaptive central top-edge band,
/// scaling proportionally with window width (~40% centered band, with a DPI-scaled minimum half-width)
/// and including upward outer tolerance for the Win32/DWM top resize border.
#[must_use]
pub fn compute_center_arrow_hotzone(bounds: RectI32, dpi: u32) -> RectI32 {
    let width = bounds.width().max(0);
    let center_x = bounds.left.saturating_add(width / 2);
    let proportional_half =
        width.saturating_mul(TRIGGER_CENTER_HALF_WIDTH_NUMERATOR) / TRIGGER_CENTER_HALF_WIDTH_DENOMINATOR;
    let min_half = scale_dip_to_px(TRIGGER_CENTER_MIN_HALF_WIDTH_DIP, dpi).max(1);
    let half_w = proportional_half.max(min_half);
    let outer_pad = scale_dip_to_px(TOP_EDGE_OUTER_RESIZE_DIP, dpi).max(6);
    let inner_h = scale_dip_to_px(TOP_EDGE_INNER_HEIGHT_DIP, dpi).max(1);

    let left = center_x.saturating_sub(half_w).max(bounds.left);
    let right = center_x.saturating_add(half_w).min(bounds.right);
    let top = bounds.top.saturating_sub(outer_pad);
    let bottom = bounds.top.saturating_add(inner_h).min(bounds.bottom);

    RectI32::new(left, top, right.max(left), bottom.max(top))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ButtonSlot {
    id: ToolbarButtonId,
    client_rect: RectI32,
    screen_rect: RectI32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CapsuleLayout {
    dpi: u32,
    screen_rect: RectI32,
    size: PixelSize,
    buttons: Vec<ButtonSlot>,
}

impl CapsuleLayout {
    fn button_slot(&self, id: ToolbarButtonId) -> Option<&ButtonSlot> {
        self.buttons.iter().find(|slot| slot.id == id)
    }

    fn hit_test_client(&self, x: i32, y: i32) -> Option<ToolbarButtonId> {
        self.buttons
            .iter()
            .find(|slot| slot.client_rect.contains_point(x, y))
            .map(|slot| slot.id)
    }

    fn hit_test_screen(&self, sx: i32, sy: i32) -> Option<ToolbarButtonId> {
        self.buttons
            .iter()
            .find(|slot| slot.screen_rect.contains_point(sx, sy))
            .map(|slot| slot.id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum SubPanelDiscreteControl {
    OpacityClickThrough,
    PipItem(PipSubPanelItem),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SliderDragKind {
    Opacity,
    GlassBlur,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SubPanelControls {
    Opacity {
        slider_hit_client: RectI32,
        track_client: RectI32,
        readout_client: RectI32,
        checkbox_row_client: RectI32,
        checkbox_box_client: RectI32,
    },
    Pip {
        crop_row_client: RectI32,
        interact_row_client: RectI32,
        hide_orig_row_client: RectI32,
    },
    Glass {
        header_label_client: RectI32,
        header_value_client: RectI32,
        slider_hit_client: RectI32,
        track_client: RectI32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SubPanelLayout {
    kind: ToolbarSubPanelKind,
    dpi: u32,
    screen_rect: RectI32,
    size: PixelSize,
    controls: SubPanelControls,
}

impl SubPanelLayout {
    fn to_screen(&self, client: RectI32) -> RectI32 {
        RectI32::new(
            self.screen_rect.left.saturating_add(client.left),
            self.screen_rect.top.saturating_add(client.top),
            self.screen_rect.left.saturating_add(client.right),
            self.screen_rect.top.saturating_add(client.bottom),
        )
    }

    fn slider_track_client(&self) -> Option<RectI32> {
        match &self.controls {
            SubPanelControls::Opacity { track_client, .. }
            | SubPanelControls::Glass { track_client, .. } => Some(*track_client),
            SubPanelControls::Pip { .. } => None,
        }
    }

    fn slider_hit_client(&self) -> Option<(SliderDragKind, RectI32, RectI32)> {
        match &self.controls {
            SubPanelControls::Opacity {
                slider_hit_client,
                track_client,
                ..
            } => Some((SliderDragKind::Opacity, *slider_hit_client, *track_client)),
            SubPanelControls::Glass {
                slider_hit_client,
                track_client,
                ..
            } => Some((SliderDragKind::GlassBlur, *slider_hit_client, *track_client)),
            SubPanelControls::Pip { .. } => None,
        }
    }

    fn hit_test_discrete_client(&self, x: i32, y: i32) -> Option<SubPanelDiscreteControl> {
        match &self.controls {
            SubPanelControls::Opacity {
                checkbox_row_client,
                ..
            } => {
                if checkbox_row_client.contains_point(x, y) {
                    Some(SubPanelDiscreteControl::OpacityClickThrough)
                } else {
                    None
                }
            }
            SubPanelControls::Pip {
                crop_row_client,
                interact_row_client,
                hide_orig_row_client,
            } => {
                if crop_row_client.contains_point(x, y) {
                    Some(SubPanelDiscreteControl::PipItem(PipSubPanelItem::StartCrop))
                } else if interact_row_client.contains_point(x, y) {
                    Some(SubPanelDiscreteControl::PipItem(
                        PipSubPanelItem::ToggleInteract,
                    ))
                } else if hide_orig_row_client.contains_point(x, y) {
                    Some(SubPanelDiscreteControl::PipItem(
                        PipSubPanelItem::ToggleHideOriginal,
                    ))
                } else {
                    None
                }
            }
            SubPanelControls::Glass { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MainCapsuleCacheKey {
    size: PixelSize,
    dpi: u32,
    theme: ToolbarTheme,
    buttons: Vec<(ToolbarButtonId, bool)>,
    hovered_button: Option<ToolbarButtonId>,
    opacity_percent: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SubPanelCacheKey {
    size: PixelSize,
    dpi: u32,
    theme: ToolbarTheme,
    kind: ToolbarSubPanelKind,
    hovered_discrete: Option<SubPanelDiscreteControl>,
    opacity_percent: u8,
    click_through: bool,
    pip_interact: bool,
    pip_hide_original: bool,
    glass_blur_tenths: u16,
}

#[derive(Debug, Clone, Copy)]
struct ToolbarPalette {
    surface_bg: D2D1_COLOR_F,
    surface_border: D2D1_COLOR_F,
    icon_fg: D2D1_COLOR_F,
    muted_fg: D2D1_COLOR_F,
    hover_pill_bg: D2D1_COLOR_F,
    active_pill_bg: D2D1_COLOR_F,
    active_icon_fg: D2D1_COLOR_F,
    track_bg: D2D1_COLOR_F,
    track_fill: D2D1_COLOR_F,
    thumb_fill: D2D1_COLOR_F,
}

impl ToolbarPalette {
    #[must_use]
    fn for_theme(theme: ToolbarTheme) -> Self {
        match theme {
            ToolbarTheme::Dark => Self {
                surface_bg: d2d_color_rgba(0x18, 0x18, 0x1B, 0.92),
                surface_border: d2d_color_rgba(0x3F, 0x3F, 0x46, 0.88),
                icon_fg: d2d_color_rgba(0xF4, 0xF4, 0xF5, 0.96),
                muted_fg: d2d_color_rgba(0xA1, 0xA1, 0xAA, 0.92),
                hover_pill_bg: d2d_color_rgba(0x27, 0x27, 0x2A, 0.92),
                active_pill_bg: d2d_color_rgba(0x3B, 0x82, 0xF6, 0.95),
                active_icon_fg: d2d_color_rgba(0xFF, 0xFF, 0xFF, 1.0),
                track_bg: d2d_color_rgba(0x3F, 0x3F, 0x46, 0.92),
                track_fill: d2d_color_rgba(0x3B, 0x82, 0xF6, 1.0),
                thumb_fill: d2d_color_rgba(0xFF, 0xFF, 0xFF, 1.0),
            },
            ToolbarTheme::Light => Self {
                surface_bg: d2d_color_rgba(0xF8, 0xFA, 0xFC, 0.94),
                surface_border: d2d_color_rgba(0xCB, 0xD5, 0xE1, 0.92),
                icon_fg: d2d_color_rgba(0x1E, 0x29, 0x3B, 0.96),
                muted_fg: d2d_color_rgba(0x47, 0x55, 0x69, 0.92),
                hover_pill_bg: d2d_color_rgba(0xE2, 0xE8, 0xF0, 0.92),
                active_pill_bg: d2d_color_rgba(0x25, 0x63, 0xEB, 0.95),
                active_icon_fg: d2d_color_rgba(0xFF, 0xFF, 0xFF, 1.0),
                track_bg: d2d_color_rgba(0xCB, 0xD5, 0xE1, 0.95),
                track_fill: d2d_color_rgba(0x25, 0x63, 0xEB, 1.0),
                thumb_fill: d2d_color_rgba(0xFF, 0xFF, 0xFF, 1.0),
            },
            ToolbarTheme::Accent => Self {
                surface_bg: d2d_color_rgba(0x1D, 0x4E, 0xD8, 0.93),
                surface_border: d2d_color_rgba(0x93, 0xC5, 0xFD, 0.88),
                icon_fg: d2d_color_rgba(0xEF, 0xF6, 0xFF, 0.96),
                muted_fg: d2d_color_rgba(0xDB, 0xEA, 0xFE, 0.92),
                hover_pill_bg: d2d_color_rgba(0x25, 0x63, 0xEB, 0.88),
                active_pill_bg: d2d_color_rgba(0xFF, 0xFF, 0xFF, 0.28),
                active_icon_fg: d2d_color_rgba(0xFF, 0xFF, 0xFF, 1.0),
                track_bg: d2d_color_rgba(0x1E, 0x3A, 0x8A, 0.88),
                track_fill: d2d_color_rgba(0xFF, 0xFF, 0xFF, 0.95),
                thumb_fill: d2d_color_rgba(0xFF, 0xFF, 0xFF, 1.0),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CueRenderCacheKey {
    size: PixelSize,
    dpi: u32,
    theme: ToolbarTheme,
    interactive: bool,
    hovered: bool,
    pressed: bool,
}

/// Non-activating top hover toolbar overlay and interactive secondary sub-panel controller.
#[derive(Default)]
pub struct HoverToolbarOverlay {
    toolbar_window: Option<LayeredSurfaceWindow>,
    subpanel_window: Option<LayeredSurfaceWindow>,
    trigger_indicator_window: Option<LayeredSurfaceWindow>,
    tooltip_window: Option<LayeredSurfaceWindow>,
    excluded_pid: Option<u32>,
    compiled_rules: Option<CompiledAppRules>,
    dwell_target: Option<HwndId>,
    dwell_started_ms: Option<u64>,
    indicator_screen_rect: Option<RectI32>,
    cue_target: Option<HwndId>,
    cue_anchor_offset_x: Option<i32>,
    cue_display_x: Option<f32>,
    cue_last_tick_ms: Option<u64>,
    cue_leave_started_ms: Option<u64>,
    cue_pressed: bool,
    cue_hovered: bool,
    last_cue_key: Option<CueRenderCacheKey>,
    active_target: Option<HwndId>,
    expanded: bool,
    expanded_anchor_offset_x: Option<i32>,
    expanded_trigger_rect: Option<RectI32>,
    leave_started_ms: Option<u64>,
    active_subpanel: Option<ToolbarSubPanelKind>,
    subpanel_grace_started_ms: Option<u64>,
    capsule_layout: Option<CapsuleLayout>,
    subpanel_layout: Option<SubPanelLayout>,
    last_capsule_key: Option<MainCapsuleCacheKey>,
    last_subpanel_key: Option<SubPanelCacheKey>,
    last_overlay_flags: OverlayFeatureFlags,
    pressed_toolbar_button: Option<ToolbarButtonId>,
    pressed_subpanel_control: Option<SubPanelDiscreteControl>,
    active_drag: Option<SliderDragKind>,
    last_drag_opacity_percent: Option<u8>,
    last_drag_blur_tenths: Option<u16>,
    tooltip_hover_button: Option<ToolbarButtonId>,
    tooltip_hover_started_ms: Option<u64>,
    tooltip_visible_text: Option<String>,
    tooltip_screen_rect: Option<RectI32>,
    capsule_redraws: u64,
    subpanel_redraws: u64,
}

impl HoverToolbarOverlay {
    /// Creates a new collapsed hover toolbar overlay controller with no allocated Win32 surfaces.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Configures process exclusion and compiled app rules used when probing unfocused windows
    /// beneath the cursor so LumaPane's own Settings window and blacklisted apps are skipped.
    pub fn set_rules_filter(
        &mut self,
        excluded_pid: Option<u32>,
        compiled_rules: Option<CompiledAppRules>,
    ) {
        self.excluded_pid = excluded_pid;
        self.compiled_rules = compiled_rules;
    }

    /// Returns `true` when hover toolbar periodic polling should run.
    #[must_use]
    pub fn needs_periodic_tick(&self, config: &AppConfig) -> bool {
        config.hover_toolbar.enabled && config.hover_toolbar.buttons.iter().any(|b| b.visible)
    }

    /// Returns `true` when the clickable top-edge pull-down cue is visible and needs smooth ~60 FPS
    /// (`16ms`) pointer gliding along the window's top edge.
    #[must_use]
    pub fn needs_high_freq_tick(&self) -> bool {
        self.is_clickable_cue_visible()
    }

    /// Queries the current physical screen cursor position via `GetCursorPos` and advances toolbar state.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        foreground_hwnd: Option<HwndId>,
        fullscreen_paused: bool,
        config: &AppConfig,
        registry: &WindowStateRegistry,
        extra_state_fn: impl FnMut(HwndId) -> OverlayFeatureFlags,
    ) -> Win32Result<Vec<ToolbarCommand>> {
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt) }.map_err(|source| Win32Error::WinApi {
            context: "GetCursorPos",
            source,
        })?;
        let left_button_down =
            (unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } as u16 & 0x8000) != 0;

        self.tick_with_cursor_and_buttons(
            d2d,
            now_ms,
            (pt.x, pt.y),
            left_button_down,
            foreground_hwnd,
            fullscreen_paused,
            config,
            registry,
            extra_state_fn,
        )
    }

    /// Advances hover dwell, rendering, sub-panels, and input dispatch for an explicit screen cursor position.
    #[allow(clippy::too_many_arguments)]
    pub fn tick_with_cursor(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        foreground_hwnd: Option<HwndId>,
        fullscreen_paused: bool,
        config: &AppConfig,
        registry: &WindowStateRegistry,
        extra_state_fn: impl FnMut(HwndId) -> OverlayFeatureFlags,
    ) -> Win32Result<Vec<ToolbarCommand>> {
        self.tick_with_cursor_and_buttons(
            d2d,
            now_ms,
            cursor_screen,
            false,
            foreground_hwnd,
            fullscreen_paused,
            config,
            registry,
            extra_state_fn,
        )
    }

    /// Advances hover dwell, clickable pull-down cue, rendering, sub-panels, and input dispatch
    /// for an explicit screen cursor position and primary mouse-button state.
    #[allow(clippy::too_many_arguments)]
    pub fn tick_with_cursor_and_buttons(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        left_button_down: bool,
        foreground_hwnd: Option<HwndId>,
        fullscreen_paused: bool,
        config: &AppConfig,
        registry: &WindowStateRegistry,
        mut extra_state_fn: impl FnMut(HwndId) -> OverlayFeatureFlags,
    ) -> Win32Result<Vec<ToolbarCommand>> {
        let visible_buttons = collect_visible_buttons(config);
        if !config.hover_toolbar.enabled || fullscreen_paused || visible_buttons.is_empty() {
            self.hide_all()?;
            return Ok(Vec::new());
        }

        if !uses_clickable_top_edge_cue(config.hover_toolbar.trigger_mode)
            && self.cue_target.is_some()
        {
            self.clear_clickable_cue_state();
            let _ = self.hide_trigger_indicator_handle();
        }

        let candidates = collect_candidate_targets(
            cursor_screen,
            config.hover_toolbar.trigger_mode,
            self.active_target,
            self.cue_target,
            foreground_hwnd,
            self.excluded_pid,
            self.compiled_rules.as_ref(),
            registry,
        );
        if candidates.is_empty() {
            self.hide_all()?;
            return Ok(Vec::new());
        }

        // If already expanded on a valid candidate target, process input events and hysteresis first.
        if self.expanded {
            if let Some(target_hwnd) = self.active_target {
                if candidates.contains(&target_hwnd) && is_eligible_toolbar_target(target_hwnd) {
                    let overlay_flags = extra_state_fn(target_hwnd);
                    self.last_overlay_flags = overlay_flags;
                    let mut live_state = ToolbarTargetState::from_registry_and_overlays(
                        target_hwnd,
                        config,
                        registry,
                        overlay_flags,
                    );

                    let commands = self.drain_and_dispatch_inputs(target_hwnd, &mut live_state);

                    let trigger_zone = match compute_trigger_hotzone(
                        target_hwnd,
                        config.hover_toolbar.trigger_mode,
                    ) {
                        Ok(zone) => zone,
                        Err(Win32Error::InvalidWindow(_)) => {
                            self.hide_all()?;
                            return Ok(commands);
                        }
                        Err(err) => return Err(err),
                    };

                    let safe_trigger_zone =
                        if uses_clickable_top_edge_cue(config.hover_toolbar.trigger_mode) {
                            self.expanded_trigger_rect.unwrap_or(trigger_zone)
                        } else {
                            trigger_zone
                        };

                    let dpi = get_dpi_for_hwnd(target_hwnd);
                    let bridge_pad = scale_dip_to_px(SAFE_BRIDGE_MARGIN_DIP, dpi).max(1);
                    let in_safe = self.is_cursor_in_safe_envelope(
                        cursor_screen,
                        safe_trigger_zone,
                        bridge_pad,
                    );

                    if in_safe {
                        self.leave_started_ms = None;
                    } else {
                        let leave_start = *self.leave_started_ms.get_or_insert(now_ms);
                        if now_ms.saturating_sub(leave_start) >= TOOLBAR_GRACE_PERIOD_MS {
                            self.hide_all()?;
                            // Check if cursor immediately landed inside another candidate's trigger zone.
                            self.evaluate_collapsed_trigger(
                                d2d,
                                now_ms,
                                cursor_screen,
                                left_button_down,
                                &candidates,
                                &visible_buttons,
                                config,
                                registry,
                                &mut extra_state_fn,
                            )?;
                            return Ok(commands);
                        }
                    }

                    self.sync_expanded_surfaces(
                        d2d,
                        now_ms,
                        cursor_screen,
                        target_hwnd,
                        trigger_zone,
                        &visible_buttons,
                        &live_state,
                        config,
                    )?;
                    return Ok(commands);
                }
            }

            // Active target disappeared or left the candidate set.
            self.hide_all()?;
        }

        // Handle active clickable pull-down cue state (`TopEdgeClick` and `CenterArrow` modes).
        if uses_clickable_top_edge_cue(config.hover_toolbar.trigger_mode) {
            if let Some(cue_hwnd) = self.cue_target {
                if candidates.contains(&cue_hwnd) && is_eligible_toolbar_target(cue_hwnd) {
                    if self.advance_clickable_cue(
                        d2d,
                        now_ms,
                        cursor_screen,
                        left_button_down,
                        cue_hwnd,
                        &candidates,
                        &visible_buttons,
                        config,
                        registry,
                        &mut extra_state_fn,
                    )? {
                        return Ok(Vec::new());
                    }
                } else {
                    self.clear_clickable_cue_state();
                    let _ = self.hide_trigger_indicator_handle();
                }
            }
        }

        self.evaluate_collapsed_trigger(
            d2d,
            now_ms,
            cursor_screen,
            left_button_down,
            &candidates,
            &visible_buttons,
            config,
            registry,
            &mut extra_state_fn,
        )?;

        Ok(Vec::new())
    }

    /// Repositions open capsule and sub-panel surfaces on target window movement or hides if minimized/hidden.
    pub fn on_target_location_changed(
        &mut self,
        d2d: &mut D2dContext,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &WindowStateRegistry,
    ) -> Win32Result<()> {
        self.on_target_location_changed_with_flags(
            d2d,
            hwnd,
            config,
            registry,
            self.last_overlay_flags,
        )
    }

    /// Repositions open capsule and sub-panel surfaces on target window movement using explicit [`OverlayFeatureFlags`].
    pub fn on_target_location_changed_with_flags(
        &mut self,
        d2d: &mut D2dContext,
        hwnd: HwndId,
        config: &AppConfig,
        registry: &WindowStateRegistry,
        extra_state: OverlayFeatureFlags,
    ) -> Win32Result<()> {
        if !self.expanded {
            if self.cue_target == Some(hwnd) {
                return self.hide_all();
            }
            return Ok(());
        }
        if self.active_target != Some(hwnd) {
            return Ok(());
        }

        self.last_overlay_flags = extra_state;
        let visible_buttons = collect_visible_buttons(config);
        if !config.hover_toolbar.enabled
            || visible_buttons.is_empty()
            || !is_eligible_toolbar_target(hwnd)
        {
            return self.hide_all();
        }

        let target_bounds = match get_extended_frame_bounds(hwnd) {
            Ok(bounds) => bounds,
            Err(Win32Error::InvalidWindow(_)) => return self.hide_all(),
            Err(err) => return Err(err),
        };
        let trigger_zone = match compute_trigger_hotzone(hwnd, config.hover_toolbar.trigger_mode) {
            Ok(zone) => zone,
            Err(Win32Error::InvalidWindow(_)) => return self.hide_all(),
            Err(err) => return Err(err),
        };

        let live_state = ToolbarTargetState::from_registry_and_overlays(
            hwnd,
            config,
            registry,
            self.last_overlay_flags,
        );

        let dpi = get_dpi_for_hwnd(hwnd);
        let work_rect = query_work_rect_for_target(hwnd);
        let top_edge_anchor = if uses_clickable_top_edge_cue(config.hover_toolbar.trigger_mode) {
            let offset_x = self
                .expanded_anchor_offset_x
                .unwrap_or(target_bounds.width() / 2);
            let anchor_cx = target_bounds.left.saturating_add(offset_x);
            let cue_rect = compute_clickable_cue_rect(
                target_bounds,
                trigger_zone,
                work_rect,
                anchor_cx,
                is_window_maximized(hwnd),
                dpi,
            );
            self.expanded_trigger_rect = Some(cue_rect);
            Some((
                cue_rect.left.saturating_add(cue_rect.width() / 2),
                cue_rect
                    .bottom
                    .saturating_add(scale_dip_to_px(TOP_EDGE_CAPSULE_GAP_DIP, dpi).max(2)),
            ))
        } else {
            None
        };
        let next_capsule = compute_capsule_layout(
            target_bounds,
            trigger_zone,
            work_rect,
            dpi,
            config.hover_toolbar.trigger_mode,
            top_edge_anchor,
            &visible_buttons,
        );

        let has_capsule_surface_size = self
            .toolbar_window
            .as_ref()
            .and_then(LayeredSurfaceWindow::size_px)
            == Some(next_capsule.size);
        let same_capsule_bitmap = has_capsule_surface_size
            && self.last_capsule_key.as_ref().is_some_and(|prev| {
                prev.dpi == dpi
                    && prev.size == next_capsule.size
                    && prev.theme == config.hover_toolbar.theme
                    && prev.opacity_percent == live_state.opacity_percent
                    && prev.buttons.len() == visible_buttons.len()
                    && prev.buttons.iter().zip(visible_buttons.iter()).all(
                        |(&(prev_id, prev_active), &cur_id)| {
                            prev_id == cur_id && prev_active == live_state.is_button_active(cur_id)
                        },
                    )
            });

        if same_capsule_bitmap {
            if let Some(win) = self.toolbar_window.as_mut() {
                win.move_without_redraw(
                    next_capsule.screen_rect.left,
                    next_capsule.screen_rect.top,
                    Some(HWND_TOPMOST),
                    true,
                )?;
            }
            self.capsule_layout = Some(next_capsule.clone());
        } else {
            self.commit_capsule_surface(
                d2d,
                &next_capsule,
                config.hover_toolbar.theme,
                &live_state,
                None,
            )?;
        }

        if let Some(kind) = self.active_subpanel {
            if let Some(anchor_slot) = next_capsule.button_slot(kind.anchor_button()) {
                let next_sub = compute_subpanel_layout(
                    kind,
                    next_capsule.screen_rect,
                    anchor_slot.screen_rect,
                    work_rect,
                    dpi,
                );
                let live_blur_tenths = quantize_blur_tenths(live_state.glass_blur_radius);
                let has_sub_surface_size = self
                    .subpanel_window
                    .as_ref()
                    .and_then(LayeredSurfaceWindow::size_px)
                    == Some(next_sub.size);
                let same_sub_bitmap = has_sub_surface_size
                    && self.last_subpanel_key.as_ref().is_some_and(|prev| {
                        prev.dpi == dpi
                            && prev.size == next_sub.size
                            && prev.theme == config.hover_toolbar.theme
                            && prev.kind == kind
                            && prev.opacity_percent == live_state.opacity_percent
                            && prev.click_through == live_state.click_through
                            && prev.pip_interact == live_state.pip_interact
                            && prev.pip_hide_original == live_state.pip_hide_original
                            && prev.glass_blur_tenths == live_blur_tenths
                    });

                if same_sub_bitmap {
                    if let Some(sub_win) = self.subpanel_window.as_mut() {
                        sub_win.move_without_redraw(
                            next_sub.screen_rect.left,
                            next_sub.screen_rect.top,
                            Some(HWND_TOPMOST),
                            true,
                        )?;
                    }
                    self.subpanel_layout = Some(next_sub);
                } else {
                    self.commit_subpanel_surface(
                        d2d,
                        &next_sub,
                        config.hover_toolbar.theme,
                        &live_state,
                        None,
                    )?;
                }
            } else {
                self.hide_subpanel_only()?;
            }
        }

        Ok(())
    }

    /// Collapses and hides the toolbar when its tracked target window is destroyed.
    pub fn on_target_destroyed(&mut self, hwnd: HwndId) {
        if self.active_target == Some(hwnd)
            || self.dwell_target == Some(hwnd)
            || self.cue_target == Some(hwnd)
        {
            let _ = self.hide_all();
        }
    }

    fn clear_clickable_cue_state(&mut self) {
        self.cue_target = None;
        self.cue_anchor_offset_x = None;
        self.cue_display_x = None;
        self.cue_last_tick_ms = None;
        self.cue_leave_started_ms = None;
        self.cue_pressed = false;
        self.cue_hovered = false;
        self.indicator_screen_rect = None;
        self.last_cue_key = None;
        if let Some(cue_win) = self.trigger_indicator_window.as_ref() {
            let _ = cue_win.drain_input_events();
        }
    }

    /// Collapses active state and hides both main capsule and secondary sub-panel windows.
    pub fn hide_all(&mut self) -> Win32Result<()> {
        self.dwell_target = None;
        self.dwell_started_ms = None;
        self.clear_clickable_cue_state();
        self.active_target = None;
        self.expanded = false;
        self.expanded_anchor_offset_x = None;
        self.expanded_trigger_rect = None;
        self.leave_started_ms = None;
        self.active_subpanel = None;
        self.subpanel_grace_started_ms = None;
        self.capsule_layout = None;
        self.subpanel_layout = None;
        self.pressed_toolbar_button = None;
        self.pressed_subpanel_control = None;
        self.active_drag = None;
        self.last_drag_opacity_percent = None;
        self.last_drag_blur_tenths = None;
        self.last_overlay_flags = OverlayFeatureFlags::default();
        self.clear_tooltip_state();

        if let Some(win) = self.toolbar_window.as_ref() {
            let _ = win.drain_input_events();
        }
        if let Some(sub) = self.subpanel_window.as_ref() {
            sub.end_mouse_capture();
            let _ = sub.drain_input_events();
        }

        let cue_res = self.hide_trigger_indicator_handle();
        let tip_res = self.hide_tooltip_handle();
        let sub_res = self.hide_subpanel_window_handle();
        let main_res = self.hide_main_window_handle();
        cue_res?;
        tip_res?;
        sub_res?;
        main_res
    }

    /// Destroys owned Win32 layered windows and releases all cached state.
    pub fn shutdown_all(&mut self) {
        let _ = self.hide_all();
        self.last_capsule_key = None;
        self.last_subpanel_key = None;
        self.last_cue_key = None;
        self.toolbar_window = None;
        self.subpanel_window = None;
        self.trigger_indicator_window = None;
        self.tooltip_window = None;
        debug!(
            module = MODULE_NAME,
            action = "shutdown_hover_toolbar",
            "Destroyed hover toolbar and sub-panel layered windows"
        );
    }

    /// Returns the owned `LumaPane.HoverToolbar` window handle, if created.
    #[must_use]
    pub fn toolbar_hwnd(&self) -> Option<HwndId> {
        self.toolbar_window
            .as_ref()
            .map(LayeredSurfaceWindow::hwnd_id)
    }

    /// Returns the owned `LumaPane.HoverToolbarSubPanel` window handle, if created.
    #[must_use]
    pub fn subpanel_hwnd(&self) -> Option<HwndId> {
        self.subpanel_window
            .as_ref()
            .map(LayeredSurfaceWindow::hwnd_id)
    }

    /// Returns the owned `LumaPane.HoverToolbarCue` window handle, if created.
    #[must_use]
    pub fn cue_hwnd(&self) -> Option<HwndId> {
        self.trigger_indicator_window
            .as_ref()
            .map(LayeredSurfaceWindow::hwnd_id)
    }

    /// Returns `true` when the clickable `TopEdgeClick` pull-down cue block is currently visible.
    #[must_use]
    pub fn is_clickable_cue_visible(&self) -> bool {
        !self.expanded && self.cue_target.is_some() && self.indicator_screen_rect.is_some()
    }

    /// Returns the target window handle tracked by the active clickable pull-down cue, if any.
    #[must_use]
    pub fn cue_target_hwnd(&self) -> Option<HwndId> {
        if self.expanded {
            None
        } else {
            self.cue_target
        }
    }

    /// Returns the active Win32 cursor shape configured on the pull-down cue window, if created.
    #[must_use]
    pub fn cue_cursor_kind(&self) -> Option<OverlayCursorKind> {
        self.trigger_indicator_window
            .as_ref()
            .map(LayeredSurfaceWindow::cursor)
    }

    /// Returns the currently expanded target window handle, if expanded.
    #[must_use]
    pub fn active_target_hwnd(&self) -> Option<HwndId> {
        if self.expanded {
            self.active_target
        } else {
            None
        }
    }

    /// Returns `true` when the main toolbar capsule is currently expanded.
    #[must_use]
    pub fn is_expanded(&self) -> bool {
        self.expanded
    }

    /// Returns the currently open secondary sub-panel kind, if any.
    #[must_use]
    pub fn active_subpanel_kind(&self) -> Option<ToolbarSubPanelKind> {
        if self.expanded {
            self.active_subpanel
        } else {
            None
        }
    }

    /// Returns the current screen-space bounding rectangle of the main capsule when expanded.
    #[must_use]
    pub fn capsule_screen_rect(&self) -> Option<RectI32> {
        if !self.expanded {
            return None;
        }
        self.capsule_layout.as_ref().map(|l| l.screen_rect)
    }

    /// Returns the screen-space bounding rectangle of `button` when expanded and visible.
    #[must_use]
    pub fn button_screen_rect(&self, button: ToolbarButtonId) -> Option<RectI32> {
        if !self.expanded {
            return None;
        }
        self.capsule_layout
            .as_ref()?
            .button_slot(button)
            .map(|slot| slot.screen_rect)
    }

    /// Returns the screen-space bounding rectangle of the active secondary sub-panel, if open.
    #[must_use]
    pub fn subpanel_screen_rect(&self) -> Option<RectI32> {
        if !self.expanded || self.active_subpanel.is_none() {
            return None;
        }
        self.subpanel_layout.as_ref().map(|l| l.screen_rect)
    }

    /// Returns the screen-space slider track rectangle of the active `Opacity` or `Glass` sub-panel.
    #[must_use]
    pub fn subpanel_slider_track_screen_rect(&self) -> Option<RectI32> {
        if !self.expanded || self.active_subpanel.is_none() {
            return None;
        }
        let layout = self.subpanel_layout.as_ref()?;
        let track_client = layout.slider_track_client()?;
        Some(layout.to_screen(track_client))
    }

    /// Returns the screen-space `"点击穿透"` checkbox row rectangle when the `Opacity` sub-panel is open.
    #[must_use]
    pub fn subpanel_opacity_checkbox_screen_rect(&self) -> Option<RectI32> {
        if !self.expanded || self.active_subpanel != Some(ToolbarSubPanelKind::Opacity) {
            return None;
        }
        let layout = self.subpanel_layout.as_ref()?;
        match &layout.controls {
            SubPanelControls::Opacity {
                checkbox_row_client,
                ..
            } => Some(layout.to_screen(*checkbox_row_client)),
            SubPanelControls::Pip { .. } | SubPanelControls::Glass { .. } => None,
        }
    }

    /// Returns the screen-space clickable row rectangle for `item` when the `Pip` sub-panel is open.
    #[must_use]
    pub fn subpanel_pip_item_screen_rect(&self, item: PipSubPanelItem) -> Option<RectI32> {
        if !self.expanded || self.active_subpanel != Some(ToolbarSubPanelKind::Pip) {
            return None;
        }
        let layout = self.subpanel_layout.as_ref()?;
        match &layout.controls {
            SubPanelControls::Pip {
                crop_row_client,
                interact_row_client,
                hide_orig_row_client,
            } => {
                let client = match item {
                    PipSubPanelItem::StartCrop => *crop_row_client,
                    PipSubPanelItem::ToggleInteract => *interact_row_client,
                    PipSubPanelItem::ToggleHideOriginal => *hide_orig_row_client,
                };
                Some(layout.to_screen(client))
            }
            SubPanelControls::Opacity { .. } | SubPanelControls::Glass { .. } => None,
        }
    }

    /// Returns the cumulative number of Direct2D redraws performed on the main capsule surface.
    #[must_use]
    pub fn capsule_redraw_count(&self) -> u64 {
        self.capsule_redraws
    }

    /// Returns the cumulative number of Direct2D redraws performed on the secondary sub-panel surface.
    #[must_use]
    pub fn subpanel_redraw_count(&self) -> u64 {
        self.subpanel_redraws
    }

    /// Returns the screen-space bounding rectangle of the collapsed `CenterArrow` chevron cue
    /// while hovering the top edge before the full toolbar expands.
    #[must_use]
    pub fn collapsed_indicator_screen_rect(&self) -> Option<RectI32> {
        if self.expanded {
            None
        } else {
            self.indicator_screen_rect
        }
    }

    /// Returns the currently displayed native tooltip text for a hovered toolbar button, if visible.
    #[must_use]
    pub fn active_tooltip_text(&self) -> Option<&str> {
        self.tooltip_visible_text.as_deref()
    }

    /// Returns the screen-space bounding rectangle of the currently visible button tooltip, if any.
    #[must_use]
    pub fn tooltip_screen_rect(&self) -> Option<RectI32> {
        self.tooltip_screen_rect
    }

    #[allow(clippy::too_many_arguments)]
    fn advance_clickable_cue(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        left_button_down: bool,
        target_hwnd: HwndId,
        candidates: &[HwndId],
        visible_buttons: &[ToolbarButtonId],
        config: &AppConfig,
        registry: &WindowStateRegistry,
        extra_state_fn: &mut impl FnMut(HwndId) -> OverlayFeatureFlags,
    ) -> Win32Result<bool> {
        let target_bounds = match get_extended_frame_bounds(target_hwnd) {
            Ok(b) => b,
            Err(Win32Error::InvalidWindow(_)) => {
                self.clear_clickable_cue_state();
                let _ = self.hide_trigger_indicator_handle();
                return Ok(false);
            }
            Err(err) => return Err(err),
        };
        let trigger_zone =
            match compute_trigger_hotzone(target_hwnd, config.hover_toolbar.trigger_mode) {
            Ok(z) => z,
            Err(Win32Error::InvalidWindow(_)) => {
                self.clear_clickable_cue_state();
                let _ = self.hide_trigger_indicator_handle();
                return Ok(false);
            }
            Err(err) => return Err(err),
        };
        let dpi = get_dpi_for_hwnd(target_hwnd);
        let work_rect = query_work_rect_for_target(target_hwnd);
        let is_maximized = is_window_maximized(target_hwnd);
        let prev_offset_x = self
            .cue_anchor_offset_x
            .unwrap_or(cursor_screen.0.saturating_sub(target_bounds.left));
        let prev_anchor_cx = target_bounds.left.saturating_add(prev_offset_x);
        let prev_cue_rect = compute_clickable_cue_rect(
            target_bounds,
            trigger_zone,
            work_rect,
            prev_anchor_cx,
            is_maximized,
            dpi,
        );
        let cue_w = prev_cue_rect.width().max(1);
        let cue_h = prev_cue_rect.height().max(1);

        // Drain input events from the clickable pull-down cue first so a real click never gets
        // swallowed by the `left_button_down` resize-drag guard.
        let cue_events = self
            .trigger_indicator_window
            .as_ref()
            .map(LayeredSurfaceWindow::drain_input_events)
            .unwrap_or_default();
        let mut clicked = false;
        for event in cue_events {
            match event {
                LayeredInputEvent::MouseDown {
                    button: OverlayMouseButton::Left,
                    x,
                    y,
                } => {
                    self.cue_pressed = x >= 0 && x < cue_w && y >= 0 && y < cue_h;
                }
                LayeredInputEvent::MouseUp {
                    button: OverlayMouseButton::Left,
                    x,
                    y,
                } => {
                    let was_pressed = self.cue_pressed;
                    self.cue_pressed = false;
                    if was_pressed && x >= 0 && x < cue_w && y >= 0 && y < cue_h {
                        clicked = true;
                    }
                }
                LayeredInputEvent::MouseLeave | LayeredInputEvent::CaptureLost => {
                    self.cue_pressed = false;
                }
                LayeredInputEvent::MouseMove { .. }
                | LayeredInputEvent::MouseDown { .. }
                | LayeredInputEvent::MouseUp { .. }
                | LayeredInputEvent::MouseWheel { .. }
                | LayeredInputEvent::Timer { .. }
                | LayeredInputEvent::HotKey { .. } => {}
            }
        }

        if clicked {
            let locked_cx = prev_cue_rect.left.saturating_add(prev_cue_rect.width() / 2);
            self.clear_clickable_cue_state();
            let _ = self.hide_trigger_indicator_handle();
            self.dwell_target = None;
            self.dwell_started_ms = None;
            self.active_target = Some(target_hwnd);
            self.expanded = true;
            self.expanded_anchor_offset_x = Some(locked_cx.saturating_sub(target_bounds.left));
            self.expanded_trigger_rect = Some(prev_cue_rect);
            self.leave_started_ms = None;
            self.active_subpanel = None;
            self.subpanel_grace_started_ms = None;

            let overlay_flags = extra_state_fn(target_hwnd);
            self.last_overlay_flags = overlay_flags;
            let live_state = ToolbarTargetState::from_registry_and_overlays(
                target_hwnd,
                config,
                registry,
                overlay_flags,
            );
            self.sync_expanded_surfaces(
                d2d,
                now_ms,
                cursor_screen,
                target_hwnd,
                trigger_zone,
                visible_buttons,
                &live_state,
                config,
            )?;
            return Ok(true);
        }

        let (cx, cy) = cursor_screen;
        let bridge_pad = scale_dip_to_px(SAFE_BRIDGE_MARGIN_DIP, dpi).max(1);
        let in_top_glide_band = trigger_zone.contains_point(cx, cy)
            || (cx >= trigger_zone.left
                && cx <= trigger_zone.right
                && cy >= trigger_zone.top
                && cy <= prev_cue_rect.bottom);
        let in_cue_direct_prev = prev_cue_rect.contains_point(cx, cy);

        // If the user begins holding the primary mouse button outside the cue (e.g. resizing the
        // window edge), collapse the cue immediately so window dragging/resizing stays unobstructed.
        if left_button_down && !self.cue_pressed && !in_cue_direct_prev {
            self.clear_clickable_cue_state();
            let _ = self.hide_trigger_indicator_handle();
            return Ok(true);
        }

        // If an upper opaque window (e.g. a topmost floating sticker or tool window) covers the
        // cursor above `target_hwnd`, collapse the cue instead of drawing over it.
        if !self.cue_pressed
            && !in_cue_direct_prev
            && is_target_occluded_at_cursor(target_hwnd, cursor_screen, registry)
        {
            self.clear_clickable_cue_state();
            let _ = self.hide_trigger_indicator_handle();
            return Ok(false);
        }

        // If cursor moved directly into another higher-priority candidate window's top edge,
        // hand off immediately without waiting for leave grace.
        if !in_top_glide_band && !self.cue_pressed {
            if let Some(&first_candidate) = candidates.first() {
                if first_candidate != target_hwnd {
                    if let Ok(other_zone) = compute_trigger_hotzone(
                        first_candidate,
                        config.hover_toolbar.trigger_mode,
                    ) {
                        if other_zone.contains_point(cx, cy) {
                            self.clear_clickable_cue_state();
                            let _ = self.hide_trigger_indicator_handle();
                            return Ok(false);
                        }
                    }
                }
            }
        }

        if in_top_glide_band {
            let dt_ms = self
                .cue_last_tick_ms
                .map_or(u64::MAX, |prev| now_ms.saturating_sub(prev));
            self.cue_last_tick_ms = Some(now_ms);

            let desired_rect = compute_clickable_cue_rect(
                target_bounds,
                trigger_zone,
                work_rect,
                cx,
                is_maximized,
                dpi,
            );
            let desired_cx = desired_rect.left.saturating_add(desired_rect.width() / 2) as f32;
            let next_cx_f32 = if self.cue_pressed {
                self.cue_display_x.unwrap_or(prev_anchor_cx as f32)
            } else {
                let current_x = self.cue_display_x.unwrap_or(prev_anchor_cx as f32);
                smooth_cue_x(current_x, desired_cx, dt_ms)
            };
            self.cue_display_x = Some(next_cx_f32);
            let next_cx = next_cx_f32.round() as i32;
            let next_cue_rect = compute_clickable_cue_rect(
                target_bounds,
                trigger_zone,
                work_rect,
                next_cx,
                is_maximized,
                dpi,
            );
            let actual_cx = next_cue_rect.left.saturating_add(next_cue_rect.width() / 2);
            self.cue_anchor_offset_x = Some(actual_cx.saturating_sub(target_bounds.left));
            self.cue_leave_started_ms = None;
            self.cue_hovered = next_cue_rect.contains_point(cx, cy);
            self.show_clickable_top_edge_cue(
                d2d,
                target_hwnd,
                next_cue_rect,
                dpi,
                config.hover_toolbar.theme,
                self.cue_hovered,
                self.cue_pressed,
            )?;
            return Ok(true);
        }

        let in_cue_safe =
            self.cue_pressed || expand_rect(prev_cue_rect, bridge_pad).contains_point(cx, cy);
        if in_cue_safe {
            self.cue_last_tick_ms = Some(now_ms);
            self.cue_leave_started_ms = None;
            self.cue_hovered = in_cue_direct_prev;
            self.show_clickable_top_edge_cue(
                d2d,
                target_hwnd,
                prev_cue_rect,
                dpi,
                config.hover_toolbar.theme,
                self.cue_hovered,
                self.cue_pressed,
            )?;
            return Ok(true);
        }

        let leave_start = *self.cue_leave_started_ms.get_or_insert(now_ms);
        if now_ms.saturating_sub(leave_start) >= CUE_LEAVE_GRACE_MS {
            self.clear_clickable_cue_state();
            let _ = self.hide_trigger_indicator_handle();
            self.evaluate_collapsed_trigger(
                d2d,
                now_ms,
                cursor_screen,
                left_button_down,
                candidates,
                visible_buttons,
                config,
                registry,
                extra_state_fn,
            )?;
            return Ok(true);
        }

        self.cue_last_tick_ms = Some(now_ms);
        self.cue_hovered = false;
        self.show_clickable_top_edge_cue(
            d2d,
            target_hwnd,
            prev_cue_rect,
            dpi,
            config.hover_toolbar.theme,
            false,
            self.cue_pressed,
        )?;
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate_collapsed_trigger(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        left_button_down: bool,
        candidates: &[HwndId],
        visible_buttons: &[ToolbarButtonId],
        config: &AppConfig,
        registry: &WindowStateRegistry,
        extra_state_fn: &mut impl FnMut(HwndId) -> OverlayFeatureFlags,
    ) -> Win32Result<()> {
        // Suppress triggering while the user is actively dragging/resizing a window with LMB held.
        if left_button_down {
            self.dwell_target = None;
            self.dwell_started_ms = None;
            self.indicator_screen_rect = None;
            let _ = self.hide_trigger_indicator_handle();
            return Ok(());
        }

        let (cx, cy) = cursor_screen;
        let mut matched: Option<(HwndId, RectI32)> = None;

        // Check existing dwell target first so active dwell does not jitter between overlapping zones.
        if let Some(existing_dwell) = self.dwell_target {
            if candidates.contains(&existing_dwell) {
                if let Ok(zone) =
                    compute_trigger_hotzone(existing_dwell, config.hover_toolbar.trigger_mode)
                {
                    if zone.contains_point(cx, cy)
                        && !is_target_occluded_at_cursor(existing_dwell, cursor_screen, registry)
                    {
                        matched = Some((existing_dwell, zone));
                    }
                }
            }
        }

        if matched.is_none() {
            for &candidate in candidates {
                if let Ok(zone) =
                    compute_trigger_hotzone(candidate, config.hover_toolbar.trigger_mode)
                {
                    if zone.contains_point(cx, cy)
                        && !is_target_occluded_at_cursor(candidate, cursor_screen, registry)
                    {
                        matched = Some((candidate, zone));
                        break;
                    }
                }
            }
        }

        let Some((target_hwnd, trigger_zone)) = matched else {
            self.dwell_target = None;
            self.dwell_started_ms = None;
            self.indicator_screen_rect = None;
            let _ = self.hide_trigger_indicator_handle();
            return Ok(());
        };

        // In clickable top-edge cue modes (`TopEdgeClick` and `CenterArrow`), immediately reveal
        // the silky-gliding pull-down cue block at the pointer's horizontal position; clicking
        // the cue expands the full toolbar capsule beneath it.
        if uses_clickable_top_edge_cue(config.hover_toolbar.trigger_mode) {
            let target_bounds = match get_extended_frame_bounds(target_hwnd) {
                Ok(b) => b,
                Err(Win32Error::InvalidWindow(_)) => {
                    self.dwell_target = None;
                    self.dwell_started_ms = None;
                    return Ok(());
                }
                Err(err) => return Err(err),
            };
            let dpi = get_dpi_for_hwnd(target_hwnd);
            let work_rect = query_work_rect_for_target(target_hwnd);
            let cue_rect = compute_clickable_cue_rect(
                target_bounds,
                trigger_zone,
                work_rect,
                cursor_screen.0,
                is_window_maximized(target_hwnd),
                dpi,
            );
            let cue_center_x = cue_rect.left.saturating_add(cue_rect.width() / 2);

            self.dwell_target = None;
            self.dwell_started_ms = None;
            self.cue_target = Some(target_hwnd);
            self.cue_anchor_offset_x = Some(cue_center_x.saturating_sub(target_bounds.left));
            self.cue_display_x = Some(cue_center_x as f32);
            self.cue_last_tick_ms = Some(now_ms);
            self.cue_leave_started_ms = None;
            self.cue_pressed = false;
            self.cue_hovered = cue_rect.contains_point(cx, cy);
            self.show_clickable_top_edge_cue(
                d2d,
                target_hwnd,
                cue_rect,
                dpi,
                config.hover_toolbar.theme,
                self.cue_hovered,
                false,
            )?;
            return Ok(());
        }

        let delay_ms = u64::from(config.hover_toolbar.hover_delay_ms);
        let dwell_start = if self.dwell_target == Some(target_hwnd) {
            *self.dwell_started_ms.get_or_insert(now_ms)
        } else {
            self.dwell_target = Some(target_hwnd);
            self.dwell_started_ms = Some(now_ms);
            now_ms
        };

        if delay_ms > 0 && now_ms.saturating_sub(dwell_start) < delay_ms {
            self.indicator_screen_rect = None;
            let _ = self.hide_trigger_indicator_handle();
            return Ok(());
        }

        // Dwell threshold satisfied for auto-expanding modes -> hide chevron cue and expand toolbar.
        self.clear_clickable_cue_state();
        let _ = self.hide_trigger_indicator_handle();
        self.dwell_target = None;
        self.dwell_started_ms = None;
        self.active_target = Some(target_hwnd);
        self.expanded = true;
        self.expanded_anchor_offset_x = None;
        self.expanded_trigger_rect = None;
        self.leave_started_ms = None;
        self.active_subpanel = None;
        self.subpanel_grace_started_ms = None;

        let overlay_flags = extra_state_fn(target_hwnd);
        self.last_overlay_flags = overlay_flags;
        let live_state = ToolbarTargetState::from_registry_and_overlays(
            target_hwnd,
            config,
            registry,
            overlay_flags,
        );

        self.sync_expanded_surfaces(
            d2d,
            now_ms,
            cursor_screen,
            target_hwnd,
            trigger_zone,
            visible_buttons,
            &live_state,
            config,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_expanded_surfaces(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        target_hwnd: HwndId,
        trigger_zone: RectI32,
        visible_buttons: &[ToolbarButtonId],
        live_state: &ToolbarTargetState,
        config: &AppConfig,
    ) -> Win32Result<()> {
        let target_bounds = match get_extended_frame_bounds(target_hwnd) {
            Ok(bounds) => bounds,
            Err(Win32Error::InvalidWindow(_)) => return self.hide_all(),
            Err(err) => return Err(err),
        };
        let dpi = get_dpi_for_hwnd(target_hwnd);
        let work_rect = query_work_rect_for_target(target_hwnd);
        let bridge_pad = scale_dip_to_px(SAFE_BRIDGE_MARGIN_DIP, dpi).max(1);

        let top_edge_anchor = if uses_clickable_top_edge_cue(config.hover_toolbar.trigger_mode) {
            let offset_x = self
                .expanded_anchor_offset_x
                .unwrap_or(target_bounds.width() / 2);
            let anchor_cx = target_bounds.left.saturating_add(offset_x);
            let cue_rect = compute_clickable_cue_rect(
                target_bounds,
                trigger_zone,
                work_rect,
                anchor_cx,
                is_window_maximized(target_hwnd),
                dpi,
            );
            self.expanded_trigger_rect = Some(cue_rect);
            Some((
                cue_rect.left.saturating_add(cue_rect.width() / 2),
                cue_rect
                    .bottom
                    .saturating_add(scale_dip_to_px(TOP_EDGE_CAPSULE_GAP_DIP, dpi).max(2)),
            ))
        } else {
            None
        };

        let next_capsule = compute_capsule_layout(
            target_bounds,
            trigger_zone,
            work_rect,
            dpi,
            config.hover_toolbar.trigger_mode,
            top_edge_anchor,
            visible_buttons,
        );

        let hovered_button = next_capsule.hit_test_screen(cursor_screen.0, cursor_screen.1);
        self.commit_capsule_surface(
            d2d,
            &next_capsule,
            config.hover_toolbar.theme,
            live_state,
            hovered_button,
        )?;

        // Determine desired secondary sub-panel state with active drag pinning and 220ms diagonal travel grace.
        let prev_subpanel = self.active_subpanel;
        let direct_subpanel = hovered_button.and_then(ToolbarSubPanelKind::for_button);
        let next_subpanel_kind = if self.active_drag.is_some() {
            match self.active_subpanel {
                Some(current_kind)
                    if next_capsule
                        .button_slot(current_kind.anchor_button())
                        .is_some() =>
                {
                    self.subpanel_grace_started_ms = None;
                    Some(current_kind)
                }
                _ => {
                    self.subpanel_grace_started_ms = None;
                    None
                }
            }
        } else if let Some(kind) = direct_subpanel {
            self.subpanel_grace_started_ms = None;
            Some(kind)
        } else if let Some(current_kind) = self.active_subpanel {
            if next_capsule
                .button_slot(current_kind.anchor_button())
                .is_none()
            {
                self.subpanel_grace_started_ms = None;
                None
            } else {
                let in_subpanel_zone = self.subpanel_layout.as_ref().is_some_and(|sub| {
                    expand_rect(sub.screen_rect, bridge_pad)
                        .contains_point(cursor_screen.0, cursor_screen.1)
                });
                if in_subpanel_zone && hovered_button.is_none() {
                    self.subpanel_grace_started_ms = None;
                    Some(current_kind)
                } else {
                    let grace_start = *self.subpanel_grace_started_ms.get_or_insert(now_ms);
                    if now_ms.saturating_sub(grace_start) >= TOOLBAR_GRACE_PERIOD_MS {
                        self.subpanel_grace_started_ms = None;
                        None
                    } else {
                        Some(current_kind)
                    }
                }
            }
        } else {
            self.subpanel_grace_started_ms = None;
            None
        };

        if prev_subpanel != next_subpanel_kind {
            self.active_drag = None;
            self.pressed_subpanel_control = None;
            self.last_drag_opacity_percent = None;
            self.last_drag_blur_tenths = None;
            if let Some(sub) = self.subpanel_window.as_ref() {
                let _ = sub.drain_input_events();
            }
        }

        self.active_subpanel = next_subpanel_kind;
        if let Some(kind) = next_subpanel_kind {
            if let Some(anchor_slot) = next_capsule.button_slot(kind.anchor_button()) {
                let next_sub = compute_subpanel_layout(
                    kind,
                    next_capsule.screen_rect,
                    anchor_slot.screen_rect,
                    work_rect,
                    dpi,
                );
                let client_x = cursor_screen.0.saturating_sub(next_sub.screen_rect.left);
                let client_y = cursor_screen.1.saturating_sub(next_sub.screen_rect.top);
                let hovered_discrete = next_sub.hit_test_discrete_client(client_x, client_y);
                self.commit_subpanel_surface(
                    d2d,
                    &next_sub,
                    config.hover_toolbar.theme,
                    live_state,
                    hovered_discrete,
                )?;
            } else {
                self.hide_subpanel_only()?;
            }
        } else {
            self.hide_subpanel_only()?;
        }

        self.sync_button_tooltip(
            d2d,
            now_ms,
            hovered_button,
            &next_capsule,
            work_rect,
            dpi,
            config.hover_toolbar.theme,
        )?;

        Ok(())
    }

    fn drain_and_dispatch_inputs(
        &mut self,
        target_hwnd: HwndId,
        live_state: &mut ToolbarTargetState,
    ) -> Vec<ToolbarCommand> {
        let mut commands = Vec::new();

        let main_events = self
            .toolbar_window
            .as_ref()
            .map(LayeredSurfaceWindow::drain_input_events)
            .unwrap_or_default();

        let mut should_hide_tooltip = false;
        if let Some(capsule) = self.capsule_layout.as_ref() {
            for event in main_events {
                match event {
                    LayeredInputEvent::MouseDown {
                        button: OverlayMouseButton::Left,
                        x,
                        y,
                    } => {
                        self.active_drag = None;
                        self.last_drag_opacity_percent = None;
                        self.last_drag_blur_tenths = None;
                        self.tooltip_hover_button = None;
                        self.tooltip_hover_started_ms = None;
                        self.tooltip_visible_text = None;
                        self.tooltip_screen_rect = None;
                        should_hide_tooltip = true;
                        self.pressed_toolbar_button = capsule.hit_test_client(x, y);
                    }
                    LayeredInputEvent::MouseUp {
                        button: OverlayMouseButton::Left,
                        x,
                        y,
                    } => {
                        if self.active_drag.take().is_some() {
                            self.last_drag_opacity_percent = None;
                            self.last_drag_blur_tenths = None;
                            self.pressed_toolbar_button = None;
                            continue;
                        }
                        let released = capsule.hit_test_client(x, y);
                        if let Some(btn) = self.pressed_toolbar_button.take() {
                            if released == Some(btn) {
                                commands.push(ToolbarCommand::Window {
                                    hwnd: target_hwnd,
                                    action: button_to_window_action(btn),
                                });
                            }
                        }
                    }
                    LayeredInputEvent::MouseWheel {
                        delta,
                        x_screen,
                        y_screen,
                    } => {
                        if capsule.hit_test_screen(x_screen, y_screen)
                            == Some(ToolbarButtonId::Opacity)
                        {
                            let next_pct =
                                step_opacity_percent_by_wheel(live_state.opacity_percent, delta);
                            if next_pct != live_state.opacity_percent {
                                live_state.opacity_percent = next_pct;
                                commands.push(ToolbarCommand::Window {
                                    hwnd: target_hwnd,
                                    action: WindowAction::SetOpacityAlpha(percent_to_alpha(
                                        next_pct,
                                    )),
                                });
                            }
                        }
                    }
                    LayeredInputEvent::MouseLeave | LayeredInputEvent::CaptureLost => {
                        self.pressed_toolbar_button = None;
                    }
                    LayeredInputEvent::MouseMove { .. }
                    | LayeredInputEvent::MouseDown { .. }
                    | LayeredInputEvent::MouseUp { .. }
                    | LayeredInputEvent::Timer { .. }
                    | LayeredInputEvent::HotKey { .. } => {}
                }
            }
        }

        if should_hide_tooltip {
            let _ = self.hide_tooltip_handle();
        }

        let sub_events = self
            .subpanel_window
            .as_ref()
            .map(LayeredSurfaceWindow::drain_input_events)
            .unwrap_or_default();

        if let Some(sub_layout) = self.subpanel_layout.clone() {
            for event in sub_events {
                match event {
                    LayeredInputEvent::MouseDown {
                        button: OverlayMouseButton::Left,
                        x,
                        y,
                    } => {
                        if let Some((drag_kind, hit_rect, track_rect)) =
                            sub_layout.slider_hit_client()
                        {
                            if hit_rect.contains_point(x, y) {
                                self.active_drag = Some(drag_kind);
                                self.pressed_subpanel_control = None;
                                if let Some(sub_win) = self.subpanel_window.as_ref() {
                                    sub_win.begin_mouse_capture();
                                }
                                self.emit_slider_drag_value(
                                    drag_kind,
                                    x,
                                    track_rect,
                                    true,
                                    target_hwnd,
                                    live_state,
                                    &mut commands,
                                );
                                continue;
                            }
                        }
                        self.pressed_subpanel_control = sub_layout.hit_test_discrete_client(x, y);
                    }
                    LayeredInputEvent::MouseMove { x, .. } => {
                        if let Some(drag_kind) = self.active_drag {
                            match sub_layout.slider_hit_client() {
                                Some((layout_drag_kind, _, track_rect))
                                    if layout_drag_kind == drag_kind =>
                                {
                                    self.emit_slider_drag_value(
                                        drag_kind,
                                        x,
                                        track_rect,
                                        false,
                                        target_hwnd,
                                        live_state,
                                        &mut commands,
                                    );
                                }
                                _ => {
                                    self.active_drag = None;
                                    self.last_drag_opacity_percent = None;
                                    self.last_drag_blur_tenths = None;
                                    if let Some(sub_win) = self.subpanel_window.as_ref() {
                                        sub_win.end_mouse_capture();
                                    }
                                }
                            }
                        }
                    }
                    LayeredInputEvent::MouseUp {
                        button: OverlayMouseButton::Left,
                        x,
                        y,
                    } => {
                        if let Some(drag_kind) = self.active_drag.take() {
                            if let Some(sub_win) = self.subpanel_window.as_ref() {
                                sub_win.end_mouse_capture();
                            }
                            if let Some((layout_drag_kind, _, track_rect)) =
                                sub_layout.slider_hit_client()
                            {
                                if layout_drag_kind == drag_kind {
                                    self.emit_slider_drag_value(
                                        drag_kind,
                                        x,
                                        track_rect,
                                        false,
                                        target_hwnd,
                                        live_state,
                                        &mut commands,
                                    );
                                }
                            }
                            self.last_drag_opacity_percent = None;
                            self.last_drag_blur_tenths = None;
                            continue;
                        }

                        let released = sub_layout.hit_test_discrete_client(x, y);
                        if let Some(ctrl) = self.pressed_subpanel_control.take() {
                            if released == Some(ctrl) {
                                match ctrl {
                                    SubPanelDiscreteControl::OpacityClickThrough => {
                                        let next_ct = !live_state.click_through;
                                        live_state.click_through = next_ct;
                                        commands.push(ToolbarCommand::Window {
                                            hwnd: target_hwnd,
                                            action: WindowAction::SetClickThrough(next_ct),
                                        });
                                    }
                                    SubPanelDiscreteControl::PipItem(
                                        PipSubPanelItem::StartCrop,
                                    ) => {
                                        commands.push(ToolbarCommand::Window {
                                            hwnd: target_hwnd,
                                            action: WindowAction::StartPipCrop,
                                        });
                                    }
                                    SubPanelDiscreteControl::PipItem(
                                        PipSubPanelItem::ToggleInteract,
                                    ) => {
                                        live_state.pip_interact = !live_state.pip_interact;
                                        commands.push(ToolbarCommand::Window {
                                            hwnd: target_hwnd,
                                            action: WindowAction::TogglePipInteract,
                                        });
                                    }
                                    SubPanelDiscreteControl::PipItem(
                                        PipSubPanelItem::ToggleHideOriginal,
                                    ) => {
                                        let next_hide = !live_state.pip_hide_original;
                                        live_state.pip_hide_original = next_hide;
                                        commands
                                            .push(ToolbarCommand::SetPipHideOriginal(next_hide));
                                    }
                                }
                            }
                        }
                    }
                    LayeredInputEvent::MouseWheel { delta, .. } => {
                        if sub_layout.kind == ToolbarSubPanelKind::Opacity {
                            let next_pct =
                                step_opacity_percent_by_wheel(live_state.opacity_percent, delta);
                            if next_pct != live_state.opacity_percent {
                                live_state.opacity_percent = next_pct;
                                commands.push(ToolbarCommand::Window {
                                    hwnd: target_hwnd,
                                    action: WindowAction::SetOpacityAlpha(percent_to_alpha(
                                        next_pct,
                                    )),
                                });
                            }
                        }
                    }
                    LayeredInputEvent::MouseLeave => {
                        if self.active_drag.is_none() {
                            self.pressed_subpanel_control = None;
                        }
                    }
                    LayeredInputEvent::CaptureLost => {
                        if let Some(sub_win) = self.subpanel_window.as_ref() {
                            sub_win.end_mouse_capture();
                        }
                        self.active_drag = None;
                        self.last_drag_opacity_percent = None;
                        self.last_drag_blur_tenths = None;
                        self.pressed_subpanel_control = None;
                    }
                    LayeredInputEvent::MouseDown { .. }
                    | LayeredInputEvent::MouseUp { .. }
                    | LayeredInputEvent::Timer { .. }
                    | LayeredInputEvent::HotKey { .. } => {}
                }
            }
        }

        commands
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_slider_drag_value(
        &mut self,
        drag_kind: SliderDragKind,
        client_x: i32,
        track_rect: RectI32,
        force_emit: bool,
        target_hwnd: HwndId,
        live_state: &mut ToolbarTargetState,
        commands: &mut Vec<ToolbarCommand>,
    ) {
        match drag_kind {
            SliderDragKind::Opacity => {
                let pct = map_x_to_opacity_percent(client_x, track_rect.left, track_rect.right);
                if force_emit || self.last_drag_opacity_percent != Some(pct) {
                    self.last_drag_opacity_percent = Some(pct);
                    live_state.opacity_percent = pct;
                    commands.push(ToolbarCommand::Window {
                        hwnd: target_hwnd,
                        action: WindowAction::SetOpacityAlpha(percent_to_alpha(pct)),
                    });
                }
            }
            SliderDragKind::GlassBlur => {
                let radius = map_x_to_blur_radius(client_x, track_rect.left, track_rect.right);
                let tenths = quantize_blur_tenths(radius);
                if force_emit || self.last_drag_blur_tenths != Some(tenths) {
                    self.last_drag_blur_tenths = Some(tenths);
                    let clean_radius = f32::from(tenths) / 10.0;
                    live_state.glass_blur_radius = clean_radius;
                    commands.push(ToolbarCommand::SetGlassBlurRadius(clean_radius));
                }
            }
        }
    }

    fn is_cursor_in_safe_envelope(
        &self,
        cursor_screen: (i32, i32),
        trigger_zone: RectI32,
        bridge_pad: i32,
    ) -> bool {
        if self.active_drag.is_some() {
            return true;
        }
        let (cx, cy) = cursor_screen;
        if expand_rect(trigger_zone, bridge_pad).contains_point(cx, cy) {
            return true;
        }
        if let Some(capsule) = self.capsule_layout.as_ref() {
            if expand_rect(capsule.screen_rect, bridge_pad).contains_point(cx, cy) {
                return true;
            }
            // Keep a vertical bridge corridor between the trigger strip and the expanded capsule
            // so moving the cursor downward from the top edge or minimize button never collapses it.
            let corridor = RectI32::new(
                trigger_zone
                    .left
                    .min(capsule.screen_rect.left)
                    .saturating_sub(bridge_pad),
                trigger_zone
                    .bottom
                    .min(capsule.screen_rect.top)
                    .saturating_sub(bridge_pad),
                trigger_zone
                    .right
                    .max(capsule.screen_rect.right)
                    .saturating_add(bridge_pad),
                trigger_zone
                    .top
                    .max(capsule.screen_rect.top)
                    .saturating_add(bridge_pad),
            );
            if corridor.contains_point(cx, cy) {
                return true;
            }
        }
        if self.active_subpanel.is_some() {
            if let Some(sub) = self.subpanel_layout.as_ref() {
                if expand_rect(sub.screen_rect, bridge_pad).contains_point(cx, cy) {
                    return true;
                }
            }
        }
        false
    }

    fn commit_capsule_surface(
        &mut self,
        d2d: &mut D2dContext,
        layout: &CapsuleLayout,
        theme: ToolbarTheme,
        state: &ToolbarTargetState,
        hovered_button: Option<ToolbarButtonId>,
    ) -> Win32Result<()> {
        let needs_create = match self.toolbar_window.as_ref() {
            Some(existing) => !is_valid_window(existing.hwnd_id()),
            None => true,
        };
        if needs_create {
            self.toolbar_window = Some(LayeredSurfaceWindow::create(MAIN_TOOLBAR_WINDOW_OPTIONS)?);
            self.last_capsule_key = None;
        }

        let button_states: Vec<(ToolbarButtonId, bool)> = layout
            .buttons
            .iter()
            .map(|slot| (slot.id, state.is_button_active(slot.id)))
            .collect();

        let cache_key = MainCapsuleCacheKey {
            size: layout.size,
            dpi: layout.dpi,
            theme,
            buttons: button_states,
            hovered_button,
            opacity_percent: state.opacity_percent,
        };

        let was_visible = self
            .toolbar_window
            .as_ref()
            .is_some_and(LayeredSurfaceWindow::is_visible);

        if self.last_capsule_key.as_ref() == Some(&cache_key)
            && self
                .toolbar_window
                .as_ref()
                .and_then(LayeredSurfaceWindow::size_px)
                == Some(layout.size)
        {
            if let Some(win) = self.toolbar_window.as_mut() {
                win.move_without_redraw(
                    layout.screen_rect.left,
                    layout.screen_rect.top,
                    Some(HWND_TOPMOST),
                    true,
                )?;
                if !was_visible {
                    let _ = win.drain_input_events();
                }
            }
        } else {
            let font_px = scale_dip_to_px_f32(11.0, layout.dpi).max(9.0);
            let text_format = d2d.create_text_format(UI_FONT_FAMILY, font_px, true)?;
            let _ = unsafe { text_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) };
            let _ = unsafe { text_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

            if let Some(win) = self.toolbar_window.as_mut() {
                win.render_and_commit(
                    d2d,
                    layout.screen_rect.left,
                    layout.screen_rect.top,
                    layout.size,
                    255,
                    Some(HWND_TOPMOST),
                    true,
                    |rt, _dw, canvas_size| {
                        draw_main_capsule_frame(
                            rt,
                            canvas_size,
                            layout,
                            theme,
                            state,
                            hovered_button,
                            &text_format,
                        )
                    },
                )?;
                if !was_visible {
                    let _ = win.drain_input_events();
                }
            }
            self.last_capsule_key = Some(cache_key);
            self.capsule_redraws = self.capsule_redraws.saturating_add(1);
            trace!(
                module = MODULE_NAME,
                action = "render_main_capsule",
                width = layout.size.width,
                height = layout.size.height,
                redraws = self.capsule_redraws,
                "Rendered and committed main hover toolbar capsule"
            );
        }

        if let Some(win) = self.toolbar_window.as_ref() {
            win.set_cursor(if hovered_button.is_some() {
                OverlayCursorKind::Hand
            } else {
                OverlayCursorKind::Arrow
            });
        }
        self.capsule_layout = Some(layout.clone());
        Ok(())
    }

    fn commit_subpanel_surface(
        &mut self,
        d2d: &mut D2dContext,
        layout: &SubPanelLayout,
        theme: ToolbarTheme,
        state: &ToolbarTargetState,
        hovered_discrete: Option<SubPanelDiscreteControl>,
    ) -> Win32Result<()> {
        let needs_create = match self.subpanel_window.as_ref() {
            Some(existing) => !is_valid_window(existing.hwnd_id()),
            None => true,
        };
        if needs_create {
            self.subpanel_window = Some(LayeredSurfaceWindow::create(SUBPANEL_WINDOW_OPTIONS)?);
            self.last_subpanel_key = None;
        }

        let cache_key = SubPanelCacheKey {
            size: layout.size,
            dpi: layout.dpi,
            theme,
            kind: layout.kind,
            hovered_discrete,
            opacity_percent: state.opacity_percent,
            click_through: state.click_through,
            pip_interact: state.pip_interact,
            pip_hide_original: state.pip_hide_original,
            glass_blur_tenths: quantize_blur_tenths(state.glass_blur_radius),
        };

        let was_visible = self
            .subpanel_window
            .as_ref()
            .is_some_and(LayeredSurfaceWindow::is_visible);

        if self.last_subpanel_key == Some(cache_key)
            && self
                .subpanel_window
                .as_ref()
                .and_then(LayeredSurfaceWindow::size_px)
                == Some(layout.size)
        {
            if let Some(sub_win) = self.subpanel_window.as_mut() {
                sub_win.move_without_redraw(
                    layout.screen_rect.left,
                    layout.screen_rect.top,
                    Some(HWND_TOPMOST),
                    true,
                )?;
                if !was_visible {
                    let _ = sub_win.drain_input_events();
                }
            }
        } else {
            let label_font_px = scale_dip_to_px_f32(12.0, layout.dpi).max(10.0);
            let label_format = d2d.create_text_format(UI_FONT_FAMILY, label_font_px, false)?;
            let _ = unsafe { label_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING) };
            let _ =
                unsafe { label_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

            let value_format = d2d.create_text_format(UI_FONT_FAMILY, label_font_px, true)?;
            let _ = unsafe { value_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING) };
            let _ =
                unsafe { value_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

            if let Some(sub_win) = self.subpanel_window.as_mut() {
                sub_win.render_and_commit(
                    d2d,
                    layout.screen_rect.left,
                    layout.screen_rect.top,
                    layout.size,
                    255,
                    Some(HWND_TOPMOST),
                    true,
                    |rt, _dw, canvas_size| {
                        draw_subpanel_frame(
                            rt,
                            canvas_size,
                            layout,
                            theme,
                            state,
                            hovered_discrete,
                            &label_format,
                            &value_format,
                        )
                    },
                )?;
                if !was_visible {
                    let _ = sub_win.drain_input_events();
                }
            }
            self.last_subpanel_key = Some(cache_key);
            self.subpanel_redraws = self.subpanel_redraws.saturating_add(1);
            trace!(
                module = MODULE_NAME,
                action = "render_subpanel",
                kind = ?layout.kind,
                width = layout.size.width,
                height = layout.size.height,
                redraws = self.subpanel_redraws,
                "Rendered and committed secondary hover toolbar sub-panel"
            );
        }

        if let Some(sub_win) = self.subpanel_window.as_ref() {
            sub_win.set_cursor(if hovered_discrete.is_some() || self.active_drag.is_some() {
                OverlayCursorKind::Hand
            } else {
                OverlayCursorKind::Arrow
            });
        }
        self.subpanel_layout = Some(layout.clone());
        Ok(())
    }

    fn hide_subpanel_only(&mut self) -> Win32Result<()> {
        self.active_subpanel = None;
        self.subpanel_layout = None;
        self.pressed_subpanel_control = None;
        self.active_drag = None;
        self.last_drag_opacity_percent = None;
        self.last_drag_blur_tenths = None;
        if let Some(sub) = self.subpanel_window.as_ref() {
            sub.end_mouse_capture();
            let _ = sub.drain_input_events();
        }
        self.hide_subpanel_window_handle()
    }

    fn hide_main_window_handle(&mut self) -> Win32Result<()> {
        let hide_res = match self.toolbar_window.as_mut() {
            Some(win) => win.hide(),
            None => return Ok(()),
        };
        match hide_res {
            Ok(()) => Ok(()),
            Err(Win32Error::InvalidWindow(_)) => {
                self.toolbar_window = None;
                self.last_capsule_key = None;
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    fn hide_subpanel_window_handle(&mut self) -> Win32Result<()> {
        let hide_res = match self.subpanel_window.as_mut() {
            Some(win) => win.hide(),
            None => return Ok(()),
        };
        match hide_res {
            Ok(()) => Ok(()),
            Err(Win32Error::InvalidWindow(_)) => {
                self.subpanel_window = None;
                self.last_subpanel_key = None;
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    fn hide_trigger_indicator_handle(&mut self) -> Win32Result<()> {
        let hide_res = match self.trigger_indicator_window.as_mut() {
            Some(win) => win.hide(),
            None => return Ok(()),
        };
        match hide_res {
            Ok(()) => Ok(()),
            Err(Win32Error::InvalidWindow(_)) => {
                self.trigger_indicator_window = None;
                self.indicator_screen_rect = None;
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    fn clear_tooltip_state(&mut self) {
        self.tooltip_hover_button = None;
        self.tooltip_hover_started_ms = None;
        self.tooltip_visible_text = None;
        self.tooltip_screen_rect = None;
    }

    fn hide_tooltip_handle(&mut self) -> Win32Result<()> {
        let hide_res = match self.tooltip_window.as_mut() {
            Some(win) => win.hide(),
            None => return Ok(()),
        };
        match hide_res {
            Ok(()) => Ok(()),
            Err(Win32Error::InvalidWindow(_)) => {
                self.tooltip_window = None;
                self.tooltip_visible_text = None;
                self.tooltip_screen_rect = None;
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn show_clickable_top_edge_cue(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        cue_rect: RectI32,
        dpi: u32,
        theme: ToolbarTheme,
        hovered: bool,
        pressed: bool,
    ) -> Win32Result<()> {
        self.commit_cue_surface(d2d, target_hwnd, cue_rect, dpi, theme, true, hovered, pressed)
    }

    #[allow(clippy::too_many_arguments)]
    fn commit_cue_surface(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        next_rect: RectI32,
        dpi: u32,
        theme: ToolbarTheme,
        interactive: bool,
        hovered: bool,
        pressed: bool,
    ) -> Win32Result<()> {
        let needs_create = match self.trigger_indicator_window.as_ref() {
            Some(existing) => !is_valid_window(existing.hwnd_id()),
            None => true,
        };
        if needs_create {
            self.trigger_indicator_window =
                Some(LayeredSurfaceWindow::create(TRIGGER_CUE_WINDOW_OPTIONS)?);
            self.last_cue_key = None;
        }

        let desired_click_through = !interactive;
        let desired_cursor = if interactive {
            OverlayCursorKind::Hand
        } else {
            OverlayCursorKind::Arrow
        };
        if let Some(cue_win) = self.trigger_indicator_window.as_mut() {
            if cue_win.is_click_through() != desired_click_through {
                cue_win.set_click_through(desired_click_through)?;
            }
            cue_win.set_cursor(desired_cursor);
        }

        let w = next_rect.width().max(1);
        let h = next_rect.height().max(1);
        let size = PixelSize::new_clamped(w as u32, h as u32);
        let cache_key = CueRenderCacheKey {
            size,
            dpi,
            theme,
            interactive,
            hovered,
            pressed,
        };
        let was_visible = self
            .trigger_indicator_window
            .as_ref()
            .is_some_and(LayeredSurfaceWindow::is_visible);
        let above_target = self
            .trigger_indicator_window
            .as_ref()
            .is_some_and(|win| is_overlay_above_target(win.hwnd_id(), target_hwnd));

        if was_visible
            && above_target
            && self.indicator_screen_rect == Some(next_rect)
            && self.last_cue_key == Some(cache_key)
            && self
                .trigger_indicator_window
                .as_ref()
                .and_then(LayeredSurfaceWindow::size_px)
                == Some(size)
        {
            return Ok(());
        }

        if let Some(cue_win) = self.trigger_indicator_window.as_mut() {
            let alpha = if interactive { 246 } else { 230 };
            if self.last_cue_key == Some(cache_key) && cue_win.size_px() == Some(size) {
                cue_win.move_without_redraw(
                    next_rect.left,
                    next_rect.top,
                    Some(HWND_TOPMOST),
                    true,
                )?;
            } else {
                cue_win.render_and_commit(
                    d2d,
                    next_rect.left,
                    next_rect.top,
                    size,
                    alpha,
                    Some(HWND_TOPMOST),
                    true,
                    |rt, _dw, canvas_size| {
                        draw_collapsed_chevron_cue(
                            rt,
                            canvas_size,
                            dpi,
                            theme,
                            interactive,
                            hovered,
                            pressed,
                        )
                    },
                )?;
            }
            if !was_visible {
                let _ = cue_win.drain_input_events();
            }
        }
        self.last_cue_key = Some(cache_key);
        self.indicator_screen_rect = Some(next_rect);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_button_tooltip(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        hovered_button: Option<ToolbarButtonId>,
        capsule: &CapsuleLayout,
        work_rect: RectI32,
        dpi: u32,
        theme: ToolbarTheme,
    ) -> Win32Result<()> {
        if self.active_drag.is_some() || self.pressed_toolbar_button.is_some() {
            self.clear_tooltip_state();
            return self.hide_tooltip_handle();
        }

        let Some(btn) = hovered_button else {
            self.clear_tooltip_state();
            return self.hide_tooltip_handle();
        };

        let started_ms = if self.tooltip_hover_button == Some(btn) {
            *self.tooltip_hover_started_ms.get_or_insert(now_ms)
        } else {
            self.tooltip_hover_button = Some(btn);
            self.tooltip_hover_started_ms = Some(now_ms);
            self.tooltip_visible_text = None;
            self.tooltip_screen_rect = None;
            let _ = self.hide_tooltip_handle();
            now_ms
        };

        if now_ms.saturating_sub(started_ms) < TOOLTIP_HOVER_DELAY_MS {
            return Ok(());
        }

        let Some(slot) = capsule.button_slot(btn) else {
            self.clear_tooltip_state();
            return self.hide_tooltip_handle();
        };
        let label = toolbar_button_tooltip_label(btn);
        let rect = render_tooltip_pill(
            &mut self.tooltip_window,
            TOOLBAR_TOOLTIP_WINDOW_OPTIONS,
            d2d,
            label,
            slot.screen_rect,
            work_rect,
            dpi,
            theme,
            self.tooltip_visible_text.as_deref(),
            self.tooltip_screen_rect,
        )?;
        self.tooltip_visible_text = Some(label.to_string());
        self.tooltip_screen_rect = Some(rect);
        Ok(())
    }
}

const fn toolbar_button_tooltip_label(button: ToolbarButtonId) -> &'static str {
    match button {
        ToolbarButtonId::Pip => "画中画 (PiP)",
        ToolbarButtonId::Dark => "智能暗黑模式",
        ToolbarButtonId::Topmost => "置顶窗口",
        ToolbarButtonId::Anchor => "悬浮锚点",
        ToolbarButtonId::Glass => "毛玻璃滤镜",
        ToolbarButtonId::Opacity => "窗口透明度",
    }
}

/// Renders or repositions a click-through, non-activating Direct2D tooltip pill anchored above
/// `anchor_rect` (or below when near the top of `work_rect`), shared by HoverToolbar and PipMiniBar.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_tooltip_pill(
    window_slot: &mut Option<LayeredSurfaceWindow>,
    window_options: LayeredWindowOptions,
    d2d: &mut D2dContext,
    text: &str,
    anchor_rect: RectI32,
    work_rect: RectI32,
    dpi: u32,
    theme: ToolbarTheme,
    prev_text: Option<&str>,
    prev_rect: Option<RectI32>,
) -> Win32Result<RectI32> {
    let char_units: f32 = text
        .chars()
        .map(|ch| if ch.is_ascii() { 0.6 } else { 1.05 })
        .sum();
    let pad_x_dip = 10.0;
    let font_dip = 11.5;
    let total_w = scale_dip_to_px((char_units * font_dip + pad_x_dip * 2.0).max(56.0), dpi).max(48);
    let total_h = scale_dip_to_px(26.0, dpi).max(20);
    let gap = scale_dip_to_px(TOOLTIP_GAP_DIP, dpi).max(3);

    let anchor_cx = anchor_rect.left.saturating_add(anchor_rect.width() / 2);
    let raw_x = anchor_cx.saturating_sub(total_w / 2);
    let above_y = anchor_rect.top.saturating_sub(total_h).saturating_sub(gap);
    let raw_y = if above_y >= work_rect.top {
        above_y
    } else {
        anchor_rect.bottom.saturating_add(gap)
    };
    let (sx, sy) = clamp_position_to_work_area(raw_x, raw_y, total_w, total_h, work_rect);
    let next_rect = RectI32::new(sx, sy, sx.saturating_add(total_w), sy.saturating_add(total_h));
    let size = PixelSize::new_clamped(total_w as u32, total_h as u32);

    let needs_create = match window_slot.as_ref() {
        Some(existing) => !is_valid_window(existing.hwnd_id()),
        None => true,
    };
    if needs_create {
        *window_slot = Some(LayeredSurfaceWindow::create(window_options)?);
    }

    let already_visible = window_slot
        .as_ref()
        .is_some_and(LayeredSurfaceWindow::is_visible);
    if already_visible
        && prev_text == Some(text)
        && prev_rect == Some(next_rect)
        && window_slot.as_ref().and_then(LayeredSurfaceWindow::size_px) == Some(size)
    {
        if let Some(tip_win) = window_slot.as_mut() {
            tip_win.move_without_redraw(sx, sy, Some(HWND_TOPMOST), true)?;
        }
        return Ok(next_rect);
    }

    let font_px = scale_dip_to_px_f32(font_dip, dpi).max(10.0);
    let text_format = d2d.create_text_format(UI_FONT_FAMILY, font_px, false)?;
    let _ = unsafe { text_format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) };
    let _ = unsafe { text_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

    if let Some(tip_win) = window_slot.as_mut() {
        tip_win.render_and_commit(
            d2d,
            sx,
            sy,
            size,
            245,
            Some(HWND_TOPMOST),
            true,
            |rt, _dw, canvas_size| draw_tooltip_pill_frame(rt, canvas_size, dpi, theme, text, &text_format),
        )?;
    }

    Ok(next_rect)
}

fn draw_collapsed_chevron_cue(
    rt: &ID2D1DCRenderTarget,
    canvas_size: PixelSize,
    dpi: u32,
    theme: ToolbarTheme,
    interactive: bool,
    hovered: bool,
    pressed: bool,
) -> Win32Result<()> {
    let palette = ToolbarPalette::for_theme(theme);
    let bg_color = if interactive && pressed {
        palette.active_pill_bg
    } else if interactive && hovered {
        palette.hover_pill_bg
    } else {
        palette.surface_bg
    };
    let fg_color = if interactive && pressed {
        palette.active_icon_fg
    } else {
        palette.icon_fg
    };
    let bg_brush = create_solid_brush(rt, bg_color)?;
    let border_brush = create_solid_brush(rt, palette.surface_border)?;
    let fg_brush = create_solid_brush(rt, fg_color)?;

    let s = |dip: f32| scale_dip_to_px_f32(dip, dpi);
    let border_w = s(if interactive && hovered { 1.3 } else { 1.0 }).max(1.0);
    let half_b = border_w * 0.5;
    let w = canvas_size.width as f32;
    let h = canvas_size.height as f32;
    let radius = if interactive {
        s(7.0).min(h * 0.45).max(3.0)
    } else {
        (h * 0.45).max(3.0)
    };
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: half_b,
            top: half_b,
            right: (w - half_b).max(half_b),
            bottom: (h - half_b).max(half_b),
        },
        radiusX: radius,
        radiusY: radius,
    };

    let cx = w * 0.5;
    let cy = h * 0.52;
    let arm_x = s(if interactive { 5.0 } else { 4.5 });
    let arm_y = s(if interactive { 2.8 } else { 2.4 });
    let stroke = s(if interactive { 1.6 } else { 1.4 }).max(1.2);

    unsafe {
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        rt.FillRoundedRectangle(&rr, &bg_brush);
        rt.DrawRoundedRectangle(&rr, &border_brush, border_w, None);
        rt.DrawLine(
            pt2f(cx - arm_x, cy - arm_y),
            pt2f(cx, cy + arm_y),
            &fg_brush,
            stroke,
            None,
        );
        rt.DrawLine(
            pt2f(cx, cy + arm_y),
            pt2f(cx + arm_x, cy - arm_y),
            &fg_brush,
            stroke,
            None,
        );
    }
    Ok(())
}

fn draw_tooltip_pill_frame(
    rt: &ID2D1DCRenderTarget,
    canvas_size: PixelSize,
    dpi: u32,
    theme: ToolbarTheme,
    text: &str,
    text_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
) -> Win32Result<()> {
    let palette = ToolbarPalette::for_theme(theme);
    let bg_brush = create_solid_brush(rt, palette.surface_bg)?;
    let border_brush = create_solid_brush(rt, palette.surface_border)?;
    let fg_brush = create_solid_brush(rt, palette.icon_fg)?;

    let s = |dip: f32| scale_dip_to_px_f32(dip, dpi);
    let border_w = s(1.0).max(1.0);
    let half_b = border_w * 0.5;
    let w = canvas_size.width as f32;
    let h = canvas_size.height as f32;
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: half_b,
            top: half_b,
            right: (w - half_b).max(half_b),
            bottom: (h - half_b).max(half_b),
        },
        radiusX: s(7.0),
        radiusY: s(7.0),
    };
    let text_rect = D2D_RECT_F {
        left: s(6.0),
        top: 0.0,
        right: (w - s(6.0)).max(s(6.0)),
        bottom: h,
    };

    unsafe {
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        rt.FillRoundedRectangle(&rr, &bg_brush);
        rt.DrawRoundedRectangle(&rr, &border_brush, border_w, None);
    }
    draw_text_line(rt, text, text_format, text_rect, &fg_brush);
    Ok(())
}

const fn button_to_window_action(button: ToolbarButtonId) -> WindowAction {
    match button {
        ToolbarButtonId::Pip => WindowAction::TogglePip,
        ToolbarButtonId::Dark => WindowAction::ToggleDark,
        ToolbarButtonId::Topmost => WindowAction::ToggleTopmost,
        ToolbarButtonId::Anchor => WindowAction::ToggleAnchor,
        ToolbarButtonId::Glass => WindowAction::ToggleGlass,
        ToolbarButtonId::Opacity => WindowAction::ToggleOpacityPreset,
    }
}

fn collect_visible_buttons(config: &AppConfig) -> Vec<ToolbarButtonId> {
    let mut visible = Vec::with_capacity(6);
    for item in &config.hover_toolbar.buttons {
        if item.visible && !visible.contains(&item.id) {
            visible.push(item.id);
        }
    }
    visible
}

fn is_eligible_toolbar_target(hwnd: HwndId) -> bool {
    if !is_valid_window(hwnd)
        || !is_window_visible(hwnd)
        || is_window_minimized(hwnd)
        || is_window_cloaked(hwnd)
    {
        return false;
    }

    let class_name = get_window_class_name(hwnd);
    if class_name.is_empty() || is_shell_or_system_blacklisted_class(&class_name) {
        return false;
    }

    get_extended_frame_bounds(hwnd).is_ok_and(|bounds| bounds.width() > 0 && bounds.height() > 0)
}

fn is_unfocused_cursor_target_allowed(
    hwnd: HwndId,
    excluded_pid: Option<u32>,
    compiled_rules: Option<&CompiledAppRules>,
    registry: &WindowStateRegistry,
) -> bool {
    if !is_eligible_toolbar_target(hwnd) {
        return false;
    }
    if registry.entry(hwnd).is_some() {
        return true;
    }
    if let Some(proc_info) = get_window_process_info(hwnd) {
        if excluded_pid.is_some_and(|pid| proc_info.pid == pid) {
            return false;
        }
        if let Some(rules) = compiled_rules {
            if !rules.is_process_allowed(&proc_info.exe_name) {
                return false;
            }
        }
    }
    true
}

fn probe_top_level_window_at_cursor(cursor_screen: (i32, i32)) -> Option<HwndId> {
    let hit = unsafe {
        WindowFromPoint(POINT {
            x: cursor_screen.0,
            y: cursor_screen.1,
        })
    };
    if hit.0.is_null() {
        return None;
    }
    let root = unsafe { GetAncestor(hit, GA_ROOT) };
    let resolved = if root.0.is_null() { hit } else { root };
    let id = id_from_hwnd(resolved);
    if id.raw() == 0 {
        None
    } else {
        Some(id)
    }
}

fn is_overlay_above_target(overlay_hwnd: HwndId, target_hwnd: HwndId) -> bool {
    let target_raw = hwnd_from_id(target_hwnd);
    let overlay_raw = hwnd_from_id(overlay_hwnd);
    if target_raw.0.is_null() || overlay_raw.0.is_null() {
        return true;
    }
    let target_ex = unsafe { GetWindowLongPtrW(target_raw, GWL_EXSTYLE) } as u32;
    if (target_ex & WS_EX_TOPMOST.0) == 0 {
        return true;
    }
    let mut cur = target_raw;
    for _ in 0..64 {
        cur = match unsafe { GetWindow(cur, GW_HWNDPREV) } {
            Ok(prev) if !prev.0.is_null() => prev,
            _ => return false,
        };
        if cur == overlay_raw {
            return true;
        }
    }
    false
}

fn is_toolbar_window_style_eligible(hwnd: HwndId, registry: &WindowStateRegistry) -> bool {
    if !is_eligible_toolbar_target(hwnd) {
        return false;
    }
    if registry.entry(hwnd).is_some() {
        return true;
    }

    let raw = hwnd_from_id(hwnd);
    let ex_style = unsafe { GetWindowLongPtrW(raw, GWL_EXSTYLE) } as u32;
    let has_app_window = (ex_style & WS_EX_APPWINDOW.0) != 0;
    let has_tool_window = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
    if has_tool_window && !has_app_window {
        return false;
    }
    let owner = unsafe { GetWindow(raw, GW_OWNER) }.unwrap_or_default();
    if !owner.0.is_null() && !has_app_window {
        return false;
    }

    // Ignore borderless floating mini-windows or pinned stickers (e.g. screenshot pins omitting
    // WS_EX_TOOLWINDOW) when they lack standard chrome and are topmost or compact.
    let style = unsafe { GetWindowLongPtrW(raw, GWL_STYLE) } as u32;
    let has_standard_chrome = has_app_window
        || (style & (WS_CAPTION.0 | WS_THICKFRAME.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0)) != 0;
    if !has_standard_chrome {
        if (ex_style & WS_EX_TOPMOST.0) != 0 {
            return false;
        }
        if let Ok(bounds) = get_extended_frame_bounds(hwnd) {
            let dpi = get_dpi_for_hwnd(hwnd);
            let min_w = scale_dip_to_px(MIN_BORDERLESS_TOOLBAR_WIDTH_DIP, dpi);
            let min_h = scale_dip_to_px(MIN_BORDERLESS_TOOLBAR_HEIGHT_DIP, dpi);
            if bounds.width() < min_w || bounds.height() < min_h {
                return false;
            }
        }
    }

    true
}

fn is_hwnd_strictly_below_in_z_order(upper: HWND, candidate_below: HWND) -> bool {
    if upper.0.is_null() || candidate_below.0.is_null() || upper == candidate_below {
        return false;
    }
    let mut cur = upper;
    for _ in 0..MAX_Z_ORDER_PROBE_STEPS {
        cur = match unsafe { GetWindow(cur, GW_HWNDNEXT) } {
            Ok(next) if !next.0.is_null() => next,
            _ => return false,
        };
        if cur == candidate_below {
            return true;
        }
    }
    false
}

/// Returns `true` when `raw`/`hwnd` is a visible, non-shell, non-LumaPane, non-click-through
/// window whose opaque body physically covers `cursor_screen` (including tool/floating windows).
fn does_window_occlude_cursor_at(
    raw: HWND,
    hwnd: HwndId,
    cursor_screen: (i32, i32),
    wfp_root: Option<HwndId>,
    registry: &WindowStateRegistry,
) -> bool {
    if !is_eligible_toolbar_target(hwnd) {
        return false;
    }

    let ex_style = unsafe { GetWindowLongPtrW(raw, GWL_EXSTYLE) } as u32;
    let is_win32_transparent = (ex_style & WS_EX_TRANSPARENT.0) != 0;
    let is_layered = (ex_style & WS_EX_LAYERED.0) != 0;
    let is_click_through = is_win32_transparent
        || registry.entry(hwnd).is_some_and(|entry| entry.click_through);
    if is_click_through {
        return false;
    }

    if !get_extended_frame_bounds(hwnd)
        .is_ok_and(|bounds| bounds.contains_point(cursor_screen.0, cursor_screen.1))
    {
        return false;
    }

    if is_layered {
        let mut layered_alpha = 255u8;
        let mut layered_flags = windows::Win32::UI::WindowsAndMessaging::LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        if unsafe {
            GetLayeredWindowAttributes(raw, None, Some(&mut layered_alpha), Some(&mut layered_flags))
        }
        .is_ok()
            && (layered_flags & LWA_ALPHA).0 != 0
            && layered_alpha == 0
        {
            return false;
        }

        // Only treat a layered window as pass-through if WindowFromPoint actually penetrated it
        // to hit a window strictly below it in Z-order (ignoring higher Z-band system/overlay windows).
        if let Some(wfp) = wfp_root {
            if wfp != hwnd && is_hwnd_strictly_below_in_z_order(raw, hwnd_from_id(wfp)) {
                return false;
            }
        }
    }

    true
}

fn is_target_occluded_at_cursor(
    target_hwnd: HwndId,
    cursor_screen: (i32, i32),
    registry: &WindowStateRegistry,
) -> bool {
    let target_raw = hwnd_from_id(target_hwnd);
    if target_raw.0.is_null() {
        return false;
    }

    let wfp_root = probe_top_level_window_at_cursor(cursor_screen);
    let Ok(mut cur) = (unsafe { GetTopWindow(HWND::default()) }) else {
        return false;
    };

    for _ in 0..MAX_Z_ORDER_PROBE_STEPS {
        if cur.0.is_null() || cur == target_raw {
            return false;
        }
        let hwnd = id_from_hwnd(cur);
        if does_window_occlude_cursor_at(cur, hwnd, cursor_screen, wfp_root, registry) {
            return true;
        }

        cur = match unsafe { GetWindow(cur, GW_HWNDNEXT) } {
            Ok(next) if !next.0.is_null() => next,
            _ => break,
        };
    }

    false
}

fn probe_unoccluded_top_edge_window_at_cursor(
    cursor_screen: (i32, i32),
    mode: ToolbarTriggerMode,
    excluded_pid: Option<u32>,
    compiled_rules: Option<&CompiledAppRules>,
    registry: &WindowStateRegistry,
) -> Option<HwndId> {
    let (cx, cy) = cursor_screen;
    let wfp_root = probe_top_level_window_at_cursor(cursor_screen);
    let mut cur = unsafe { GetTopWindow(HWND::default()) }.ok()?;

    for _ in 0..MAX_Z_ORDER_PROBE_STEPS {
        if cur.0.is_null() {
            break;
        }
        let hwnd = id_from_hwnd(cur);
        if is_toolbar_window_style_eligible(hwnd, registry)
            && is_unfocused_cursor_target_allowed(hwnd, excluded_pid, compiled_rules, registry)
        {
            if let Ok(zone) = compute_trigger_hotzone(hwnd, mode) {
                if zone.contains_point(cx, cy) {
                    return Some(hwnd);
                }
            }
        }

        // Stop walking if any opaque non-click-through window (including third-party topmost
        // stickers or tool windows) physically occludes the cursor so windows underneath cannot
        // trigger through it.
        if does_window_occlude_cursor_at(cur, hwnd, cursor_screen, wfp_root, registry) {
            break;
        }

        cur = match unsafe { GetWindow(cur, GW_HWNDNEXT) } {
            Ok(next) if !next.0.is_null() => next,
            _ => break,
        };
    }

    None
}

#[allow(clippy::too_many_arguments)]
fn collect_candidate_targets(
    cursor_screen: (i32, i32),
    mode: ToolbarTriggerMode,
    active_target: Option<HwndId>,
    cue_target: Option<HwndId>,
    foreground_hwnd: Option<HwndId>,
    excluded_pid: Option<u32>,
    compiled_rules: Option<&CompiledAppRules>,
    registry: &WindowStateRegistry,
) -> Vec<HwndId> {
    let mut candidates = Vec::new();

    // Prioritize the top-most unoccluded window whose trigger hotzone (including the top resize
    // border) contains the cursor, skipping LumaPane's own overlays such as TopmostBorder.
    if let Some(z_hwnd) = probe_unoccluded_top_edge_window_at_cursor(
        cursor_screen,
        mode,
        excluded_pid,
        compiled_rules,
        registry,
    ) {
        candidates.push(z_hwnd);
    }

    for tracked in [active_target, cue_target].into_iter().flatten() {
        if !candidates.contains(&tracked) && is_eligible_toolbar_target(tracked) {
            candidates.push(tracked);
        }
    }

    if let Some(fg) = foreground_hwnd {
        if !candidates.contains(&fg)
            && is_toolbar_window_style_eligible(fg, registry)
            && is_unfocused_cursor_target_allowed(fg, excluded_pid, compiled_rules, registry)
        {
            candidates.push(fg);
        }
    }

    // Include click-through managed windows so ghost windows can always reveal the rescue toolbar.
    let mut ghost_entries: Vec<(bool, HwndId)> = registry
        .entries()
        .filter(|entry| entry.click_through && is_eligible_toolbar_target(entry.hwnd))
        .map(|entry| (entry.is_effectively_topmost(), entry.hwnd))
        .collect();
    ghost_entries.sort_by_key(|(is_topmost, hwnd)| (!*is_topmost, hwnd.raw()));

    for (_, hwnd) in ghost_entries {
        if !candidates.contains(&hwnd) {
            candidates.push(hwnd);
        }
    }

    // Also probe the top-most visible eligible window directly under the cursor so hovering
    // an unfocused window reveals the toolbar without stealing foreground focus.
    if let Some(cursor_hwnd) = probe_top_level_window_at_cursor(cursor_screen) {
        if !candidates.contains(&cursor_hwnd)
            && is_toolbar_window_style_eligible(cursor_hwnd, registry)
            && is_unfocused_cursor_target_allowed(
                cursor_hwnd,
                excluded_pid,
                compiled_rules,
                registry,
            )
        {
            candidates.push(cursor_hwnd);
        }
    }

    candidates
}

fn query_work_rect_for_target(hwnd: HwndId) -> RectI32 {
    get_monitor_bounds_for_hwnd(hwnd)
        .map(|m| m.work_rect)
        .unwrap_or_else(|_| get_virtual_screen_bounds())
}

const fn expand_rect(rect: RectI32, pad: i32) -> RectI32 {
    RectI32::new(
        rect.left.saturating_sub(pad),
        rect.top.saturating_sub(pad),
        rect.right.saturating_add(pad),
        rect.bottom.saturating_add(pad),
    )
}

fn clamp_position_to_work_area(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    work_rect: RectI32,
) -> (i32, i32) {
    if work_rect.width() <= 0 || work_rect.height() <= 0 {
        return (x, y);
    }
    let max_x = work_rect.right.saturating_sub(width).max(work_rect.left);
    let max_y = work_rect.bottom.saturating_sub(height).max(work_rect.top);
    (
        x.clamp(work_rect.left, max_x),
        y.clamp(work_rect.top, max_y),
    )
}

fn smooth_cue_x(current: f32, target: f32, dt_ms: u64) -> f32 {
    let diff = target - current;
    if diff.abs() <= 0.75 || dt_ms >= 100 {
        return target;
    }
    if dt_ms == 0 {
        return current;
    }
    let alpha = 1.0 - (-(dt_ms as f32) / CUE_SMOOTH_TAU_MS).exp();
    let next = current + diff * alpha;
    if (target - next).abs() <= 0.75 {
        target
    } else {
        next
    }
}

fn compute_clickable_cue_rect(
    target_bounds: RectI32,
    trigger_zone: RectI32,
    work_rect: RectI32,
    cursor_x: i32,
    is_maximized: bool,
    dpi: u32,
) -> RectI32 {
    let w = scale_dip_to_px(TOP_EDGE_CUE_WIDTH_DIP, dpi).max(28);
    let h = scale_dip_to_px(TOP_EDGE_CUE_HEIGHT_DIP, dpi).max(14);
    let min_x = trigger_zone.left;
    let max_x = trigger_zone.right.saturating_sub(w).max(min_x);
    let raw_x = cursor_x.saturating_sub(w / 2).clamp(min_x, max_x);
    let raw_y = if is_maximized {
        target_bounds.top
    } else {
        target_bounds
            .top
            .saturating_add(scale_dip_to_px(TOP_EDGE_CUE_RESIZE_CLEARANCE_DIP, dpi).max(3))
    };
    let (sx, sy) = clamp_position_to_work_area(raw_x, raw_y, w, h, work_rect);
    RectI32::new(sx, sy, sx.saturating_add(w), sy.saturating_add(h))
}

fn compute_capsule_layout(
    target_bounds: RectI32,
    trigger_zone: RectI32,
    work_rect: RectI32,
    dpi: u32,
    mode: ToolbarTriggerMode,
    top_edge_anchor: Option<(i32, i32)>,
    visible_buttons: &[ToolbarButtonId],
) -> CapsuleLayout {
    let pad_x = scale_dip_to_px(8.0, dpi).max(2);
    let pad_y = scale_dip_to_px(5.0, dpi).max(2);
    let gap = scale_dip_to_px(4.0, dpi).max(1);
    let btn_h = scale_dip_to_px(30.0, dpi).max(16);
    let std_btn_w = scale_dip_to_px(34.0, dpi).max(18);
    let opacity_btn_w = scale_dip_to_px(58.0, dpi).max(32);

    let mut cur_x = pad_x;
    let mut client_rects = Vec::with_capacity(visible_buttons.len());
    for (idx, &btn) in visible_buttons.iter().enumerate() {
        if idx > 0 {
            cur_x = cur_x.saturating_add(gap);
        }
        let w = if btn == ToolbarButtonId::Opacity {
            opacity_btn_w
        } else {
            std_btn_w
        };
        let rect = RectI32::new(
            cur_x,
            pad_y,
            cur_x.saturating_add(w),
            pad_y.saturating_add(btn_h),
        );
        client_rects.push((btn, rect));
        cur_x = cur_x.saturating_add(w);
    }

    let total_w = cur_x.saturating_add(pad_x).max(1);
    let total_h = pad_y.saturating_add(btn_h).saturating_add(pad_y).max(1);

    let (raw_x, raw_y) = match mode {
        ToolbarTriggerMode::TopEdgeClick | ToolbarTriggerMode::CenterArrow => {
            let (anchor_cx, top_y) = top_edge_anchor.unwrap_or_else(|| {
                (
                    target_bounds.left.saturating_add(target_bounds.width() / 2),
                    target_bounds.top.saturating_add(scale_dip_to_px(
                        TOP_EDGE_CUE_RESIZE_CLEARANCE_DIP
                            + TOP_EDGE_CUE_HEIGHT_DIP
                            + TOP_EDGE_CAPSULE_GAP_DIP,
                        dpi,
                    )),
                )
            });
            (anchor_cx.saturating_sub(total_w / 2), top_y)
        }
        ToolbarTriggerMode::MinimizeButton => (
            trigger_zone.right.saturating_sub(total_w),
            trigger_zone
                .bottom
                .saturating_add(scale_dip_to_px(MINIMIZE_CAPSULE_GAP_DIP, dpi).max(2)),
        ),
    };
    let (screen_x, screen_y) =
        clamp_position_to_work_area(raw_x, raw_y, total_w, total_h, work_rect);

    let screen_rect = RectI32::new(
        screen_x,
        screen_y,
        screen_x.saturating_add(total_w),
        screen_y.saturating_add(total_h),
    );
    let size = PixelSize::new_clamped(total_w as u32, total_h as u32);

    let buttons = client_rects
        .into_iter()
        .map(|(id, client_rect)| ButtonSlot {
            id,
            client_rect,
            screen_rect: RectI32::new(
                screen_x.saturating_add(client_rect.left),
                screen_y.saturating_add(client_rect.top),
                screen_x.saturating_add(client_rect.right),
                screen_y.saturating_add(client_rect.bottom),
            ),
        })
        .collect();

    CapsuleLayout {
        dpi,
        screen_rect,
        size,
        buttons,
    }
}

fn compute_subpanel_layout(
    kind: ToolbarSubPanelKind,
    capsule_rect: RectI32,
    anchor_button_rect: RectI32,
    work_rect: RectI32,
    dpi: u32,
) -> SubPanelLayout {
    let (width, height, controls) = match kind {
        ToolbarSubPanelKind::Opacity => {
            let w = scale_dip_to_px(216.0, dpi).max(120);
            let h = scale_dip_to_px(76.0, dpi).max(56);
            let slider_hit_client = RectI32::new(
                scale_dip_to_px(10.0, dpi),
                scale_dip_to_px(8.0, dpi),
                w.saturating_sub(scale_dip_to_px(50.0, dpi)),
                scale_dip_to_px(40.0, dpi),
            );
            let track_client = RectI32::new(
                scale_dip_to_px(16.0, dpi),
                scale_dip_to_px(21.0, dpi),
                w.saturating_sub(scale_dip_to_px(54.0, dpi)),
                scale_dip_to_px(27.0, dpi),
            );
            let readout_client = RectI32::new(
                w.saturating_sub(scale_dip_to_px(50.0, dpi)),
                scale_dip_to_px(8.0, dpi),
                w.saturating_sub(scale_dip_to_px(12.0, dpi)),
                scale_dip_to_px(40.0, dpi),
            );
            let checkbox_row_client = RectI32::new(
                scale_dip_to_px(8.0, dpi),
                scale_dip_to_px(42.0, dpi),
                w.saturating_sub(scale_dip_to_px(8.0, dpi)),
                h.saturating_sub(scale_dip_to_px(6.0, dpi)),
            );
            let box_size = scale_dip_to_px(14.0, dpi).max(10);
            let box_top = checkbox_row_client
                .top
                .saturating_add((checkbox_row_client.height() - box_size) / 2);
            let box_left = scale_dip_to_px(16.0, dpi);
            let checkbox_box_client = RectI32::new(
                box_left,
                box_top,
                box_left.saturating_add(box_size),
                box_top.saturating_add(box_size),
            );
            (
                w,
                h,
                SubPanelControls::Opacity {
                    slider_hit_client,
                    track_client,
                    readout_client,
                    checkbox_row_client,
                    checkbox_box_client,
                },
            )
        }
        ToolbarSubPanelKind::Pip => {
            let w = scale_dip_to_px(168.0, dpi).max(110);
            let h = scale_dip_to_px(106.0, dpi).max(78);
            let pad_x = scale_dip_to_px(8.0, dpi);
            let row_h = scale_dip_to_px(28.0, dpi).max(20);
            let gap_y = scale_dip_to_px(3.0, dpi).max(1);
            let y0 = scale_dip_to_px(8.0, dpi);
            let y1 = y0.saturating_add(row_h).saturating_add(gap_y);
            let y2 = y1.saturating_add(row_h).saturating_add(gap_y);
            (
                w,
                h,
                SubPanelControls::Pip {
                    crop_row_client: RectI32::new(
                        pad_x,
                        y0,
                        w.saturating_sub(pad_x),
                        y0.saturating_add(row_h),
                    ),
                    interact_row_client: RectI32::new(
                        pad_x,
                        y1,
                        w.saturating_sub(pad_x),
                        y1.saturating_add(row_h),
                    ),
                    hide_orig_row_client: RectI32::new(
                        pad_x,
                        y2,
                        w.saturating_sub(pad_x),
                        y2.saturating_add(row_h),
                    ),
                },
            )
        }
        ToolbarSubPanelKind::Glass => {
            let w = scale_dip_to_px(220.0, dpi).max(120);
            let h = scale_dip_to_px(64.0, dpi).max(48);
            let header_label_client = RectI32::new(
                scale_dip_to_px(14.0, dpi),
                scale_dip_to_px(8.0, dpi),
                w / 2 + scale_dip_to_px(16.0, dpi),
                scale_dip_to_px(28.0, dpi),
            );
            let header_value_client = RectI32::new(
                w / 2,
                scale_dip_to_px(8.0, dpi),
                w.saturating_sub(scale_dip_to_px(14.0, dpi)),
                scale_dip_to_px(28.0, dpi),
            );
            let slider_hit_client = RectI32::new(
                scale_dip_to_px(10.0, dpi),
                scale_dip_to_px(28.0, dpi),
                w.saturating_sub(scale_dip_to_px(10.0, dpi)),
                h.saturating_sub(scale_dip_to_px(6.0, dpi)),
            );
            let track_client = RectI32::new(
                scale_dip_to_px(16.0, dpi),
                scale_dip_to_px(40.0, dpi),
                w.saturating_sub(scale_dip_to_px(16.0, dpi)),
                scale_dip_to_px(46.0, dpi),
            );
            (
                w,
                h,
                SubPanelControls::Glass {
                    header_label_client,
                    header_value_client,
                    slider_hit_client,
                    track_client,
                },
            )
        }
    };

    let anchor_cx = anchor_button_rect
        .left
        .saturating_add(anchor_button_rect.width() / 2);
    let raw_x = anchor_cx.saturating_sub(width / 2);
    let gap_px = scale_dip_to_px(SUBPANEL_GAP_DIP, dpi).max(2);
    let raw_y = capsule_rect.bottom.saturating_add(gap_px);
    let (screen_x, screen_y) = clamp_position_to_work_area(raw_x, raw_y, width, height, work_rect);

    SubPanelLayout {
        kind,
        dpi,
        screen_rect: RectI32::new(
            screen_x,
            screen_y,
            screen_x.saturating_add(width),
            screen_y.saturating_add(height),
        ),
        size: PixelSize::new_clamped(width as u32, height as u32),
        controls,
    }
}

#[must_use]
fn map_x_to_opacity_percent(x: i32, track_left: i32, track_right: i32) -> u8 {
    let span = track_right.saturating_sub(track_left).max(1) as f32;
    let ratio = (x.saturating_sub(track_left) as f32 / span).clamp(0.0, 1.0);
    (10.0 + ratio * 90.0).round().clamp(10.0, 100.0) as u8
}

#[must_use]
fn map_x_to_blur_radius(x: i32, track_left: i32, track_right: i32) -> f32 {
    let span = track_right.saturating_sub(track_left).max(1) as f32;
    let ratio = (x.saturating_sub(track_left) as f32 / span).clamp(0.0, 1.0);
    let range = GLASS_BLUR_MAX_PX - GLASS_BLUR_MIN_PX;
    let raw = GLASS_BLUR_MIN_PX + ratio * range;
    ((raw * 10.0).round() / 10.0).clamp(GLASS_BLUR_MIN_PX, GLASS_BLUR_MAX_PX)
}

#[must_use]
fn quantize_blur_tenths(radius: f32) -> u16 {
    if !radius.is_finite() {
        return 180;
    }
    (radius.clamp(GLASS_BLUR_MIN_PX, GLASS_BLUR_MAX_PX) * 10.0)
        .round()
        .clamp(GLASS_BLUR_MIN_PX * 10.0, GLASS_BLUR_MAX_PX * 10.0) as u16
}

#[must_use]
fn step_opacity_percent_by_wheel(current: u8, delta: i16) -> u8 {
    if delta == 0 {
        return current.clamp(10, 100);
    }
    let steps = if delta > 0 {
        (i32::from(delta) / 120).max(1)
    } else {
        (i32::from(delta) / 120).min(-1)
    };
    (i32::from(current) + steps * 5).clamp(10, 100) as u8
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

const fn pt2f(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

const fn to_d2d_rect(rect: RectI32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.left as f32,
        top: rect.top as f32,
        right: rect.right as f32,
        bottom: rect.bottom as f32,
    }
}

fn draw_text_line(
    rt: &ID2D1DCRenderTarget,
    text: &str,
    format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    rect: D2D_RECT_F,
    brush: &ID2D1SolidColorBrush,
) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return;
    }
    unsafe {
        rt.DrawText(
            &wide,
            format,
            &rect,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

fn draw_main_capsule_frame(
    rt: &ID2D1DCRenderTarget,
    canvas_size: PixelSize,
    layout: &CapsuleLayout,
    theme: ToolbarTheme,
    state: &ToolbarTargetState,
    hovered_button: Option<ToolbarButtonId>,
    text_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
) -> Win32Result<()> {
    let palette = ToolbarPalette::for_theme(theme);
    let bg_brush = create_solid_brush(rt, palette.surface_bg)?;
    let border_brush = create_solid_brush(rt, palette.surface_border)?;
    let hover_brush = create_solid_brush(rt, palette.hover_pill_bg)?;
    let active_brush = create_solid_brush(rt, palette.active_pill_bg)?;
    let icon_brush = create_solid_brush(rt, palette.icon_fg)?;
    let active_icon_brush = create_solid_brush(rt, palette.active_icon_fg)?;

    let border_w = scale_dip_to_px_f32(1.0, layout.dpi).max(1.0);
    let half_border = border_w * 0.5;
    let outer_rect = D2D_RECT_F {
        left: half_border,
        top: half_border,
        right: (canvas_size.width as f32 - half_border).max(half_border),
        bottom: (canvas_size.height as f32 - half_border).max(half_border),
    };
    let capsule_radius = (canvas_size.height as f32) * 0.5;
    let outer_rr = D2D1_ROUNDED_RECT {
        rect: outer_rect,
        radiusX: capsule_radius,
        radiusY: capsule_radius,
    };

    unsafe {
        rt.FillRoundedRectangle(&outer_rr, &bg_brush);
        rt.DrawRoundedRectangle(&outer_rr, &border_brush, border_w, None);
    }

    let pill_radius = scale_dip_to_px_f32(8.0, layout.dpi);
    for slot in &layout.buttons {
        let is_active = state.is_button_active(slot.id);
        let is_hovered = hovered_button == Some(slot.id);
        let pill_rect = to_d2d_rect(slot.client_rect);
        let pill_rr = D2D1_ROUNDED_RECT {
            rect: pill_rect,
            radiusX: pill_radius,
            radiusY: pill_radius,
        };

        if is_active {
            unsafe {
                rt.FillRoundedRectangle(&pill_rr, &active_brush);
            }
            if theme == ToolbarTheme::Accent {
                unsafe {
                    rt.DrawRoundedRectangle(&pill_rr, &active_icon_brush, border_w, None);
                }
            }
        } else if is_hovered {
            unsafe {
                rt.FillRoundedRectangle(&pill_rr, &hover_brush);
            }
        }

        let fg_color = if is_active {
            palette.active_icon_fg
        } else {
            palette.icon_fg
        };
        let fg_brush = if is_active {
            &active_icon_brush
        } else {
            &icon_brush
        };

        draw_vector_button_icon(
            rt,
            slot.id,
            slot.client_rect,
            layout.dpi,
            fg_color,
            fg_brush,
            state.opacity_percent,
            text_format,
        )?;
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_vector_button_icon(
    rt: &ID2D1DCRenderTarget,
    button: ToolbarButtonId,
    rect: RectI32,
    dpi: u32,
    fg_color: D2D1_COLOR_F,
    fg_brush: &ID2D1SolidColorBrush,
    opacity_percent: u8,
    text_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
) -> Win32Result<()> {
    let s = |dip: f32| scale_dip_to_px_f32(dip, dpi);
    let stroke = s(1.6).max(1.2);
    let cx = rect.left as f32 + (rect.width() as f32) * 0.5;
    let cy = rect.top as f32 + (rect.height() as f32) * 0.5;

    match button {
        ToolbarButtonId::Pip => {
            let outer = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - s(7.5),
                    top: cy - s(5.8),
                    right: cx + s(7.5),
                    bottom: cy + s(5.8),
                },
                radiusX: s(1.8),
                radiusY: s(1.8),
            };
            let inner = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - s(0.4),
                    top: cy - s(0.2),
                    right: cx + s(5.8),
                    bottom: cy + s(4.2),
                },
                radiusX: s(1.2),
                radiusY: s(1.2),
            };
            unsafe {
                rt.DrawRoundedRectangle(&outer, fg_brush, stroke, None);
                rt.FillRoundedRectangle(&inner, fg_brush);
            }
        }
        ToolbarButtonId::Dark => {
            let r = s(6.2);
            let ellipse = D2D1_ELLIPSE {
                point: pt2f(cx, cy),
                radiusX: r,
                radiusY: r,
            };
            let right_half_clip = D2D_RECT_F {
                left: cx,
                top: cy - r - stroke,
                right: cx + r + stroke,
                bottom: cy + r + stroke,
            };
            unsafe {
                rt.DrawEllipse(&ellipse, fg_brush, stroke, None);
                rt.PushAxisAlignedClip(&right_half_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                rt.FillEllipse(&ellipse, fg_brush);
                rt.PopAxisAlignedClip();
            }
        }
        ToolbarButtonId::Topmost => unsafe {
            rt.DrawLine(
                pt2f(cx - s(5.5), cy - s(6.2)),
                pt2f(cx + s(5.5), cy - s(6.2)),
                fg_brush,
                stroke,
                None,
            );
            rt.DrawLine(
                pt2f(cx, cy + s(6.4)),
                pt2f(cx, cy - s(3.8)),
                fg_brush,
                stroke,
                None,
            );
            rt.DrawLine(
                pt2f(cx - s(4.4), cy + s(0.6)),
                pt2f(cx, cy - s(3.8)),
                fg_brush,
                stroke,
                None,
            );
            rt.DrawLine(
                pt2f(cx + s(4.4), cy + s(0.6)),
                pt2f(cx, cy - s(3.8)),
                fg_brush,
                stroke,
                None,
            );
        },
        ToolbarButtonId::Anchor => {
            let ring = D2D1_ELLIPSE {
                point: pt2f(cx, cy - s(4.6)),
                radiusX: s(2.1),
                radiusY: s(2.1),
            };
            unsafe {
                rt.DrawEllipse(&ring, fg_brush, stroke, None);
                rt.DrawLine(
                    pt2f(cx, cy - s(2.5)),
                    pt2f(cx, cy + s(6.4)),
                    fg_brush,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    pt2f(cx - s(3.8), cy - s(0.4)),
                    pt2f(cx + s(3.8), cy - s(0.4)),
                    fg_brush,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    pt2f(cx - s(5.4), cy + s(2.8)),
                    pt2f(cx, cy + s(6.6)),
                    fg_brush,
                    stroke,
                    None,
                );
                rt.DrawLine(
                    pt2f(cx + s(5.4), cy + s(2.8)),
                    pt2f(cx, cy + s(6.6)),
                    fg_brush,
                    stroke,
                    None,
                );
            }
        }
        ToolbarButtonId::Glass => {
            let back_fill = create_solid_brush(
                rt,
                D2D1_COLOR_F {
                    a: (fg_color.a * 0.25).clamp(0.0, 1.0),
                    ..fg_color
                },
            )?;
            let front_fill = create_solid_brush(
                rt,
                D2D1_COLOR_F {
                    a: (fg_color.a * 0.45).clamp(0.0, 1.0),
                    ..fg_color
                },
            )?;
            let back_pane = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - s(6.4),
                    top: cy - s(6.0),
                    right: cx + s(2.2),
                    bottom: cy + s(2.4),
                },
                radiusX: s(1.8),
                radiusY: s(1.8),
            };
            let front_pane = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - s(2.2),
                    top: cy - s(2.0),
                    right: cx + s(6.4),
                    bottom: cy + s(6.4),
                },
                radiusX: s(1.8),
                radiusY: s(1.8),
            };
            unsafe {
                rt.FillRoundedRectangle(&back_pane, &back_fill);
                rt.DrawRoundedRectangle(&back_pane, fg_brush, stroke * 0.85, None);
                rt.FillRoundedRectangle(&front_pane, &front_fill);
                rt.DrawRoundedRectangle(&front_pane, fg_brush, stroke, None);
                // Top-right sparkle cross
                let sx = cx + s(5.6);
                let sy = cy - s(5.2);
                rt.DrawLine(
                    pt2f(sx - s(1.8), sy),
                    pt2f(sx + s(1.8), sy),
                    fg_brush,
                    stroke * 0.8,
                    None,
                );
                rt.DrawLine(
                    pt2f(sx, sy - s(1.8)),
                    pt2f(sx, sy + s(1.8)),
                    fg_brush,
                    stroke * 0.8,
                    None,
                );
            }
        }
        ToolbarButtonId::Opacity => {
            let icon_cx = rect.left as f32 + s(13.5);
            let r = s(4.6);
            let soft_fill = create_solid_brush(
                rt,
                D2D1_COLOR_F {
                    a: (fg_color.a * 0.35).clamp(0.0, 1.0),
                    ..fg_color
                },
            )?;
            let strong_fill = create_solid_brush(
                rt,
                D2D1_COLOR_F {
                    a: (fg_color.a * 0.72).clamp(0.0, 1.0),
                    ..fg_color
                },
            )?;
            let left_circle = D2D1_ELLIPSE {
                point: pt2f(icon_cx - s(2.6), cy),
                radiusX: r,
                radiusY: r,
            };
            let right_circle = D2D1_ELLIPSE {
                point: pt2f(icon_cx + s(2.6), cy),
                radiusX: r,
                radiusY: r,
            };
            unsafe {
                rt.FillEllipse(&left_circle, &soft_fill);
                rt.DrawEllipse(&left_circle, fg_brush, stroke * 0.8, None);
                rt.FillEllipse(&right_circle, &strong_fill);
                rt.DrawEllipse(&right_circle, fg_brush, stroke * 0.8, None);
            }

            let label = format!("{opacity_percent}%");
            let text_rect = D2D_RECT_F {
                left: rect.left as f32 + s(23.0),
                top: rect.top as f32,
                right: rect.right as f32 - s(3.0),
                bottom: rect.bottom as f32,
            };
            draw_text_line(rt, &label, text_format, text_rect, fg_brush);
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_subpanel_frame(
    rt: &ID2D1DCRenderTarget,
    canvas_size: PixelSize,
    layout: &SubPanelLayout,
    theme: ToolbarTheme,
    state: &ToolbarTargetState,
    hovered_discrete: Option<SubPanelDiscreteControl>,
    label_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    value_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
) -> Win32Result<()> {
    let palette = ToolbarPalette::for_theme(theme);
    let bg_brush = create_solid_brush(rt, palette.surface_bg)?;
    let border_brush = create_solid_brush(rt, palette.surface_border)?;
    let hover_brush = create_solid_brush(rt, palette.hover_pill_bg)?;
    let active_brush = create_solid_brush(rt, palette.active_pill_bg)?;
    let fg_brush = create_solid_brush(rt, palette.icon_fg)?;
    let muted_brush = create_solid_brush(rt, palette.muted_fg)?;
    let active_fg_brush = create_solid_brush(rt, palette.active_icon_fg)?;
    let track_bg_brush = create_solid_brush(rt, palette.track_bg)?;
    let track_fill_brush = create_solid_brush(rt, palette.track_fill)?;
    let thumb_brush = create_solid_brush(rt, palette.thumb_fill)?;

    let s = |dip: f32| scale_dip_to_px_f32(dip, layout.dpi);
    let border_w = s(1.0).max(1.0);
    let half_b = border_w * 0.5;
    let outer_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: half_b,
            top: half_b,
            right: (canvas_size.width as f32 - half_b).max(half_b),
            bottom: (canvas_size.height as f32 - half_b).max(half_b),
        },
        radiusX: s(12.0),
        radiusY: s(12.0),
    };

    unsafe {
        rt.FillRoundedRectangle(&outer_rr, &bg_brush);
        rt.DrawRoundedRectangle(&outer_rr, &border_brush, border_w, None);
    }

    match &layout.controls {
        SubPanelControls::Opacity {
            track_client,
            readout_client,
            checkbox_row_client,
            checkbox_box_client,
            ..
        } => {
            let ratio =
                ((f32::from(state.opacity_percent.clamp(10, 100)) - 10.0) / 90.0).clamp(0.0, 1.0);
            draw_slider_control(
                rt,
                *track_client,
                ratio,
                layout.dpi,
                &track_bg_brush,
                &track_fill_brush,
                &thumb_brush,
                &border_brush,
            );

            let pct_label = format!("{}%", state.opacity_percent.clamp(10, 100));
            draw_text_line(
                rt,
                &pct_label,
                value_format,
                to_d2d_rect(*readout_client),
                &fg_brush,
            );

            if hovered_discrete == Some(SubPanelDiscreteControl::OpacityClickThrough) {
                let row_rr = D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(*checkbox_row_client),
                    radiusX: s(6.0),
                    radiusY: s(6.0),
                };
                unsafe {
                    rt.FillRoundedRectangle(&row_rr, &hover_brush);
                }
            }

            draw_checkbox_indicator(
                rt,
                *checkbox_box_client,
                state.click_through,
                layout.dpi,
                &active_brush,
                &border_brush,
                &active_fg_brush,
            );

            let label_rect = D2D_RECT_F {
                left: checkbox_box_client.right as f32 + s(8.0),
                top: checkbox_row_client.top as f32,
                right: checkbox_row_client.right as f32 - s(6.0),
                bottom: checkbox_row_client.bottom as f32,
            };
            draw_text_line(rt, "点击穿透", label_format, label_rect, &fg_brush);
        }
        SubPanelControls::Pip {
            crop_row_client,
            interact_row_client,
            hide_orig_row_client,
        } => {
            draw_pip_action_row(
                rt,
                *crop_row_client,
                "局部裁剪",
                false,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::PipItem(PipSubPanelItem::StartCrop)),
                None,
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                &fg_brush,
                &active_fg_brush,
                &border_brush,
            );
            draw_pip_action_row(
                rt,
                *interact_row_client,
                "交互模式",
                state.pip_interact,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::PipItem(
                        PipSubPanelItem::ToggleInteract,
                    )),
                None,
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                &fg_brush,
                &active_fg_brush,
                &border_brush,
            );
            draw_pip_action_row(
                rt,
                *hide_orig_row_client,
                "隐藏原窗",
                false,
                hovered_discrete
                    == Some(SubPanelDiscreteControl::PipItem(
                        PipSubPanelItem::ToggleHideOriginal,
                    )),
                Some(state.pip_hide_original),
                layout.dpi,
                label_format,
                &hover_brush,
                &active_brush,
                &fg_brush,
                &active_fg_brush,
                &border_brush,
            );
        }
        SubPanelControls::Glass {
            header_label_client,
            header_value_client,
            track_client,
            ..
        } => {
            draw_text_line(
                rt,
                "模糊半径",
                label_format,
                to_d2d_rect(*header_label_client),
                &muted_brush,
            );
            let blur_clamped = if state.glass_blur_radius.is_finite() {
                state
                    .glass_blur_radius
                    .clamp(GLASS_BLUR_MIN_PX, GLASS_BLUR_MAX_PX)
            } else {
                18.0
            };
            let blur_label = format!("{:.0} px", blur_clamped.round());
            draw_text_line(
                rt,
                &blur_label,
                value_format,
                to_d2d_rect(*header_value_client),
                &fg_brush,
            );

            let ratio = ((blur_clamped - GLASS_BLUR_MIN_PX)
                / (GLASS_BLUR_MAX_PX - GLASS_BLUR_MIN_PX))
                .clamp(0.0, 1.0);
            draw_slider_control(
                rt,
                *track_client,
                ratio,
                layout.dpi,
                &track_bg_brush,
                &track_fill_brush,
                &thumb_brush,
                &border_brush,
            );
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_slider_control(
    rt: &ID2D1DCRenderTarget,
    track: RectI32,
    ratio: f32,
    dpi: u32,
    track_bg: &ID2D1SolidColorBrush,
    track_fill: &ID2D1SolidColorBrush,
    thumb_fill: &ID2D1SolidColorBrush,
    border_brush: &ID2D1SolidColorBrush,
) {
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let track_f = to_d2d_rect(track);
    let track_r = (track.height() as f32) * 0.5;
    let bg_rr = D2D1_ROUNDED_RECT {
        rect: track_f,
        radiusX: track_r,
        radiusY: track_r,
    };

    let thumb_x = track_f.left + (track_f.right - track_f.left) * clamped;
    let thumb_y = (track_f.top + track_f.bottom) * 0.5;
    let fill_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: track_f.left,
            top: track_f.top,
            right: thumb_x.max(track_f.left + 1.0),
            bottom: track_f.bottom,
        },
        radiusX: track_r,
        radiusY: track_r,
    };

    let thumb_r = scale_dip_to_px_f32(6.5, dpi).max(4.5);
    let thumb_ellipse = D2D1_ELLIPSE {
        point: pt2f(thumb_x, thumb_y),
        radiusX: thumb_r,
        radiusY: thumb_r,
    };

    unsafe {
        rt.FillRoundedRectangle(&bg_rr, track_bg);
        rt.FillRoundedRectangle(&fill_rr, track_fill);
        rt.FillEllipse(&thumb_ellipse, thumb_fill);
        rt.DrawEllipse(&thumb_ellipse, border_brush, 1.0, None);
    }
}

fn draw_checkbox_indicator(
    rt: &ID2D1DCRenderTarget,
    box_rect: RectI32,
    checked: bool,
    dpi: u32,
    active_brush: &ID2D1SolidColorBrush,
    border_brush: &ID2D1SolidColorBrush,
    check_brush: &ID2D1SolidColorBrush,
) {
    let s = |dip: f32| scale_dip_to_px_f32(dip, dpi);
    let box_f = to_d2d_rect(box_rect);
    let rr = D2D1_ROUNDED_RECT {
        rect: box_f,
        radiusX: s(3.5),
        radiusY: s(3.5),
    };

    if checked {
        let w = box_f.right - box_f.left;
        let h = box_f.bottom - box_f.top;
        let p0 = pt2f(box_f.left + w * 0.22, box_f.top + h * 0.52);
        let p1 = pt2f(box_f.left + w * 0.44, box_f.top + h * 0.74);
        let p2 = pt2f(box_f.left + w * 0.78, box_f.top + h * 0.28);
        let stroke = s(1.6).max(1.2);
        unsafe {
            rt.FillRoundedRectangle(&rr, active_brush);
            rt.DrawLine(p0, p1, check_brush, stroke, None);
            rt.DrawLine(p1, p2, check_brush, stroke, None);
        }
    } else {
        unsafe {
            rt.DrawRoundedRectangle(&rr, border_brush, s(1.2).max(1.0), None);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pip_action_row(
    rt: &ID2D1DCRenderTarget,
    row_rect: RectI32,
    label: &str,
    active_highlight: bool,
    hovered: bool,
    trailing_checkbox: Option<bool>,
    dpi: u32,
    label_format: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    hover_brush: &ID2D1SolidColorBrush,
    active_brush: &ID2D1SolidColorBrush,
    fg_brush: &ID2D1SolidColorBrush,
    active_fg_brush: &ID2D1SolidColorBrush,
    border_brush: &ID2D1SolidColorBrush,
) {
    let s = |dip: f32| scale_dip_to_px_f32(dip, dpi);
    let row_rr = D2D1_ROUNDED_RECT {
        rect: to_d2d_rect(row_rect),
        radiusX: s(7.0),
        radiusY: s(7.0),
    };

    if active_highlight {
        unsafe {
            rt.FillRoundedRectangle(&row_rr, active_brush);
        }
    } else if hovered {
        unsafe {
            rt.FillRoundedRectangle(&row_rr, hover_brush);
        }
    }

    let text_brush = if active_highlight {
        active_fg_brush
    } else {
        fg_brush
    };

    let right_pad = if trailing_checkbox.is_some() {
        s(28.0)
    } else {
        s(10.0)
    };
    let text_rect = D2D_RECT_F {
        left: row_rect.left as f32 + s(10.0),
        top: row_rect.top as f32,
        right: (row_rect.right as f32 - right_pad).max(row_rect.left as f32 + s(12.0)),
        bottom: row_rect.bottom as f32,
    };
    draw_text_line(rt, label, label_format, text_rect, text_brush);

    if let Some(checked) = trailing_checkbox {
        let box_sz = scale_dip_to_px(14.0, dpi).max(10);
        let box_right = row_rect.right.saturating_sub(scale_dip_to_px(10.0, dpi));
        let box_left = box_right.saturating_sub(box_sz);
        let box_top = row_rect
            .top
            .saturating_add((row_rect.height() - box_sz) / 2);
        let box_rect = RectI32::new(box_left, box_top, box_right, box_top.saturating_add(box_sz));
        draw_checkbox_indicator(
            rt,
            box_rect,
            checked,
            dpi,
            active_brush,
            border_brush,
            active_fg_brush,
        );
    }
}

#[cfg(test)]
mod tests {
    use lumapane_win32::BASE_DPI;

    use super::*;
    use crate::d2d::PremultipliedDibSurface;

    #[test]
    fn center_arrow_hotzone_scales_with_dpi_and_clamps_to_narrow_windows() {
        // 600px wide window -> 40% central band = ±120px around center (400) = [280..520].
        let medium_bounds = RectI32::new(100, 200, 700, 600);
        let hz_96 = compute_center_arrow_hotzone(medium_bounds, BASE_DPI);
        assert_eq!(hz_96, RectI32::new(400 - 120, 200 - 6, 400 + 120, 212));

        // 1200px wide window -> 40% central band = ±240px around center (700) = [460..940].
        let wide_bounds = RectI32::new(100, 200, 1300, 800);
        let hz_wide = compute_center_arrow_hotzone(wide_bounds, BASE_DPI);
        assert_eq!(hz_wide, RectI32::new(700 - 240, 200 - 6, 700 + 240, 212));

        // At 144 DPI on 600px window, min_half (80dp * 1.5 = 120px) matches 20% = 120px,
        // while outer_pad = 9px and inner_h = 18px.
        let hz_144 = compute_center_arrow_hotzone(medium_bounds, 144);
        assert_eq!(hz_144, RectI32::new(400 - 120, 200 - 9, 400 + 120, 218));

        // Narrow window clamps cleanly to [left..right].
        let narrow_bounds = RectI32::new(300, 150, 360, 156);
        let hz_clamped = compute_center_arrow_hotzone(narrow_bounds, BASE_DPI);
        assert_eq!(hz_clamped, RectI32::new(300, 150 - 6, 360, 156));
    }

    #[test]
    fn top_edge_hotzone_spans_full_width_excludes_caption_buttons_and_covers_resize_border() {
        let bounds = RectI32::new(100, 200, 900, 700);
        let hz = compute_top_edge_hotzone(bounds, 196, Some(760), BASE_DPI);
        assert_eq!(hz, RectI32::new(108, 194, 760, 212));

        // When raw window top extends even higher than the default 6dp outer pad, cover it too.
        let hz_tall_frame = compute_top_edge_hotzone(bounds, 190, Some(760), BASE_DPI);
        assert_eq!(hz_tall_frame.top, 190);

        // On narrow windows where caption exclusion would collapse the span, fall back gracefully.
        let narrow = RectI32::new(100, 200, 220, 400);
        let hz_narrow = compute_top_edge_hotzone(narrow, 200, Some(120), BASE_DPI);
        assert_eq!(hz_narrow, RectI32::new(108, 194, 212, 212));
    }

    #[test]
    fn slider_and_wheel_mappings_clamp_and_interpolate_accurately() {
        assert_eq!(map_x_to_opacity_percent(0, 20, 120), 10);
        assert_eq!(map_x_to_opacity_percent(20, 20, 120), 10);
        assert_eq!(map_x_to_opacity_percent(70, 20, 120), 55);
        assert_eq!(map_x_to_opacity_percent(120, 20, 120), 100);
        assert_eq!(map_x_to_opacity_percent(999, 20, 120), 100);

        assert!((map_x_to_blur_radius(0, 20, 140) - 2.0).abs() < 1e-4);
        assert!((map_x_to_blur_radius(80, 20, 140) - 25.0).abs() < 1e-4);
        assert!((map_x_to_blur_radius(140, 20, 140) - 48.0).abs() < 1e-4);

        // Extreme i32 bounds must saturate without signed subtraction overflow.
        assert_eq!(map_x_to_opacity_percent(i32::MIN, 100, 300), 10);
        assert_eq!(map_x_to_opacity_percent(i32::MAX, -100, 100), 100);
        assert!((map_x_to_blur_radius(i32::MIN, 100, 300) - 2.0).abs() < 1e-4);
        assert!((map_x_to_blur_radius(i32::MAX, -100, 100) - 48.0).abs() < 1e-4);

        assert_eq!(step_opacity_percent_by_wheel(75, 120), 80);
        assert_eq!(step_opacity_percent_by_wheel(75, -240), 65);
        assert_eq!(step_opacity_percent_by_wheel(98, 120), 100);
        assert_eq!(step_opacity_percent_by_wheel(12, -120), 10);
    }

    #[test]
    fn direct2d_capsule_and_subpanels_render_distinct_themes_without_empty_surfaces() {
        let mut d2d = D2dContext::new().expect("D2dContext::new");
        let bounds = RectI32::new(100, 100, 700, 500);
        let trigger = compute_center_arrow_hotzone(bounds, BASE_DPI);
        let work = RectI32::new(0, 0, 1920, 1040);
        let layout = compute_capsule_layout(
            bounds,
            trigger,
            work,
            BASE_DPI,
            ToolbarTriggerMode::CenterArrow,
            None,
            &ToolbarButtonId::ALL,
        );
        let state = ToolbarTargetState {
            topmost: true,
            opacity_percent: 75,
            click_through: true,
            pip_active: true,
            pip_interact: true,
            dark_active: false,
            glass_active: true,
            anchor_active: false,
            pip_hide_original: true,
            glass_blur_radius: 24.0,
        };

        let text_format = d2d
            .create_text_format(UI_FONT_FAMILY, 11.0, true)
            .expect("text format");

        let mut theme_samples = Vec::new();
        for theme in [
            ToolbarTheme::Dark,
            ToolbarTheme::Light,
            ToolbarTheme::Accent,
        ] {
            let mut dib = PremultipliedDibSurface::new(layout.size).expect("capsule dib");
            d2d.render_to_dib(&mut dib, |rt, _dw, sz| {
                draw_main_capsule_frame(
                    rt,
                    sz,
                    &layout,
                    theme,
                    &state,
                    Some(ToolbarButtonId::Dark),
                    &text_format,
                )
            })
            .expect("render capsule theme");

            // Sample inside top-left capsule padding (x = 5, y = h / 2) for pure capsule surface bg.
            let sample = dib
                .pixel_bgra(5, layout.size.height / 2)
                .expect("capsule bg sample");
            assert!(sample[3] > 200, "capsule background must be opaque-ish");
            theme_samples.push(sample);
        }

        // Dark has low brightness, Light has high brightness, Accent has strong blue channel.
        assert!(theme_samples[0][2] < 50 && theme_samples[0][0] < 50);
        assert!(theme_samples[1][2] > 200 && theme_samples[1][0] > 200);
        assert!(theme_samples[2][0] > theme_samples[2][2] + 80);

        // Render all 3 sub-panel kinds cleanly onto DIB surfaces.
        let label_fmt = d2d
            .create_text_format(UI_FONT_FAMILY, 12.0, false)
            .expect("label fmt");
        let value_fmt = d2d
            .create_text_format(UI_FONT_FAMILY, 12.0, true)
            .expect("value fmt");

        for kind in [
            ToolbarSubPanelKind::Opacity,
            ToolbarSubPanelKind::Pip,
            ToolbarSubPanelKind::Glass,
        ] {
            let anchor_rect = layout
                .button_slot(kind.anchor_button())
                .expect("anchor slot")
                .screen_rect;
            let sub_layout =
                compute_subpanel_layout(kind, layout.screen_rect, anchor_rect, work, BASE_DPI);
            let mut sub_dib = PremultipliedDibSurface::new(sub_layout.size).expect("subpanel dib");
            d2d.render_to_dib(&mut sub_dib, |rt, _dw, sz| {
                draw_subpanel_frame(
                    rt,
                    sz,
                    &sub_layout,
                    ToolbarTheme::Dark,
                    &state,
                    None,
                    &label_fmt,
                    &value_fmt,
                )
            })
            .expect("render subpanel");

            let center_px = sub_dib
                .pixel_bgra(sub_layout.size.width / 2, sub_layout.size.height / 2)
                .expect("subpanel center pixel");
            assert!(center_px[3] > 200);
        }

        // Non-finite glass_blur_radius (NaN / Inf) must render safely without propagating NaN to Direct2D.
        let glass_anchor = layout
            .button_slot(ToolbarButtonId::Glass)
            .expect("glass slot")
            .screen_rect;
        let glass_sub = compute_subpanel_layout(
            ToolbarSubPanelKind::Glass,
            layout.screen_rect,
            glass_anchor,
            work,
            BASE_DPI,
        );
        let mut nan_state = state.clone();
        nan_state.glass_blur_radius = f32::NAN;
        let mut nan_dib = PremultipliedDibSurface::new(glass_sub.size).expect("nan glass dib");
        d2d.render_to_dib(&mut nan_dib, |rt, _dw, sz| {
            draw_subpanel_frame(
                rt,
                sz,
                &glass_sub,
                ToolbarTheme::Dark,
                &nan_state,
                None,
                &label_fmt,
                &value_fmt,
            )
        })
        .expect("render glass subpanel with NaN blur radius");
        assert!(
            nan_dib
                .pixel_bgra(glass_sub.size.width / 2, glass_sub.size.height / 2)
                .expect("nan center px")[3]
                > 200
        );
    }
}
