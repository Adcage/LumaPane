//! Non-activating top hover toolbar overlay (`LumaPane.HoverToolbar`) and interactive secondary
//! sub-panels (`LumaPane.HoverToolbarSubPanel`).
//!
//! Enforces zero foreground focus theft (`WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE |
//! WS_EX_TOPMOST` and `WM_MOUSEACTIVATE -> MA_NOACTIVATE`), dual title-bar trigger hotzones
//! (`CenterArrow` and `MinimizeButton`), click-through ghost-window rescue, three frosted palettes
//! (`Dark`, `Light`, `Accent`), Direct2D vector icons, and interactive secondary controls for
//! `Opacity`, `Pip`, and `Glass`.

use lumapane_core::{
    AppConfig, HwndId, RectI32, ToolbarButtonId, ToolbarTheme, ToolbarTriggerMode, WindowAction,
};
use lumapane_win32::{
    alpha_to_percent, get_caption_minimize_rect, get_dpi_for_hwnd, get_extended_frame_bounds,
    get_monitor_bounds_for_hwnd, get_virtual_screen_bounds, get_window_class_name,
    is_shell_or_system_blacklisted_class, is_valid_window, is_window_cloaked, is_window_minimized,
    is_window_visible, percent_to_alpha, scale_dip_to_px, scale_dip_to_px_f32, Win32Error,
    Win32Result, WindowStateRegistry,
};
use tracing::{debug, trace};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::d2d::{d2d_color_rgba, D2dContext, PixelSize};
use crate::layered_hwnd::{
    LayeredInputEvent, LayeredSurfaceWindow, LayeredWindowOptions, OverlayMouseButton,
};

const MODULE_NAME: &str = "overlay::toolbar";
const UI_FONT_FAMILY: &str = "Microsoft YaHei UI";

/// Grace period (`220ms`) keeping the toolbar or sub-panel open during diagonal cursor travel.
pub const TOOLBAR_GRACE_PERIOD_MS: u64 = 220;

const SAFE_BRIDGE_MARGIN_DIP: f32 = 12.0;
const TRIGGER_CENTER_HALF_WIDTH_DIP: f32 = 64.0;
const TRIGGER_CENTER_HEIGHT_DIP: f32 = 20.0;
const CAPSULE_TOP_OFFSET_DIP: f32 = 6.0;
const SUBPANEL_GAP_DIP: f32 = 6.0;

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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
        let raw_blur = config.filters.glass_blur_radius;
        let glass_blur_radius = if raw_blur.is_finite() {
            raw_blur.clamp(0.0, 60.0)
        } else {
            18.0
        };

        Self {
            topmost,
            opacity_percent,
            click_through,
            pip_active,
            pip_interact: overlays.pip_interact,
            dark_active,
            glass_active,
            anchor_active,
            pip_hide_original: config.pip.hide_original_window,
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
        ToolbarTriggerMode::CenterArrow => {
            let bounds = get_extended_frame_bounds(hwnd)?;
            let dpi = get_dpi_for_hwnd(hwnd);
            Ok(compute_center_arrow_hotzone(bounds, dpi))
        }
        ToolbarTriggerMode::MinimizeButton => get_caption_minimize_rect(hwnd),
    }
}

/// Pure DPI-aware geometry calculation for the `CenterArrow` top-edge trigger hotzone.
#[must_use]
pub fn compute_center_arrow_hotzone(bounds: RectI32, dpi: u32) -> RectI32 {
    let center_x = bounds.left.saturating_add(bounds.width() / 2);
    let half_w = scale_dip_to_px(TRIGGER_CENTER_HALF_WIDTH_DIP, dpi).max(1);
    let height = scale_dip_to_px(TRIGGER_CENTER_HEIGHT_DIP, dpi).max(1);

    let left = center_x.saturating_sub(half_w).max(bounds.left);
    let right = center_x.saturating_add(half_w).min(bounds.right);
    let top = bounds.top;
    let bottom = bounds.top.saturating_add(height).min(bounds.bottom);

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

/// Non-activating top hover toolbar overlay and interactive secondary sub-panel controller.
#[derive(Default)]
pub struct HoverToolbarOverlay {
    toolbar_window: Option<LayeredSurfaceWindow>,
    subpanel_window: Option<LayeredSurfaceWindow>,
    dwell_target: Option<HwndId>,
    dwell_started_ms: Option<u64>,
    active_target: Option<HwndId>,
    expanded: bool,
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
    capsule_redraws: u64,
    subpanel_redraws: u64,
}

impl HoverToolbarOverlay {
    /// Creates a new collapsed hover toolbar overlay controller with no allocated Win32 surfaces.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` when hover toolbar periodic polling should run.
    #[must_use]
    pub fn needs_periodic_tick(&self, config: &AppConfig) -> bool {
        config.hover_toolbar.enabled && config.hover_toolbar.buttons.iter().any(|b| b.visible)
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

        self.tick_with_cursor(
            d2d,
            now_ms,
            (pt.x, pt.y),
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
        mut extra_state_fn: impl FnMut(HwndId) -> OverlayFeatureFlags,
    ) -> Win32Result<Vec<ToolbarCommand>> {
        let visible_buttons = collect_visible_buttons(config);
        if !config.hover_toolbar.enabled || fullscreen_paused || visible_buttons.is_empty() {
            self.hide_all()?;
            return Ok(Vec::new());
        }

        let candidates = collect_candidate_targets(foreground_hwnd, registry);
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

                    let dpi = get_dpi_for_hwnd(target_hwnd);
                    let bridge_pad = scale_dip_to_px(SAFE_BRIDGE_MARGIN_DIP, dpi).max(1);
                    let in_safe =
                        self.is_cursor_in_safe_envelope(cursor_screen, trigger_zone, bridge_pad);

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

        self.evaluate_collapsed_trigger(
            d2d,
            now_ms,
            cursor_screen,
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
        if !self.expanded || self.active_target != Some(hwnd) {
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
        let next_capsule = compute_capsule_layout(
            target_bounds,
            trigger_zone,
            work_rect,
            dpi,
            config.hover_toolbar.trigger_mode,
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
                    None,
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
                            None,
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
        if self.active_target == Some(hwnd) || self.dwell_target == Some(hwnd) {
            let _ = self.hide_all();
        }
    }

    /// Collapses active state and hides both main capsule and secondary sub-panel windows.
    pub fn hide_all(&mut self) -> Win32Result<()> {
        self.dwell_target = None;
        self.dwell_started_ms = None;
        self.active_target = None;
        self.expanded = false;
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

        if let Some(win) = self.toolbar_window.as_ref() {
            let _ = win.drain_input_events();
        }
        if let Some(sub) = self.subpanel_window.as_ref() {
            let _ = sub.drain_input_events();
        }

        let sub_res = self.hide_subpanel_window_handle();
        let main_res = self.hide_main_window_handle();
        sub_res?;
        main_res
    }

    /// Destroys owned Win32 layered windows and releases all cached state.
    pub fn shutdown_all(&mut self) {
        let _ = self.hide_all();
        self.last_capsule_key = None;
        self.last_subpanel_key = None;
        self.toolbar_window = None;
        self.subpanel_window = None;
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

    #[allow(clippy::too_many_arguments)]
    fn evaluate_collapsed_trigger(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        candidates: &[HwndId],
        visible_buttons: &[ToolbarButtonId],
        config: &AppConfig,
        registry: &WindowStateRegistry,
        extra_state_fn: &mut impl FnMut(HwndId) -> OverlayFeatureFlags,
    ) -> Win32Result<()> {
        let (cx, cy) = cursor_screen;
        let mut matched: Option<(HwndId, RectI32)> = None;

        // Check existing dwell target first so active dwell does not jitter between overlapping zones.
        if let Some(existing_dwell) = self.dwell_target {
            if candidates.contains(&existing_dwell) {
                if let Ok(zone) =
                    compute_trigger_hotzone(existing_dwell, config.hover_toolbar.trigger_mode)
                {
                    if zone.contains_point(cx, cy) {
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
                    if zone.contains_point(cx, cy) {
                        matched = Some((candidate, zone));
                        break;
                    }
                }
            }
        }

        let Some((target_hwnd, trigger_zone)) = matched else {
            self.dwell_target = None;
            self.dwell_started_ms = None;
            return Ok(());
        };

        let delay_ms = u64::from(config.hover_toolbar.hover_delay_ms);
        let dwell_start = if self.dwell_target == Some(target_hwnd) {
            *self.dwell_started_ms.get_or_insert(now_ms)
        } else {
            self.dwell_target = Some(target_hwnd);
            self.dwell_started_ms = Some(now_ms);
            now_ms
        };

        if delay_ms > 0 && now_ms.saturating_sub(dwell_start) < delay_ms {
            return Ok(());
        }

        // Dwell threshold satisfied -> expand toolbar!
        self.dwell_target = None;
        self.dwell_started_ms = None;
        self.active_target = Some(target_hwnd);
        self.expanded = true;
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

        let next_capsule = compute_capsule_layout(
            target_bounds,
            trigger_zone,
            work_rect,
            dpi,
            config.hover_toolbar.trigger_mode,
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
                    LayeredInputEvent::MouseLeave => {
                        self.pressed_toolbar_button = None;
                    }
                    LayeredInputEvent::MouseMove { .. }
                    | LayeredInputEvent::MouseDown { .. }
                    | LayeredInputEvent::MouseUp { .. }
                    | LayeredInputEvent::Timer { .. } => {}
                }
            }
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
                        self.active_drag = None;
                        self.last_drag_opacity_percent = None;
                        self.last_drag_blur_tenths = None;
                        self.pressed_subpanel_control = None;
                    }
                    LayeredInputEvent::MouseDown { .. }
                    | LayeredInputEvent::MouseUp { .. }
                    | LayeredInputEvent::Timer { .. } => {}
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
                    None,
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
                    None,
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
                    None,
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
                    None,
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

fn collect_candidate_targets(
    foreground_hwnd: Option<HwndId>,
    registry: &WindowStateRegistry,
) -> Vec<HwndId> {
    let mut candidates = Vec::new();
    if let Some(fg) = foreground_hwnd {
        if is_eligible_toolbar_target(fg) {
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

fn compute_capsule_layout(
    target_bounds: RectI32,
    trigger_zone: RectI32,
    work_rect: RectI32,
    dpi: u32,
    mode: ToolbarTriggerMode,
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

    let anchor_cx = match mode {
        ToolbarTriggerMode::CenterArrow => {
            target_bounds.left.saturating_add(target_bounds.width() / 2)
        }
        ToolbarTriggerMode::MinimizeButton => {
            trigger_zone.left.saturating_add(trigger_zone.width() / 2)
        }
    };
    let raw_x = anchor_cx.saturating_sub(total_w / 2);
    let raw_y = target_bounds
        .top
        .saturating_add(scale_dip_to_px(CAPSULE_TOP_OFFSET_DIP, dpi));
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
    ((ratio * 60.0 * 10.0).round() / 10.0).clamp(0.0, 60.0)
}

#[must_use]
fn quantize_blur_tenths(radius: f32) -> u16 {
    if !radius.is_finite() {
        return 180;
    }
    (radius.clamp(0.0, 60.0) * 10.0).round().clamp(0.0, 600.0) as u16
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
                state.glass_blur_radius.clamp(0.0, 60.0)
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

            let ratio = (blur_clamped / 60.0).clamp(0.0, 1.0);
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
        let wide_bounds = RectI32::new(100, 200, 700, 600);
        let hz_96 = compute_center_arrow_hotzone(wide_bounds, BASE_DPI);
        assert_eq!(hz_96, RectI32::new(400 - 64, 200, 400 + 64, 220));

        let hz_144 = compute_center_arrow_hotzone(wide_bounds, 144);
        assert_eq!(hz_144, RectI32::new(400 - 96, 200, 400 + 96, 230));

        let narrow_bounds = RectI32::new(300, 150, 360, 162);
        let hz_clamped = compute_center_arrow_hotzone(narrow_bounds, BASE_DPI);
        assert_eq!(hz_clamped, RectI32::new(300, 150, 360, 162));
    }

    #[test]
    fn slider_and_wheel_mappings_clamp_and_interpolate_accurately() {
        assert_eq!(map_x_to_opacity_percent(0, 20, 120), 10);
        assert_eq!(map_x_to_opacity_percent(20, 20, 120), 10);
        assert_eq!(map_x_to_opacity_percent(70, 20, 120), 55);
        assert_eq!(map_x_to_opacity_percent(120, 20, 120), 100);
        assert_eq!(map_x_to_opacity_percent(999, 20, 120), 100);

        assert!((map_x_to_blur_radius(0, 20, 140) - 0.0).abs() < 1e-4);
        assert!((map_x_to_blur_radius(80, 20, 140) - 30.0).abs() < 1e-4);
        assert!((map_x_to_blur_radius(140, 20, 140) - 60.0).abs() < 1e-4);

        // Extreme i32 bounds must saturate without signed subtraction overflow.
        assert_eq!(map_x_to_opacity_percent(i32::MIN, 100, 300), 10);
        assert_eq!(map_x_to_opacity_percent(i32::MAX, -100, 100), 100);
        assert!((map_x_to_blur_radius(i32::MIN, 100, 300) - 0.0).abs() < 1e-4);
        assert!((map_x_to_blur_radius(i32::MAX, -100, 100) - 60.0).abs() < 1e-4);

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
