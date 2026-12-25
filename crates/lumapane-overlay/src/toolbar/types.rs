use lumapane_core::{
    parse_hex_rgb, AppConfig, HoverToolbarConfig, HwndId, RectI32,
    SpotlightScope, SpotlightShape, ToolbarButtonId, ToolbarTheme, ToolbarTriggerMode,
    WindowAction, WindowShaderEffects, ACRYLIC_BLUR_RADIUS_MAX_PX, ACRYLIC_BLUR_RADIUS_MIN_PX,
    ACRYLIC_OPACITY_MAX_PERCENT, ACRYLIC_OPACITY_MIN_PERCENT, DEFAULT_ACRYLIC_BLUR_RADIUS_PX,
    PAPER_WARMTH_MAX, PAPER_WARMTH_MIN, SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
    SPOTLIGHT_CIRCLE_RADIUS_MIN_PX, SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
    SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
};
use lumapane_win32::{
    alpha_to_percent, query_system_appearance_cached, SystemAppearance,
    WindowStateRegistry,
};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use crate::d2d::{d2d_color_rgba, PixelSize};
use crate::layered_hwnd::LayeredWindowOptions;

pub(super) const MODULE_NAME: &str = "overlay::toolbar";
pub(super) const UI_FONT_FAMILY: &str = "Microsoft YaHei UI";

/// Grace period (`220ms`) keeping the toolbar or sub-panel open during diagonal cursor travel.
pub const TOOLBAR_GRACE_PERIOD_MS: u64 = 220;

/// Hover dwell threshold (`260ms`) before displaying native Direct2D icon tooltips.
pub const TOOLTIP_HOVER_DELAY_MS: u64 = 260;

pub(super) const SAFE_BRIDGE_MARGIN_DIP: f32 = 12.0;
/// Upward outer tolerance (DIP) covering the Win32/DWM top resize border (`HTTOP`).
pub const TOP_EDGE_OUTER_RESIZE_DIP: f32 = 6.0;
pub(super) const TOP_EDGE_INNER_HEIGHT_DIP: f32 = 12.0;
pub(super) const TOP_EDGE_CORNER_GUARD_DIP: f32 = 8.0;
pub(super) const TOP_EDGE_MIN_SPAN_WIDTH_DIP: f32 = 48.0;
pub(super) const TOP_EDGE_CUE_WIDTH_DIP: f32 = 42.0;
pub(super) const TOP_EDGE_CUE_HEIGHT_DIP: f32 = 18.0;
/// Small vertical clearance below `bounds.top` on floating windows so the native top `↕`
/// resize border remains unobstructed while the pull-down tab glides cleanly right underneath.
pub(super) const TOP_EDGE_CUE_RESIZE_CLEARANCE_DIP: f32 = 3.0;
pub(super) const TOP_EDGE_CAPSULE_GAP_DIP: f32 = 6.0;
pub(super) const CUE_SMOOTH_TAU_MS: f32 = 24.0;
pub(super) const CUE_LEAVE_GRACE_MS: u64 = 120;
pub(super) const MAX_Z_ORDER_PROBE_STEPS: usize = 1024;
pub(super) const MIN_BORDERLESS_TOOLBAR_WIDTH_DIP: f32 = 120.0;
pub(super) const MIN_BORDERLESS_TOOLBAR_HEIGHT_DIP: f32 = 64.0;
/// Minimum half-width (DIP) of the adaptive central top-edge trigger band for `CenterArrow`.
pub(super) const TRIGGER_CENTER_MIN_HALF_WIDTH_DIP: f32 = 80.0;
/// Fraction of window width covered by the centered `CenterArrow` gliding band (`40%` = `±20%`).
pub(super) const TRIGGER_CENTER_HALF_WIDTH_NUMERATOR: i32 = 1;
pub(super) const TRIGGER_CENTER_HALF_WIDTH_DENOMINATOR: i32 = 5;
pub(super) const MINIMIZE_CAPSULE_GAP_DIP: f32 = 4.0;
pub(super) const SUBPANEL_GAP_DIP: f32 = 6.0;
pub(super) const TOOLTIP_GAP_DIP: f32 = 6.0;

pub(super) const fn uses_clickable_top_edge_cue(mode: ToolbarTriggerMode) -> bool {
    matches!(
        mode,
        ToolbarTriggerMode::TopEdgeClick | ToolbarTriggerMode::CenterArrow
    )
}

pub(super) const MAIN_TOOLBAR_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "HoverToolbar",
    click_through: false,
    topmost: true,
    exclude_from_capture: false,
};

pub(super) const SUBPANEL_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "HoverToolbarSubPanel",
    click_through: false,
    topmost: true,
    exclude_from_capture: false,
};

pub(super) const TRIGGER_CUE_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
    class_suffix: "HoverToolbarCue",
    click_through: true,
    topmost: true,
    exclude_from_capture: false,
};

pub(super) const TOOLBAR_TOOLTIP_WINDOW_OPTIONS: LayeredWindowOptions = LayeredWindowOptions {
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
    /// Updates global paper tint warmth (`0..=100`).
    SetPaperWarmth(u8),
    /// Updates global true-acrylic host opacity percentage (`35..=95`).
    SetAcrylicOpacity(u8),
    /// Updates global true-acrylic behind-window Gaussian blur radius (`0..=48` px).
    SetAcrylicBlurRadius(u8),
    /// Updates global Focus Spotlight scope (`Window` / `Desktop`).
    SetSpotlightScope(SpotlightScope),
    /// Updates global Focus Spotlight shape (`Circle` / `ReadingRuler` / `WindowCutout`).
    SetSpotlightShape(SpotlightShape),
    /// Updates global Focus Spotlight circle radius (`60..=320` px).
    SetSpotlightCircleRadius(u32),
    /// Updates global Focus Spotlight dim opacity percentage (`20..=88`).
    SetSpotlightDimOpacity(u8),
}

/// Secondary interactive sub-panel category mounted below the main hover toolbar capsule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolbarSubPanelKind {
    /// Opacity slider (`10%..=100%`) and click-through rescue checkbox.
    Opacity,
    /// Picture-in-Picture quick controls (`StartCrop`, `ToggleInteract`, `ToggleHideOriginal`).
    Pip,
    /// Multi-select shader filters (`SmartDark`, `Monochrome`, `PaperTint`, `Dimmer`), exclusive
    /// `Acrylic` toggle, and live `PaperWarmth` / `AcrylicOpacity` slider.
    Filters,
    /// Focus Spotlight scope, shape, circle radius (`60..=320 px`), and dim opacity (`20..=88%`).
    Spotlight,
}

impl ToolbarSubPanelKind {
    /// Maps a main toolbar button to its associated secondary sub-panel kind, if any.
    #[must_use]
    pub const fn for_button(button: ToolbarButtonId) -> Option<Self> {
        match button {
            ToolbarButtonId::Opacity => Some(Self::Opacity),
            ToolbarButtonId::Pip => Some(Self::Pip),
            ToolbarButtonId::Dark => Some(Self::Filters),
            ToolbarButtonId::Spotlight => Some(Self::Spotlight),
            ToolbarButtonId::Topmost | ToolbarButtonId::Anchor => None,
        }
    }

    /// Returns the main toolbar button that anchors this sub-panel.
    #[must_use]
    pub const fn anchor_button(self) -> ToolbarButtonId {
        match self {
            Self::Opacity => ToolbarButtonId::Opacity,
            Self::Pip => ToolbarButtonId::Pip,
            Self::Filters => ToolbarButtonId::Dark,
            Self::Spotlight => ToolbarButtonId::Spotlight,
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

/// Clickable toggle items inside the [`ToolbarSubPanelKind::Filters`] sub-panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilterSubPanelItem {
    SmartDark,
    Monochrome,
    PaperTint,
    Dimmer,
    Acrylic,
}

/// Clickable scope/shape buttons inside the [`ToolbarSubPanelKind::Spotlight`] sub-panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpotlightSubPanelItem {
    ScopeWindow,
    ScopeDesktop,
    ShapeCircle,
    ShapeReadingRuler,
    ShapeWindowCutout,
}

/// Live per-window overlay subsystem flags combined with [`WindowStateRegistry`] state.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct OverlayFeatureFlags {
    /// Whether an active Picture-in-Picture preview exists for this target window.
    pub pip_active: bool,
    /// Whether interactive input forwarding is active on this window's PiP preview.
    pub pip_interact: bool,
    /// Active Layer 1A composite shader effects on this target window.
    pub shader_effects: WindowShaderEffects,
    /// Whether Layer 1B True Acrylic is active on this target window.
    pub acrylic_active: bool,
    /// Whether per-window Focus Spotlight is active on this target window.
    pub spotlight_active: bool,
    /// Whether a desktop floating anchor is active for this target window.
    pub anchor_active: bool,
    /// Live override for `pip.hide_original_window` before host config roundtrip completes.
    pub pip_hide_original_override: Option<bool>,
    /// Live override for `filters.paper_warmth` before host config roundtrip completes.
    pub paper_warmth_override: Option<u8>,
    /// Live override for `filters.acrylic_opacity_percent` before host config roundtrip completes.
    pub acrylic_opacity_override: Option<u8>,
    /// Live override for `filters.acrylic_blur_radius` before host config roundtrip completes.
    pub acrylic_blur_radius_override: Option<u8>,
    /// Live override for `spotlight.default_scope` before host config roundtrip completes.
    pub spotlight_scope_override: Option<SpotlightScope>,
    /// Live override for `spotlight.default_shape` before host config roundtrip completes.
    pub spotlight_shape_override: Option<SpotlightShape>,
    /// Live override for `spotlight.circle_radius_px` before host config roundtrip completes.
    pub spotlight_radius_override: Option<u32>,
    /// Live override for `spotlight.dim_opacity_percent` before host config roundtrip completes.
    pub spotlight_dim_opacity_override: Option<u8>,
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
    /// Active Layer 1A composite shader effects on the target window.
    pub shader_effects: WindowShaderEffects,
    /// Whether Layer 1B True Acrylic is active on the target window.
    pub acrylic_active: bool,
    /// Whether per-window Focus Spotlight is active on the target window.
    pub spotlight_active: bool,
    /// Whether a desktop anchor is active for the target window.
    pub anchor_active: bool,
    /// Current `pip.hide_original_window` configuration flag.
    pub pip_hide_original: bool,
    /// Current `filters.paper_warmth` (`0..=100`).
    pub paper_warmth: u8,
    /// Current `filters.acrylic_opacity_percent` (`35..=95`).
    pub acrylic_opacity_percent: u8,
    /// Current `filters.acrylic_blur_radius` (`0..=48` px).
    pub acrylic_blur_radius: u8,
    /// Current `spotlight.default_scope`.
    pub spotlight_scope: SpotlightScope,
    /// Current `spotlight.default_shape`.
    pub spotlight_shape: SpotlightShape,
    /// Current `spotlight.circle_radius_px` (`60..=320`).
    pub spotlight_circle_radius_px: u32,
    /// Current `spotlight.dim_opacity_percent` (`20..=88`).
    pub spotlight_dim_opacity_percent: u8,
}

impl Default for ToolbarTargetState {
    fn default() -> Self {
        Self {
            topmost: false,
            opacity_percent: 100,
            click_through: false,
            pip_active: false,
            pip_interact: false,
            shader_effects: WindowShaderEffects::default(),
            acrylic_active: false,
            spotlight_active: false,
            anchor_active: false,
            pip_hide_original: true,
            paper_warmth: 40,
            acrylic_opacity_percent: 78,
            acrylic_blur_radius: DEFAULT_ACRYLIC_BLUR_RADIUS_PX,
            spotlight_scope: SpotlightScope::Window,
            spotlight_shape: SpotlightShape::Circle,
            spotlight_circle_radius_px: 150,
            spotlight_dim_opacity_percent: 60,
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
        let shader_effects = if overlays.shader_effects.is_any_active() {
            overlays.shader_effects
        } else {
            entry.map_or_else(WindowShaderEffects::default, |e| e.shader_effects)
        };
        let acrylic_active = overlays.acrylic_active || entry.is_some_and(|e| e.acrylic_mode);
        let spotlight_active =
            overlays.spotlight_active || entry.is_some_and(|e| e.spotlight_enabled);
        let anchor_active = overlays.anchor_active || entry.is_some_and(|e| e.manual_anchor);
        let pip_hide_original = overlays
            .pip_hide_original_override
            .unwrap_or(config.pip.hide_original_window);
        let paper_warmth = overlays
            .paper_warmth_override
            .unwrap_or(config.filters.paper_warmth)
            .clamp(PAPER_WARMTH_MIN, PAPER_WARMTH_MAX);
        let acrylic_opacity_percent = overlays
            .acrylic_opacity_override
            .unwrap_or(config.filters.acrylic_opacity_percent)
            .clamp(ACRYLIC_OPACITY_MIN_PERCENT, ACRYLIC_OPACITY_MAX_PERCENT);
        let acrylic_blur_radius = overlays
            .acrylic_blur_radius_override
            .unwrap_or(config.filters.acrylic_blur_radius)
            .clamp(ACRYLIC_BLUR_RADIUS_MIN_PX, ACRYLIC_BLUR_RADIUS_MAX_PX);
        let spotlight_scope = overlays
            .spotlight_scope_override
            .unwrap_or(config.spotlight.default_scope);
        let spotlight_shape = overlays
            .spotlight_shape_override
            .unwrap_or(config.spotlight.default_shape);
        let spotlight_circle_radius_px = overlays
            .spotlight_radius_override
            .unwrap_or(config.spotlight.circle_radius_px)
            .clamp(
                SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
                SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
            );
        let spotlight_dim_opacity_percent = overlays
            .spotlight_dim_opacity_override
            .unwrap_or(config.spotlight.dim_opacity_percent)
            .clamp(
                SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
                SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
            );

        Self {
            topmost,
            opacity_percent,
            click_through,
            pip_active,
            pip_interact: overlays.pip_interact,
            shader_effects,
            acrylic_active,
            spotlight_active,
            anchor_active,
            pip_hide_original,
            paper_warmth,
            acrylic_opacity_percent,
            acrylic_blur_radius,
            spotlight_scope,
            spotlight_shape,
            spotlight_circle_radius_px,
            spotlight_dim_opacity_percent,
        }
    }

    /// Returns `true` if `button` should render in its active/highlighted pill state.
    #[must_use]
    pub const fn is_button_active(&self, button: ToolbarButtonId) -> bool {
        match button {
            ToolbarButtonId::Pip => self.pip_active,
            ToolbarButtonId::Dark => self.shader_effects.is_any_active() || self.acrylic_active,
            ToolbarButtonId::Topmost => self.topmost,
            ToolbarButtonId::Anchor => self.anchor_active,
            ToolbarButtonId::Spotlight => self.spotlight_active,
            ToolbarButtonId::Opacity => self.opacity_percent < 100 || self.click_through,
        }
    }
}


#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct ButtonSlot {
    pub(super) id: ToolbarButtonId,
    pub(super) client_rect: RectI32,
    pub(super) screen_rect: RectI32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CapsuleLayout {
    pub(super) dpi: u32,
    pub(super) screen_rect: RectI32,
    pub(super) size: PixelSize,
    pub(super) buttons: Vec<ButtonSlot>,
}

impl CapsuleLayout {
    pub(super) fn button_slot(&self, id: ToolbarButtonId) -> Option<&ButtonSlot> {
        self.buttons.iter().find(|slot| slot.id == id)
    }

    pub(super) fn hit_test_client(&self, x: i32, y: i32) -> Option<ToolbarButtonId> {
        self.buttons
            .iter()
            .find(|slot| slot.client_rect.contains_point(x, y))
            .map(|slot| slot.id)
    }

    pub(super) fn hit_test_screen(&self, sx: i32, sy: i32) -> Option<ToolbarButtonId> {
        self.buttons
            .iter()
            .find(|slot| slot.screen_rect.contains_point(sx, sy))
            .map(|slot| slot.id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum SubPanelDiscreteControl {
    OpacityClickThrough,
    PipItem(PipSubPanelItem),
    FilterItem(FilterSubPanelItem),
    SpotlightItem(SpotlightSubPanelItem),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SliderDragKind {
    Opacity,
    PaperWarmth,
    AcrylicOpacity,
    AcrylicBlurRadius,
    SpotlightRadius,
    SpotlightDimOpacity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SubPanelControls {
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
    Filters {
        smart_dark_chip: RectI32,
        monochrome_chip: RectI32,
        paper_tint_chip: RectI32,
        dimmer_chip: RectI32,
        acrylic_row: RectI32,
        slider_label_client: RectI32,
        slider_value_client: RectI32,
        slider_hit_client: RectI32,
        track_client: RectI32,
        blur_label_client: RectI32,
        blur_value_client: RectI32,
        blur_hit_client: RectI32,
        blur_track_client: RectI32,
    },
    Spotlight {
        scope_window_chip: RectI32,
        scope_desktop_chip: RectI32,
        shape_circle_chip: RectI32,
        shape_ruler_chip: RectI32,
        shape_cutout_chip: RectI32,
        radius_label_client: RectI32,
        radius_value_client: RectI32,
        radius_hit_client: RectI32,
        radius_track_client: RectI32,
        dim_label_client: RectI32,
        dim_value_client: RectI32,
        dim_hit_client: RectI32,
        dim_track_client: RectI32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SubPanelLayout {
    pub(super) kind: ToolbarSubPanelKind,
    pub(super) dpi: u32,
    pub(super) screen_rect: RectI32,
    pub(super) size: PixelSize,
    pub(super) controls: SubPanelControls,
}

impl SubPanelLayout {
    pub(super) fn to_screen(&self, client: RectI32) -> RectI32 {
        RectI32::new(
            self.screen_rect.left.saturating_add(client.left),
            self.screen_rect.top.saturating_add(client.top),
            self.screen_rect.left.saturating_add(client.right),
            self.screen_rect.top.saturating_add(client.bottom),
        )
    }

    pub(super) fn slider_track_client(&self) -> Option<RectI32> {
        match &self.controls {
            SubPanelControls::Opacity { track_client, .. }
            | SubPanelControls::Filters { track_client, .. } => Some(*track_client),
            SubPanelControls::Spotlight {
                radius_track_client, ..
            } => Some(*radius_track_client),
            SubPanelControls::Pip { .. } => None,
        }
    }

    pub(super) fn hit_test_slider_client(
        &self,
        x: i32,
        y: i32,
        state: &ToolbarTargetState,
    ) -> Option<(SliderDragKind, RectI32)> {
        match &self.controls {
            SubPanelControls::Opacity {
                slider_hit_client,
                track_client,
                ..
            } => slider_hit_client
                .contains_point(x, y)
                .then_some((SliderDragKind::Opacity, *track_client)),
            SubPanelControls::Filters {
                slider_hit_client,
                track_client,
                blur_hit_client,
                blur_track_client,
                ..
            } => {
                if slider_hit_client.contains_point(x, y) {
                    let kind = if state.acrylic_active {
                        SliderDragKind::AcrylicOpacity
                    } else {
                        SliderDragKind::PaperWarmth
                    };
                    Some((kind, *track_client))
                } else if blur_hit_client.contains_point(x, y) {
                    Some((SliderDragKind::AcrylicBlurRadius, *blur_track_client))
                } else {
                    None
                }
            }
            SubPanelControls::Spotlight {
                radius_hit_client,
                radius_track_client,
                dim_hit_client,
                dim_track_client,
                ..
            } => {
                if radius_hit_client.contains_point(x, y) {
                    Some((SliderDragKind::SpotlightRadius, *radius_track_client))
                } else if dim_hit_client.contains_point(x, y) {
                    Some((SliderDragKind::SpotlightDimOpacity, *dim_track_client))
                } else {
                    None
                }
            }
            SubPanelControls::Pip { .. } => None,
        }
    }

    pub(super) fn slider_track_for_drag(&self, drag_kind: SliderDragKind) -> Option<RectI32> {
        match (&self.controls, drag_kind) {
            (SubPanelControls::Opacity { track_client, .. }, SliderDragKind::Opacity) => {
                Some(*track_client)
            }
            (
                SubPanelControls::Filters { track_client, .. },
                SliderDragKind::PaperWarmth | SliderDragKind::AcrylicOpacity,
            ) => Some(*track_client),
            (
                SubPanelControls::Filters {
                    blur_track_client, ..
                },
                SliderDragKind::AcrylicBlurRadius,
            ) => Some(*blur_track_client),
            (
                SubPanelControls::Spotlight {
                    radius_track_client, ..
                },
                SliderDragKind::SpotlightRadius,
            ) => Some(*radius_track_client),
            (
                SubPanelControls::Spotlight {
                    dim_track_client, ..
                },
                SliderDragKind::SpotlightDimOpacity,
            ) => Some(*dim_track_client),
            _ => None,
        }
    }

    pub(super) fn hit_test_discrete_client(&self, x: i32, y: i32) -> Option<SubPanelDiscreteControl> {
        match &self.controls {
            SubPanelControls::Opacity {
                checkbox_row_client,
                ..
            } => checkbox_row_client
                .contains_point(x, y)
                .then_some(SubPanelDiscreteControl::OpacityClickThrough),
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
            SubPanelControls::Filters {
                smart_dark_chip,
                monochrome_chip,
                paper_tint_chip,
                dimmer_chip,
                acrylic_row,
                ..
            } => {
                if smart_dark_chip.contains_point(x, y) {
                    Some(SubPanelDiscreteControl::FilterItem(
                        FilterSubPanelItem::SmartDark,
                    ))
                } else if monochrome_chip.contains_point(x, y) {
                    Some(SubPanelDiscreteControl::FilterItem(
                        FilterSubPanelItem::Monochrome,
                    ))
                } else if paper_tint_chip.contains_point(x, y) {
                    Some(SubPanelDiscreteControl::FilterItem(
                        FilterSubPanelItem::PaperTint,
                    ))
                } else if dimmer_chip.contains_point(x, y) {
                    Some(SubPanelDiscreteControl::FilterItem(
                        FilterSubPanelItem::Dimmer,
                    ))
                } else if acrylic_row.contains_point(x, y) {
                    Some(SubPanelDiscreteControl::FilterItem(
                        FilterSubPanelItem::Acrylic,
                    ))
                } else {
                    None
                }
            }
            SubPanelControls::Spotlight {
                scope_window_chip,
                scope_desktop_chip,
                shape_circle_chip,
                shape_ruler_chip,
                shape_cutout_chip,
                ..
            } => {
                if scope_window_chip.contains_point(x, y) {
                    Some(SubPanelDiscreteControl::SpotlightItem(
                        SpotlightSubPanelItem::ScopeWindow,
                    ))
                } else if scope_desktop_chip.contains_point(x, y) {
                    Some(SubPanelDiscreteControl::SpotlightItem(
                        SpotlightSubPanelItem::ScopeDesktop,
                    ))
                } else if shape_circle_chip.contains_point(x, y) {
                    Some(SubPanelDiscreteControl::SpotlightItem(
                        SpotlightSubPanelItem::ShapeCircle,
                    ))
                } else if shape_ruler_chip.contains_point(x, y) {
                    Some(SubPanelDiscreteControl::SpotlightItem(
                        SpotlightSubPanelItem::ShapeReadingRuler,
                    ))
                } else if shape_cutout_chip.contains_point(x, y) {
                    Some(SubPanelDiscreteControl::SpotlightItem(
                        SpotlightSubPanelItem::ShapeWindowCutout,
                    ))
                } else {
                    None
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResolvedToolbarTheme {
    Dark,
    Light,
    Accent((u8, u8, u8)),
}

#[must_use]
pub(super) fn resolve_toolbar_theme(
    theme: ToolbarTheme,
    system: SystemAppearance,
) -> ResolvedToolbarTheme {
    match theme {
        ToolbarTheme::System => {
            if system.apps_dark_mode {
                ResolvedToolbarTheme::Dark
            } else {
                ResolvedToolbarTheme::Light
            }
        }
        ToolbarTheme::Dark => ResolvedToolbarTheme::Dark,
        ToolbarTheme::Light => ResolvedToolbarTheme::Light,
        ToolbarTheme::Accent => ResolvedToolbarTheme::Accent(system.accent_rgb),
    }
}

#[must_use]
pub(super) fn resolve_toolbar_theme_live(theme: ToolbarTheme) -> ResolvedToolbarTheme {
    match theme {
        ToolbarTheme::Dark => ResolvedToolbarTheme::Dark,
        ToolbarTheme::Light => ResolvedToolbarTheme::Light,
        ToolbarTheme::System | ToolbarTheme::Accent => {
            resolve_toolbar_theme(theme, query_system_appearance_cached())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CueAppearance {
    pub(super) bg_opacity_percent: u8,
    pub(super) icon_rgb_override: Option<(u8, u8, u8)>,
}

impl CueAppearance {
    #[must_use]
    pub(super) fn from_config(cfg: &HoverToolbarConfig) -> Self {
        let icon_rgb_override = cfg
            .cue_icon_color
            .as_deref()
            .and_then(|hex| parse_hex_rgb(hex.trim()).ok());
        Self {
            bg_opacity_percent: cfg.cue_bg_opacity.min(100),
            icon_rgb_override,
        }
    }
}

#[inline]
pub(super) fn mix_rgb_channel(base: u8, target: u8, factor: f32) -> u8 {
    let t = factor.clamp(0.0, 1.0);
    ((f32::from(base) * (1.0 - t)) + (f32::from(target) * t))
        .round()
        .clamp(0.0, 255.0) as u8
}

#[inline]
pub(super) fn blend_rgb(base: (u8, u8, u8), target: (u8, u8, u8), factor: f32) -> (u8, u8, u8) {
    (
        mix_rgb_channel(base.0, target.0, factor),
        mix_rgb_channel(base.1, target.1, factor),
        mix_rgb_channel(base.2, target.2, factor),
    )
}

#[inline]
pub(super) fn perceived_luminance(rgb: (u8, u8, u8)) -> f32 {
    (0.299 * f32::from(rgb.0) + 0.587 * f32::from(rgb.1) + 0.114 * f32::from(rgb.2)) / 255.0
}

#[inline]
pub(super) fn with_color_alpha(color: D2D1_COLOR_F, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: color.r,
        g: color.g,
        b: color.b,
        a: alpha.clamp(0.0, 1.0),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MainCapsuleCacheKey {
    pub(super) size: PixelSize,
    pub(super) dpi: u32,
    pub(super) theme: ResolvedToolbarTheme,
    pub(super) buttons: Vec<(ToolbarButtonId, bool)>,
    pub(super) hovered_button: Option<ToolbarButtonId>,
    pub(super) opacity_percent: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SubPanelCacheKey {
    pub(super) size: PixelSize,
    pub(super) dpi: u32,
    pub(super) theme: ResolvedToolbarTheme,
    pub(super) kind: ToolbarSubPanelKind,
    pub(super) hovered_discrete: Option<SubPanelDiscreteControl>,
    pub(super) opacity_percent: u8,
    pub(super) click_through: bool,
    pub(super) pip_interact: bool,
    pub(super) pip_hide_original: bool,
    pub(super) shader_effects: WindowShaderEffects,
    pub(super) acrylic_active: bool,
    pub(super) paper_warmth: u8,
    pub(super) acrylic_opacity_percent: u8,
    pub(super) acrylic_blur_radius: u8,
    pub(super) spotlight_scope: SpotlightScope,
    pub(super) spotlight_shape: SpotlightShape,
    pub(super) spotlight_circle_radius_px: u32,
    pub(super) spotlight_dim_opacity_percent: u8,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ToolbarPalette {
    pub(super) surface_bg: D2D1_COLOR_F,
    pub(super) surface_border: D2D1_COLOR_F,
    pub(super) icon_fg: D2D1_COLOR_F,
    pub(super) muted_fg: D2D1_COLOR_F,
    pub(super) hover_pill_bg: D2D1_COLOR_F,
    pub(super) active_pill_bg: D2D1_COLOR_F,
    pub(super) active_icon_fg: D2D1_COLOR_F,
    pub(super) track_bg: D2D1_COLOR_F,
    pub(super) track_fill: D2D1_COLOR_F,
    pub(super) thumb_fill: D2D1_COLOR_F,
}

impl ToolbarPalette {
    #[must_use]
    pub(super) fn for_resolved(theme: ResolvedToolbarTheme) -> Self {
        match theme {
            ResolvedToolbarTheme::Dark => Self {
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
            ResolvedToolbarTheme::Light => Self {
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
            ResolvedToolbarTheme::Accent(rgb) => {
                let is_light_accent = perceived_luminance(rgb) > 0.62;
                let border_rgb = if is_light_accent {
                    blend_rgb(rgb, (0x0F, 0x17, 0x2A), 0.35)
                } else {
                    blend_rgb(rgb, (0xFF, 0xFF, 0xFF), 0.45)
                };
                let hover_rgb = if is_light_accent {
                    blend_rgb(rgb, (0x0F, 0x17, 0x2A), 0.14)
                } else {
                    blend_rgb(rgb, (0xFF, 0xFF, 0xFF), 0.16)
                };
                let track_rgb = if is_light_accent {
                    blend_rgb(rgb, (0x0F, 0x17, 0x2A), 0.25)
                } else {
                    blend_rgb(rgb, (0x00, 0x00, 0x00), 0.35)
                };

                if is_light_accent {
                    Self {
                        surface_bg: d2d_color_rgba(rgb.0, rgb.1, rgb.2, 0.93),
                        surface_border: d2d_color_rgba(
                            border_rgb.0,
                            border_rgb.1,
                            border_rgb.2,
                            0.88,
                        ),
                        icon_fg: d2d_color_rgba(0x0F, 0x17, 0x2A, 0.96),
                        muted_fg: d2d_color_rgba(0x1E, 0x29, 0x3B, 0.84),
                        hover_pill_bg: d2d_color_rgba(hover_rgb.0, hover_rgb.1, hover_rgb.2, 0.90),
                        active_pill_bg: d2d_color_rgba(0x0F, 0x17, 0x2A, 0.18),
                        active_icon_fg: d2d_color_rgba(0x0F, 0x17, 0x2A, 1.0),
                        track_bg: d2d_color_rgba(track_rgb.0, track_rgb.1, track_rgb.2, 0.72),
                        track_fill: d2d_color_rgba(0x0F, 0x17, 0x2A, 0.92),
                        thumb_fill: d2d_color_rgba(0x0F, 0x17, 0x2A, 1.0),
                    }
                } else {
                    Self {
                        surface_bg: d2d_color_rgba(rgb.0, rgb.1, rgb.2, 0.93),
                        surface_border: d2d_color_rgba(
                            border_rgb.0,
                            border_rgb.1,
                            border_rgb.2,
                            0.88,
                        ),
                        icon_fg: d2d_color_rgba(0xF8, 0xFA, 0xFC, 0.98),
                        muted_fg: d2d_color_rgba(0xE2, 0xE8, 0xF0, 0.90),
                        hover_pill_bg: d2d_color_rgba(hover_rgb.0, hover_rgb.1, hover_rgb.2, 0.90),
                        active_pill_bg: d2d_color_rgba(0xFF, 0xFF, 0xFF, 0.28),
                        active_icon_fg: d2d_color_rgba(0xFF, 0xFF, 0xFF, 1.0),
                        track_bg: d2d_color_rgba(track_rgb.0, track_rgb.1, track_rgb.2, 0.85),
                        track_fill: d2d_color_rgba(0xFF, 0xFF, 0xFF, 0.95),
                        thumb_fill: d2d_color_rgba(0xFF, 0xFF, 0xFF, 1.0),
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CueRenderCacheKey {
    pub(super) size: PixelSize,
    pub(super) dpi: u32,
    pub(super) theme: ResolvedToolbarTheme,
    pub(super) appearance: CueAppearance,
    pub(super) interactive: bool,
    pub(super) hovered: bool,
    pub(super) pressed: bool,
}

