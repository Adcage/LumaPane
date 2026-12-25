//! Application configuration schema (v1), defaults, validation, clamping, and JSON patching.

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, CoreResult};
use crate::rules::normalize_exe_name;
use crate::window_state::{
    RememberedAppState, WindowStateBundle, WindowStateModuleRegistry,
    DEFAULT_OPACITY_COARSE_STEP_PERCENT, DEFAULT_OPACITY_FINE_STEP_PERCENT, MAX_REMEMBERED_APPS,
    OPACITY_COARSE_STEP_MAX, OPACITY_COARSE_STEP_MIN, OPACITY_FINE_STEP_MAX,
    OPACITY_FINE_STEP_MIN, OPACITY_MAX_PERCENT, OPACITY_MIN_PERCENT,
};

/// Current configuration schema version.
pub const CURRENT_SCHEMA_VERSION: u32 = 1;

/// Deep-partial JSON patch payload applied to [`AppConfig`] via [`AppConfig::apply_json_patch`].
pub type ConfigPatch = Value;

/// Root LumaPane configuration covering all functional modules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppConfig {
    pub schema_version: u32,
    pub general: GeneralConfig,
    pub hover_toolbar: HoverToolbarConfig,
    pub topmost: TopmostConfig,
    pub opacity: OpacityConfig,
    pub pip: PipConfig,
    pub anchors: AnchorsConfig,
    pub filters: FiltersConfig,
    pub spotlight: SpotlightConfig,
    pub wheel_adjust: WheelAdjustConfig,
    pub hotkeys: HotkeysConfig,
    pub app_rules: AppRulesConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            general: GeneralConfig::default(),
            hover_toolbar: HoverToolbarConfig::default(),
            topmost: TopmostConfig::default(),
            opacity: OpacityConfig::default(),
            pip: PipConfig::default(),
            anchors: AnchorsConfig::default(),
            filters: FiltersConfig::default(),
            spotlight: SpotlightConfig::default(),
            wheel_adjust: WheelAdjustConfig::default(),
            hotkeys: HotkeysConfig::default(),
            app_rules: AppRulesConfig::default(),
        }
    }
}

/// Visual theme mode for the on-demand Settings Center window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsThemeMode {
    /// Follows the current Windows light/dark preference automatically.
    #[default]
    System,
    Light,
    Dark,
}

/// Accent color preset for the on-demand Settings Center window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsAccentColor {
    #[default]
    Blue,
    Cyan,
    Emerald,
    Amber,
    Coral,
    Violet,
}

/// General startup, elevation, fullscreen pause, screen capture visibility, localization, and settings window appearance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GeneralConfig {
    pub launch_at_startup: bool,
    pub run_as_admin: bool,
    pub pause_in_fullscreen: bool,
    pub allow_screen_capture: bool,
    pub language: String,
    pub settings_theme: SettingsThemeMode,
    pub settings_accent: SettingsAccentColor,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            launch_at_startup: false,
            run_as_admin: false,
            pause_in_fullscreen: true,
            allow_screen_capture: true,
            language: "zh-CN".to_string(),
            settings_theme: SettingsThemeMode::System,
            settings_accent: SettingsAccentColor::Blue,
        }
    }
}

/// Trigger strategy for showing the floating hover toolbar on a window's title bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolbarTriggerMode {
    /// Hover anywhere along a window's top edge (including the top resize border) to reveal a
    /// clickable pull-down cue block at the pointer's horizontal position; clicking expands the toolbar.
    #[default]
    TopEdgeClick,
    /// Hover an adaptive central band (~40% of window width) along the top edge to reveal a
    /// silky-gliding clickable pull-down cue block; clicking expands the toolbar beneath it.
    CenterArrow,
    /// Hover the window's Minimize caption button to expand the toolbar capsule beneath caption buttons.
    MinimizeButton,
}

/// Visual theme for the native hover toolbar overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolbarTheme {
    /// Follows Windows light/dark app theme (`AppsUseLightTheme`) automatically.
    #[default]
    System,
    Dark,
    Light,
    Accent,
}

/// Identifiers of the six quick-action buttons on the floating hover toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolbarButtonId {
    #[default]
    Pip,
    Dark,
    Topmost,
    Anchor,
    #[serde(alias = "glass")]
    Spotlight,
    Opacity,
}

impl ToolbarButtonId {
    /// Canonical default order of all six toolbar action buttons.
    pub const ALL: [Self; 6] = [
        Self::Pip,
        Self::Dark,
        Self::Topmost,
        Self::Anchor,
        Self::Spotlight,
        Self::Opacity,
    ];
}

/// Individual toolbar button entry controlling visibility and order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ToolbarButtonItem {
    pub id: ToolbarButtonId,
    pub visible: bool,
}

impl Default for ToolbarButtonItem {
    fn default() -> Self {
        Self {
            id: ToolbarButtonId::Pip,
            visible: true,
        }
    }
}

/// Default background opacity percentage (`0..=100`) for the top-edge clickable pull-down cue.
pub const DEFAULT_CUE_BG_OPACITY: u8 = 88;

/// Floating title-bar hover toolbar configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HoverToolbarConfig {
    pub enabled: bool,
    pub trigger_mode: ToolbarTriggerMode,
    pub hover_delay_ms: u32,
    pub theme: ToolbarTheme,
    pub cue_bg_opacity: u8,
    pub cue_icon_color: Option<String>,
    pub buttons: Vec<ToolbarButtonItem>,
}

impl Default for HoverToolbarConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            trigger_mode: ToolbarTriggerMode::TopEdgeClick,
            hover_delay_ms: 180,
            theme: ToolbarTheme::System,
            cue_bg_opacity: DEFAULT_CUE_BG_OPACITY,
            cue_icon_color: None,
            buttons: ToolbarButtonId::ALL
                .into_iter()
                .map(|id| ToolbarButtonItem { id, visible: true })
                .collect(),
        }
    }
}

/// Always-on-top indicator border settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TopmostConfig {
    pub border_enabled: bool,
    pub border_color: String,
    pub border_width: u8,
    pub border_opacity: f32,
    pub adapt_rounded_corners: bool,
    pub pause_when_maximized: bool,
}

impl Default for TopmostConfig {
    fn default() -> Self {
        Self {
            border_enabled: true,
            border_color: "#3B82F6".to_string(),
            border_width: 2,
            border_opacity: 0.9,
            adapt_rounded_corners: true,
            pause_when_maximized: true,
        }
    }
}

/// Window opacity, hotkey step increments, and hover restoration settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OpacityConfig {
    pub default_opacity_percent: u8,
    pub coarse_step_percent: u8,
    pub fine_step_percent: u8,
    pub restore_on_mouse_hover: bool,
    pub hover_fade_duration_ms: u32,
}

impl Default for OpacityConfig {
    fn default() -> Self {
        Self {
            default_opacity_percent: 75,
            coarse_step_percent: DEFAULT_OPACITY_COARSE_STEP_PERCENT,
            fine_step_percent: DEFAULT_OPACITY_FINE_STEP_PERCENT,
            restore_on_mouse_hover: false,
            hover_fade_duration_ms: 150,
        }
    }
}

/// Picture-in-Picture (PiP) floating preview and magnifier settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PipConfig {
    pub hide_original_window: bool,
    pub hover_zoom_scale: f32,
    pub magnifier_enabled: bool,
    pub magnifier_size_px: u32,
    pub magnifier_zoom: f32,
    pub smart_drag_enabled: bool,
    pub auto_move_avoid_content: bool,
}

impl Default for PipConfig {
    fn default() -> Self {
        Self {
            hide_original_window: true,
            hover_zoom_scale: 1.5,
            magnifier_enabled: false,
            magnifier_size_px: 180,
            magnifier_zoom: 2.5,
            smart_drag_enabled: true,
            auto_move_avoid_content: false,
        }
    }
}

/// Screen edge docking preference for window anchors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnchorDockPreference {
    Left,
    Right,
    #[default]
    MinMovement,
}

/// Title label display mode for window anchors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnchorTitleDisplayMode {
    Always,
    Never,
    #[default]
    MultiWindowOnly,
}

/// Mouse button action invoked on a docked window anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnchorMouseAction {
    #[default]
    Minimize,
    Close,
    Menu,
    None,
}

/// Window anchor docking and visual styling settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AnchorsConfig {
    pub auto_enabled: bool,
    pub dock_preference: AnchorDockPreference,
    pub scale_by_z_order: bool,
    pub highlight_ring_mru: bool,
    pub fade_by_z_order: bool,
    pub title_display_mode: AnchorTitleDisplayMode,
    pub max_count: u8,
    pub right_click_action: AnchorMouseAction,
    pub middle_click_action: AnchorMouseAction,
    pub auto_move_avoid_content: bool,
}

impl Default for AnchorsConfig {
    fn default() -> Self {
        Self {
            auto_enabled: false,
            dock_preference: AnchorDockPreference::MinMovement,
            scale_by_z_order: true,
            highlight_ring_mru: true,
            fade_by_z_order: true,
            title_display_mode: AnchorTitleDisplayMode::MultiWindowOnly,
            max_count: 6,
            right_click_action: AnchorMouseAction::Minimize,
            middle_click_action: AnchorMouseAction::Close,
            auto_move_avoid_content: false,
        }
    }
}

/// Minimum allowed paper warmth intensity (`0`).
pub const PAPER_WARMTH_MIN: u8 = 0;
/// Maximum allowed paper warmth intensity (`100`).
pub const PAPER_WARMTH_MAX: u8 = 100;

/// Minimum allowed paper white-point dimming (`0`).
pub const PAPER_DIM_WHITE_MIN: u8 = 0;
/// Maximum allowed paper white-point dimming (`50`).
pub const PAPER_DIM_WHITE_MAX: u8 = 50;

/// Minimum allowed paper contrast softening (`0`).
pub const PAPER_SOFT_CONTRAST_MIN: u8 = 0;
/// Maximum allowed paper contrast softening (`40`).
pub const PAPER_SOFT_CONTRAST_MAX: u8 = 40;

/// Minimum allowed E-Ink monochrome contrast (`90`).
pub const EINK_CONTRAST_MIN: u8 = 90;
/// Maximum allowed E-Ink monochrome contrast (`140`).
pub const EINK_CONTRAST_MAX: u8 = 140;

/// Minimum allowed per-window dimmer intensity (`5`).
pub const DIMMER_LEVEL_MIN: u8 = 5;
/// Maximum allowed per-window dimmer intensity (`65`).
pub const DIMMER_LEVEL_MAX: u8 = 65;

/// Minimum allowed true-acrylic host opacity percentage (`35`).
pub const ACRYLIC_OPACITY_MIN_PERCENT: u8 = 35;
/// Maximum allowed true-acrylic host opacity percentage (`95`).
pub const ACRYLIC_OPACITY_MAX_PERCENT: u8 = 95;

/// Minimum allowed true-acrylic behind-window Gaussian blur radius in pixels (`0`).
pub const ACRYLIC_BLUR_RADIUS_MIN_PX: u8 = 0;
/// Maximum allowed true-acrylic behind-window Gaussian blur radius in pixels (`48`).
pub const ACRYLIC_BLUR_RADIUS_MAX_PX: u8 = 48;
/// Default true-acrylic behind-window Gaussian blur radius in pixels (`14`).
pub const DEFAULT_ACRYLIC_BLUR_RADIUS_PX: u8 = 14;

/// Minimum allowed spotlight dim overlay opacity percentage (`20`).
pub const SPOTLIGHT_DIM_OPACITY_MIN_PERCENT: u8 = 20;
/// Maximum allowed spotlight dim overlay opacity percentage (`88`).
pub const SPOTLIGHT_DIM_OPACITY_MAX_PERCENT: u8 = 88;

/// Minimum allowed spotlight circle radius in pixels (`60`).
pub const SPOTLIGHT_CIRCLE_RADIUS_MIN_PX: u32 = 60;
/// Maximum allowed spotlight circle radius in pixels (`320`).
pub const SPOTLIGHT_CIRCLE_RADIUS_MAX_PX: u32 = 320;

/// Minimum allowed spotlight edge feather width in pixels (`8`).
pub const SPOTLIGHT_FEATHER_MIN_PX: u32 = 8;
/// Maximum allowed spotlight edge feather width in pixels (`140`).
pub const SPOTLIGHT_FEATHER_MAX_PX: u32 = 140;

/// Minimum allowed spotlight reading-ruler band height in pixels (`50`).
pub const SPOTLIGHT_BAND_HEIGHT_MIN_PX: u32 = 50;
/// Maximum allowed spotlight reading-ruler band height in pixels (`240`).
pub const SPOTLIGHT_BAND_HEIGHT_MAX_PX: u32 = 240;

/// Individual Layer 1 window visual filter toggle targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowFilterToggleKind {
    SmartDark,
    Monochrome,
    PaperTint,
    Dimmer,
    Acrylic,
}

/// Multi-select 60fps GPU shader effects that can be stacked on a single window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WindowShaderEffects {
    pub smart_dark: bool,
    pub monochrome: bool,
    pub paper_tint: bool,
    pub dimmer: bool,
}

impl WindowShaderEffects {
    /// Returns `true` when at least one shader effect is enabled.
    #[must_use]
    pub const fn is_any_active(&self) -> bool {
        self.smart_dark || self.monochrome || self.paper_tint || self.dimmer
    }

    /// Reads the active flag for `kind` (`Acrylic` always returns `false`).
    #[must_use]
    pub const fn get(&self, kind: WindowFilterToggleKind) -> bool {
        match kind {
            WindowFilterToggleKind::SmartDark => self.smart_dark,
            WindowFilterToggleKind::Monochrome => self.monochrome,
            WindowFilterToggleKind::PaperTint => self.paper_tint,
            WindowFilterToggleKind::Dimmer => self.dimmer,
            WindowFilterToggleKind::Acrylic => false,
        }
    }

    /// Sets the active flag for a shader `kind` (`Acrylic` is a no-op).
    pub fn set(&mut self, kind: WindowFilterToggleKind, enabled: bool) {
        match kind {
            WindowFilterToggleKind::SmartDark => self.smart_dark = enabled,
            WindowFilterToggleKind::Monochrome => self.monochrome = enabled,
            WindowFilterToggleKind::PaperTint => self.paper_tint = enabled,
            WindowFilterToggleKind::Dimmer => self.dimmer = enabled,
            WindowFilterToggleKind::Acrylic => {}
        }
    }

    /// Toggles a shader `kind` and returns its new state (`Acrylic` returns `false`).
    pub fn toggle(&mut self, kind: WindowFilterToggleKind) -> bool {
        match kind {
            WindowFilterToggleKind::Acrylic => false,
            _ => {
                let next = !self.get(kind);
                self.set(kind, next);
                next
            }
        }
    }
}

/// Eye-care paper tint color presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PaperPreset {
    #[default]
    Kindle,
    Sage,
    Amber,
}

/// Backdrop tone presets for dual-layer true acrylic translucency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AcrylicTone {
    #[default]
    FrostedLight,
    LiquidGlass,
    AuroraBlue,
    FrostedDark,
    WarmAmber,
}

/// Eye-care shader pipeline and true-acrylic filter parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FiltersConfig {
    pub quick_shader_preset: WindowShaderEffects,
    pub dark_auto_exempt_native_dark: bool,
    pub dark_smart_preserve_images: bool,
    pub paper_preset: PaperPreset,
    pub paper_warmth: u8,
    pub paper_dim_white: u8,
    pub paper_soft_contrast: u8,
    pub eink_contrast: u8,
    pub dimmer_level: u8,
    pub acrylic_tone: AcrylicTone,
    pub acrylic_opacity_percent: u8,
    pub acrylic_blur_radius: u8,
}

impl Default for FiltersConfig {
    fn default() -> Self {
        Self {
            quick_shader_preset: WindowShaderEffects {
                smart_dark: true,
                monochrome: false,
                paper_tint: false,
                dimmer: false,
            },
            dark_auto_exempt_native_dark: true,
            dark_smart_preserve_images: true,
            paper_preset: PaperPreset::Kindle,
            paper_warmth: 40,
            paper_dim_white: 16,
            paper_soft_contrast: 10,
            eink_contrast: 112,
            dimmer_level: 32,
            acrylic_tone: AcrylicTone::FrostedLight,
            acrylic_opacity_percent: 78,
            acrylic_blur_radius: DEFAULT_ACRYLIC_BLUR_RADIUS_PX,
        }
    }
}

/// Target scope for the focus spotlight mask layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpotlightScope {
    #[default]
    Window,
    Desktop,
}

/// Visual mask geometry for the focus spotlight overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpotlightShape {
    #[default]
    Circle,
    ReadingRuler,
    WindowCutout,
    AutoDimInactive,
}

/// Focus spotlight dimming mask configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SpotlightConfig {
    pub default_scope: SpotlightScope,
    pub default_shape: SpotlightShape,
    pub dim_opacity_percent: u8,
    pub circle_radius_px: u32,
    pub feather_px: u32,
    pub band_height_px: u32,
    pub laser_ring_enabled: bool,
    pub auto_dim_inactive_enabled: bool,
}

impl Default for SpotlightConfig {
    fn default() -> Self {
        Self {
            default_scope: SpotlightScope::Window,
            default_shape: SpotlightShape::Circle,
            dim_opacity_percent: 60,
            circle_radius_px: 150,
            feather_px: 48,
            band_height_px: 110,
            laser_ring_enabled: false,
            auto_dim_inactive_enabled: false,
        }
    }
}

/// Minimum allowed idle timeout for toggle-mode wheel adjustment sessions (`500 ms`).
pub const WHEEL_TOGGLE_IDLE_MIN_MS: u32 = 500;
/// Maximum allowed idle timeout for toggle-mode wheel adjustment sessions (`10000 ms`).
pub const WHEEL_TOGGLE_IDLE_MAX_MS: u32 = 10_000;
/// Default idle timeout for toggle-mode wheel adjustment sessions (`2000 ms`).
pub const DEFAULT_WHEEL_TOGGLE_IDLE_MS: u32 = 2_000;

/// How a hotkey-activated wheel adjustment session ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WheelTriggerMode {
    /// Active while the configured trigger hotkey (or its modifiers) stays held down.
    #[default]
    Hold,
    /// Press once to enter wheel adjustment mode; press again, click, press Esc, or wait for idle timeout to exit.
    Toggle,
}

/// Step granularity for wheel-based continuous parameter adjustment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WheelPrecision {
    Coarse,
    Fine,
}

/// Continuous window/overlay parameters supporting zero-hook hotkey + mouse wheel adjustment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WheelAdjustTarget {
    Opacity,
    SpotlightSize,
    SpotlightDim,
    PaperWarmth,
    DimmerLevel,
    AcrylicOpacity,
}

impl WheelAdjustTarget {
    /// Complete ordered list of all wheel-adjustable parameters.
    pub const ALL: [Self; 6] = [
        Self::Opacity,
        Self::SpotlightSize,
        Self::SpotlightDim,
        Self::PaperWarmth,
        Self::DimmerLevel,
        Self::AcrylicOpacity,
    ];

    /// Returns `(default_coarse_step, default_fine_step)` for this target.
    #[must_use]
    pub const fn default_steps(self) -> (u16, u16) {
        match self {
            Self::Opacity => (
                DEFAULT_OPACITY_COARSE_STEP_PERCENT as u16,
                DEFAULT_OPACITY_FINE_STEP_PERCENT as u16,
            ),
            Self::SpotlightSize => (24, 6),
            Self::SpotlightDim => (10, 2),
            Self::PaperWarmth => (10, 2),
            Self::DimmerLevel => (8, 2),
            Self::AcrylicOpacity => (8, 2),
        }
    }

    /// Returns `(min_step, max_step)` valid bounds for this target.
    #[must_use]
    pub const fn step_bounds(self) -> (u16, u16) {
        match self {
            Self::Opacity => (1, 50),
            Self::SpotlightSize => (2, 80),
            Self::SpotlightDim => (1, 30),
            Self::PaperWarmth => (1, 35),
            Self::DimmerLevel => (1, 25),
            Self::AcrylicOpacity => (1, 25),
        }
    }

    /// Maps `(self, precision)` to its unified [`crate::hotkey::HotkeyAction`] slot.
    #[must_use]
    pub const fn hotkey_action(self, precision: WheelPrecision) -> crate::hotkey::HotkeyAction {
        use crate::hotkey::HotkeyAction;
        match (self, precision) {
            (Self::Opacity, WheelPrecision::Coarse) => HotkeyAction::WheelOpacityCoarse,
            (Self::Opacity, WheelPrecision::Fine) => HotkeyAction::WheelOpacityFine,
            (Self::SpotlightSize, WheelPrecision::Coarse) => HotkeyAction::WheelSpotlightSizeCoarse,
            (Self::SpotlightSize, WheelPrecision::Fine) => HotkeyAction::WheelSpotlightSizeFine,
            (Self::SpotlightDim, WheelPrecision::Coarse) => HotkeyAction::WheelSpotlightDimCoarse,
            (Self::SpotlightDim, WheelPrecision::Fine) => HotkeyAction::WheelSpotlightDimFine,
            (Self::PaperWarmth, WheelPrecision::Coarse) => HotkeyAction::WheelPaperWarmthCoarse,
            (Self::PaperWarmth, WheelPrecision::Fine) => HotkeyAction::WheelPaperWarmthFine,
            (Self::DimmerLevel, WheelPrecision::Coarse) => HotkeyAction::WheelDimmerLevelCoarse,
            (Self::DimmerLevel, WheelPrecision::Fine) => HotkeyAction::WheelDimmerLevelFine,
            (Self::AcrylicOpacity, WheelPrecision::Coarse) => {
                HotkeyAction::WheelAcrylicOpacityCoarse
            }
            (Self::AcrylicOpacity, WheelPrecision::Fine) => HotkeyAction::WheelAcrylicOpacityFine,
        }
    }
}

/// Per-parameter enablement and coarse/fine wheel step configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WheelAdjustItemConfig {
    pub target: WheelAdjustTarget,
    pub enabled: bool,
    pub coarse_step: u16,
    pub fine_step: u16,
}

impl Default for WheelAdjustItemConfig {
    fn default() -> Self {
        Self::default_for(WheelAdjustTarget::Opacity)
    }
}

impl WheelAdjustItemConfig {
    /// Builds default configuration for the given [`WheelAdjustTarget`].
    #[must_use]
    pub const fn default_for(target: WheelAdjustTarget) -> Self {
        let (coarse_step, fine_step) = target.default_steps();
        Self {
            target,
            enabled: true,
            coarse_step,
            fine_step,
        }
    }
}

/// Zero-hook hotkey + mouse wheel adjustment preferences and per-parameter steps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WheelAdjustConfig {
    pub enabled: bool,
    pub show_bubble: bool,
    pub trigger_mode: WheelTriggerMode,
    pub top_edge_cue_wheel_opacity: bool,
    pub toggle_idle_timeout_ms: u32,
    pub items: Vec<WheelAdjustItemConfig>,
}

impl Default for WheelAdjustConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            show_bubble: true,
            trigger_mode: WheelTriggerMode::Hold,
            top_edge_cue_wheel_opacity: true,
            toggle_idle_timeout_ms: DEFAULT_WHEEL_TOGGLE_IDLE_MS,
            items: WheelAdjustTarget::ALL
                .into_iter()
                .map(WheelAdjustItemConfig::default_for)
                .collect(),
        }
    }
}

impl WheelAdjustConfig {
    /// Looks up the per-target item config, falling back to its built-in default.
    #[must_use]
    pub fn item_for(&self, target: WheelAdjustTarget) -> WheelAdjustItemConfig {
        self.items
            .iter()
            .find(|item| item.target == target)
            .cloned()
            .unwrap_or_else(|| WheelAdjustItemConfig::default_for(target))
    }
}

/// Global keyboard shortcut bindings for single-window, opacity steps, filters, spotlight, wheel-adjust, and batch operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HotkeysConfig {
    pub toggle_topmost: String,
    pub toggle_opacity: String,
    pub opacity_coarse_up: String,
    pub opacity_coarse_down: String,
    pub opacity_fine_up: String,
    pub opacity_fine_down: String,
    pub opacity_reset: String,
    pub toggle_click_through: String,
    pub toggle_pip: String,
    pub toggle_pip_interact: String,
    pub start_pip_crop: String,
    pub toggle_dark: String,
    #[serde(alias = "toggleGlass")]
    pub toggle_paper: String,
    pub toggle_monochrome: String,
    pub toggle_dimmer: String,
    pub toggle_acrylic: String,
    pub toggle_spotlight: String,
    pub toggle_desktop_spotlight: String,
    pub trigger_spotlight_pulse: String,
    pub toggle_auto_dim_inactive: String,
    pub toggle_anchor: String,
    pub apply_remembered_state: String,
    pub wheel_opacity_coarse: String,
    pub wheel_opacity_fine: String,
    pub wheel_spotlight_size_coarse: String,
    pub wheel_spotlight_size_fine: String,
    pub wheel_spotlight_dim_coarse: String,
    pub wheel_spotlight_dim_fine: String,
    pub wheel_paper_warmth_coarse: String,
    pub wheel_paper_warmth_fine: String,
    pub wheel_dimmer_level_coarse: String,
    pub wheel_dimmer_level_fine: String,
    pub wheel_acrylic_opacity_coarse: String,
    pub wheel_acrylic_opacity_fine: String,
    pub batch_shrink_all: String,
    pub batch_minimize_all_pip: String,
    pub batch_exit_all_pip: String,
    pub batch_untop_all: String,
    pub batch_toggle_anchors: String,
}

impl Default for HotkeysConfig {
    fn default() -> Self {
        Self {
            toggle_topmost: "Alt+Z".to_string(),
            toggle_opacity: "Alt+A".to_string(),
            opacity_coarse_up: String::new(),
            opacity_coarse_down: String::new(),
            opacity_fine_up: String::new(),
            opacity_fine_down: String::new(),
            opacity_reset: String::new(),
            toggle_click_through: "Alt+X".to_string(),
            toggle_pip: "Alt+Q".to_string(),
            toggle_pip_interact: "Alt+Shift+Q".to_string(),
            start_pip_crop: "Alt+C".to_string(),
            toggle_dark: "Alt+W".to_string(),
            toggle_paper: "Alt+G".to_string(),
            toggle_monochrome: String::new(),
            toggle_dimmer: String::new(),
            toggle_acrylic: String::new(),
            toggle_spotlight: "Alt+F".to_string(),
            toggle_desktop_spotlight: "Alt+Shift+G".to_string(),
            trigger_spotlight_pulse: String::new(),
            toggle_auto_dim_inactive: String::new(),
            toggle_anchor: "Alt+S".to_string(),
            apply_remembered_state: String::new(),
            wheel_opacity_coarse: String::new(),
            wheel_opacity_fine: String::new(),
            wheel_spotlight_size_coarse: String::new(),
            wheel_spotlight_size_fine: String::new(),
            wheel_spotlight_dim_coarse: String::new(),
            wheel_spotlight_dim_fine: String::new(),
            wheel_paper_warmth_coarse: String::new(),
            wheel_paper_warmth_fine: String::new(),
            wheel_dimmer_level_coarse: String::new(),
            wheel_dimmer_level_fine: String::new(),
            wheel_acrylic_opacity_coarse: String::new(),
            wheel_acrylic_opacity_fine: String::new(),
            batch_shrink_all: "Alt+Shift+S".to_string(),
            batch_minimize_all_pip: "Alt+Shift+M".to_string(),
            batch_exit_all_pip: "Alt+Shift+E".to_string(),
            batch_untop_all: "Alt+Shift+Z".to_string(),
            batch_toggle_anchors: "Alt+Shift+A".to_string(),
        }
    }
}

/// Process filtering strategy for excluding or restricting managed applications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RuleFilterMode {
    #[default]
    Blacklist,
    Whitelist,
}

/// Normalized crop rectangle (`0.0..=1.0`) for PiP region capture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NormalizedCropRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Default for NormalizedCropRect {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        }
    }
}

impl NormalizedCropRect {
    /// Clamps coordinates into `0.0..=1.0` with minimum size `0.05` and bounds within unit square.
    pub fn clamp(&mut self) {
        self.x = clamp_finite(self.x, 0.0, 0.0, 0.95);
        self.y = clamp_finite(self.y, 0.0, 0.0, 0.95);
        self.width = clamp_finite(self.width, 1.0 - self.x, 0.05, 1.0 - self.x);
        self.height = clamp_finite(self.height, 1.0 - self.y, 0.05, 1.0 - self.y);
    }
}

/// Persisted per-application window state profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SavedAppProfile {
    pub id: String,
    pub enabled: bool,
    pub exe_name: String,
    pub class_pattern: Option<String>,
    pub title_regex: Option<String>,
    pub topmost: Option<bool>,
    pub opacity_percent: Option<u8>,
    pub click_through: Option<bool>,
    pub shader_effects: WindowShaderEffects,
    pub acrylic_mode: Option<bool>,
    pub spotlight_enabled: Option<bool>,
    pub pip_crop_norm: Option<NormalizedCropRect>,
}

impl Default for SavedAppProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            enabled: true,
            exe_name: String::new(),
            class_pattern: None,
            title_regex: None,
            topmost: None,
            opacity_percent: None,
            click_through: None,
            shader_effects: WindowShaderEffects::default(),
            acrylic_mode: None,
            spotlight_enabled: None,
            pip_crop_norm: None,
        }
    }
}

impl SavedAppProfile {
    /// Projects this profile into the unified [`WindowStateBundle`] representation so pinned
    /// rules and auto-remembered app states share a single application pipeline.
    #[must_use]
    pub fn to_state_bundle(&self) -> WindowStateBundle {
        WindowStateBundle::from_legacy_fields(
            self.topmost,
            self.opacity_percent,
            self.click_through,
            self.shader_effects,
            self.acrylic_mode,
            self.spotlight_enabled,
            self.pip_crop_norm.clone(),
        )
    }

    /// Constructs a [`SavedAppProfile`] directly from a [`WindowStateBundle`].
    #[must_use]
    pub fn from_state_bundle(
        id: String,
        exe_name: String,
        enabled: bool,
        bundle: &WindowStateBundle,
    ) -> Self {
        use crate::window_state::{
            AcrylicModuleState, ClickThroughModuleState, OpacityModuleState, SpotlightModuleState,
            TopmostModuleState, MODULE_ACRYLIC, MODULE_CLICK_THROUGH, MODULE_OPACITY,
            MODULE_PIP_CROP, MODULE_SHADER_EFFECTS, MODULE_SPOTLIGHT, MODULE_TOPMOST,
        };

        let normalized = WindowStateModuleRegistry::builtin().normalize_bundle(bundle);
        let topmost = normalized
            .get_typed::<TopmostModuleState>(MODULE_TOPMOST)
            .filter(|s| s.enabled)
            .map(|_| true);
        let opacity_percent = normalized
            .get_typed::<OpacityModuleState>(MODULE_OPACITY)
            .map(|s| s.percent);
        let click_through = normalized
            .get_typed::<ClickThroughModuleState>(MODULE_CLICK_THROUGH)
            .filter(|s| s.enabled)
            .map(|_| true);
        let acrylic_mode = normalized
            .get_typed::<AcrylicModuleState>(MODULE_ACRYLIC)
            .filter(|s| s.enabled)
            .map(|_| true);
        let shader_effects = if acrylic_mode == Some(true) {
            WindowShaderEffects::default()
        } else {
            normalized
                .get_typed::<WindowShaderEffects>(MODULE_SHADER_EFFECTS)
                .unwrap_or_default()
        };
        let spotlight_enabled = normalized
            .get_typed::<SpotlightModuleState>(MODULE_SPOTLIGHT)
            .filter(|s| s.enabled)
            .map(|_| true);
        let pip_crop_norm = normalized.get_typed::<NormalizedCropRect>(MODULE_PIP_CROP);

        Self {
            id,
            enabled,
            exe_name,
            class_pattern: None,
            title_regex: None,
            topmost,
            opacity_percent,
            click_through,
            shader_effects,
            acrylic_mode,
            spotlight_enabled,
            pip_crop_norm,
        }
    }
}

/// Application filtering rules, auto-remembered per-app states, and saved per-app profiles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppRulesConfig {
    pub filter_mode: RuleFilterMode,
    pub blacklist: Vec<String>,
    pub whitelist: Vec<String>,
    pub auto_remember_last_state: bool,
    pub auto_apply_remembered_on_launch: bool,
    pub skip_click_through_on_auto_restore: bool,
    pub remembered_apps: Vec<RememberedAppState>,
    pub saved_profiles: Vec<SavedAppProfile>,
}

impl Default for AppRulesConfig {
    fn default() -> Self {
        Self {
            filter_mode: RuleFilterMode::Blacklist,
            blacklist: vec![
                "cs2.exe".to_string(),
                "valorant.exe".to_string(),
                "mstsc.exe".to_string(),
            ],
            whitelist: Vec::new(),
            auto_remember_last_state: true,
            auto_apply_remembered_on_launch: true,
            skip_click_through_on_auto_restore: true,
            remembered_apps: Vec::new(),
            saved_profiles: Vec::new(),
        }
    }
}

/// Strictly parses a `#RRGGBB` 6-digit hexadecimal color string (case-insensitive) into `(r, g, b)`.
pub fn parse_hex_rgb(hex: &str) -> CoreResult<(u8, u8, u8)> {
    parse_hex_rgb_for_field(hex, "topmost.borderColor", "边框颜色")
}

fn parse_hex_rgb_for_field(
    hex: &str,
    field: &'static str,
    label_zh: &str,
) -> CoreResult<(u8, u8, u8)> {
    let bytes = hex.as_bytes();
    if bytes.len() != 7 || bytes[0] != b'#' || !bytes[1..].iter().all(u8::is_ascii_hexdigit) {
        return Err(CoreError::Validation {
            field,
            message: format!(
                "{label_zh} \"{hex}\" 格式无效，必须为 #RRGGBB 六位十六进制颜色值（例如 #3B82F6）"
            ),
        });
    }

    let r = u8::from_str_radix(&hex[1..3], 16).map_err(|_| CoreError::Validation {
        field,
        message: format!("{label_zh} \"{hex}\" 的红色通道解析失败"),
    })?;
    let g = u8::from_str_radix(&hex[3..5], 16).map_err(|_| CoreError::Validation {
        field,
        message: format!("{label_zh} \"{hex}\" 的绿色通道解析失败"),
    })?;
    let b = u8::from_str_radix(&hex[5..7], 16).map_err(|_| CoreError::Validation {
        field,
        message: format!("{label_zh} \"{hex}\" 的蓝色通道解析失败"),
    })?;

    Ok((r, g, b))
}

impl AppConfig {
    /// Validates semantic constraints and clamps numeric ranges in place.
    pub fn validate_and_clamp(&mut self) -> CoreResult<()> {
        if self.schema_version == 0 {
            self.schema_version = CURRENT_SCHEMA_VERSION;
        }

        if self.general.language.trim().is_empty() {
            self.general.language = "zh-CN".to_string();
        }

        // Hover toolbar delay, pull-down cue appearance & button deduplication/completion
        self.hover_toolbar.hover_delay_ms = self.hover_toolbar.hover_delay_ms.clamp(0, 2000);
        self.hover_toolbar.cue_bg_opacity = self.hover_toolbar.cue_bg_opacity.min(100);
        if let Some(raw_icon_color) = self.hover_toolbar.cue_icon_color.as_deref() {
            let trimmed = raw_icon_color.trim();
            if trimmed.is_empty() {
                self.hover_toolbar.cue_icon_color = None;
            } else {
                let (r, g, b) = parse_hex_rgb_for_field(
                    trimmed,
                    "hoverToolbar.cueIconColor",
                    "下拉符号颜色",
                )?;
                self.hover_toolbar.cue_icon_color = Some(format!("#{r:02X}{g:02X}{b:02X}"));
            }
        }
        normalize_toolbar_buttons(&mut self.hover_toolbar.buttons);

        // Topmost border color (strict validation + uppercase normalization) & bounds
        let (r, g, b) = parse_hex_rgb(&self.topmost.border_color)?;
        self.topmost.border_color = format!("#{r:02X}{g:02X}{b:02X}");
        self.topmost.border_width = self.topmost.border_width.clamp(1, 8);
        self.topmost.border_opacity = clamp_finite(self.topmost.border_opacity, 0.9, 0.1, 1.0);

        // Opacity safety floor (>= 3% prevents invisible windows) and hotkey step clamping
        self.opacity.default_opacity_percent = self
            .opacity
            .default_opacity_percent
            .clamp(OPACITY_MIN_PERCENT, OPACITY_MAX_PERCENT);
        self.opacity.coarse_step_percent = self
            .opacity
            .coarse_step_percent
            .clamp(OPACITY_COARSE_STEP_MIN, OPACITY_COARSE_STEP_MAX);
        self.opacity.fine_step_percent = self
            .opacity
            .fine_step_percent
            .clamp(OPACITY_FINE_STEP_MIN, OPACITY_FINE_STEP_MAX);
        self.opacity.hover_fade_duration_ms = self.opacity.hover_fade_duration_ms.clamp(0, 1000);

        // PiP bounds
        self.pip.hover_zoom_scale = clamp_finite(self.pip.hover_zoom_scale, 1.5, 1.0, 3.0);
        self.pip.magnifier_size_px = self.pip.magnifier_size_px.clamp(100, 400);
        self.pip.magnifier_zoom = clamp_finite(self.pip.magnifier_zoom, 2.5, 1.5, 5.0);

        // Anchors bounds
        self.anchors.max_count = self.anchors.max_count.clamp(1, 20);

        // Filters bounds
        self.filters.paper_warmth = self
            .filters
            .paper_warmth
            .clamp(PAPER_WARMTH_MIN, PAPER_WARMTH_MAX);
        self.filters.paper_dim_white = self
            .filters
            .paper_dim_white
            .clamp(PAPER_DIM_WHITE_MIN, PAPER_DIM_WHITE_MAX);
        self.filters.paper_soft_contrast = self
            .filters
            .paper_soft_contrast
            .clamp(PAPER_SOFT_CONTRAST_MIN, PAPER_SOFT_CONTRAST_MAX);
        self.filters.eink_contrast = self
            .filters
            .eink_contrast
            .clamp(EINK_CONTRAST_MIN, EINK_CONTRAST_MAX);
        self.filters.dimmer_level = self
            .filters
            .dimmer_level
            .clamp(DIMMER_LEVEL_MIN, DIMMER_LEVEL_MAX);
        self.filters.acrylic_opacity_percent = self
            .filters
            .acrylic_opacity_percent
            .clamp(ACRYLIC_OPACITY_MIN_PERCENT, ACRYLIC_OPACITY_MAX_PERCENT);
        self.filters.acrylic_blur_radius = self
            .filters
            .acrylic_blur_radius
            .clamp(ACRYLIC_BLUR_RADIUS_MIN_PX, ACRYLIC_BLUR_RADIUS_MAX_PX);

        // Spotlight bounds
        self.spotlight.dim_opacity_percent = self
            .spotlight
            .dim_opacity_percent
            .clamp(SPOTLIGHT_DIM_OPACITY_MIN_PERCENT, SPOTLIGHT_DIM_OPACITY_MAX_PERCENT);
        self.spotlight.circle_radius_px = self
            .spotlight
            .circle_radius_px
            .clamp(SPOTLIGHT_CIRCLE_RADIUS_MIN_PX, SPOTLIGHT_CIRCLE_RADIUS_MAX_PX);
        self.spotlight.feather_px = self
            .spotlight
            .feather_px
            .clamp(SPOTLIGHT_FEATHER_MIN_PX, SPOTLIGHT_FEATHER_MAX_PX);
        self.spotlight.band_height_px = self
            .spotlight
            .band_height_px
            .clamp(SPOTLIGHT_BAND_HEIGHT_MIN_PX, SPOTLIGHT_BAND_HEIGHT_MAX_PX);

        // Wheel-adjust bounds, deduplication, and completion
        self.wheel_adjust.toggle_idle_timeout_ms = self
            .wheel_adjust
            .toggle_idle_timeout_ms
            .clamp(WHEEL_TOGGLE_IDLE_MIN_MS, WHEEL_TOGGLE_IDLE_MAX_MS);
        normalize_wheel_adjust_items(&mut self.wheel_adjust.items);

        // App rules saved profiles validation & clamping
        for profile in &mut self.app_rules.saved_profiles {
            if let Some(opacity) = profile.opacity_percent.as_mut() {
                *opacity = (*opacity).clamp(OPACITY_MIN_PERCENT, OPACITY_MAX_PERCENT);
            }
            if profile.acrylic_mode == Some(true) {
                profile.shader_effects = WindowShaderEffects::default();
            }
            if let Some(crop) = profile.pip_crop_norm.as_mut() {
                crop.clamp();
            }
            if let Some(pattern) = profile.title_regex.as_deref() {
                if !pattern.is_empty() {
                    Regex::new(pattern).map_err(|err| CoreError::Validation {
                        field: "appRules.savedProfiles.titleRegex",
                        message: format!("标题正则表达式 \"{pattern}\" 无效：{err}"),
                    })?;
                }
            }
        }

        // Auto-remembered per-app window state bundles: normalize, deduplicate by exe_name, cap LRU size
        let module_registry = WindowStateModuleRegistry::builtin();
        let mut deduped_remembered: Vec<RememberedAppState> =
            Vec::with_capacity(self.app_rules.remembered_apps.len().min(MAX_REMEMBERED_APPS));
        for entry in self.app_rules.remembered_apps.drain(..) {
            let normalized_exe = normalize_exe_name(&entry.exe_name);
            if normalized_exe.is_empty() {
                continue;
            }
            let normalized_bundle = module_registry.normalize_bundle(&entry.state);
            if normalized_bundle.is_empty() {
                continue;
            }
            let cleaned = RememberedAppState {
                exe_name: normalized_exe.clone(),
                display_name: entry
                    .display_name
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                auto_apply_on_launch: entry.auto_apply_on_launch,
                updated_at_ms: entry.updated_at_ms,
                state: normalized_bundle,
            };
            if let Some(existing) = deduped_remembered
                .iter_mut()
                .find(|item| item.exe_name == normalized_exe)
            {
                if cleaned.updated_at_ms >= existing.updated_at_ms {
                    *existing = cleaned;
                }
            } else {
                deduped_remembered.push(cleaned);
            }
        }
        deduped_remembered.sort_by(|a, b| {
            b.updated_at_ms
                .cmp(&a.updated_at_ms)
                .then_with(|| a.exe_name.cmp(&b.exe_name))
        });
        deduped_remembered.truncate(MAX_REMEMBERED_APPS);
        self.app_rules.remembered_apps = deduped_remembered;

        Ok(())
    }

    /// Deep-merges a partial JSON object onto `self`, deserializes into a fresh [`AppConfig`],
    /// and runs [`AppConfig::validate_and_clamp`] without mutating `self`.
    pub fn apply_json_patch(&self, patch: &ConfigPatch) -> CoreResult<Self> {
        if !patch.is_object() {
            return Err(CoreError::Validation {
                field: "patch",
                message: "配置更新补丁必须是 JSON 对象".to_string(),
            });
        }

        let mut merged = serde_json::to_value(self)?;
        merge_json_value(&mut merged, patch);

        let mut next: Self = serde_json::from_value(merged)?;
        next.validate_and_clamp()?;
        Ok(next)
    }
}

fn clamp_finite(value: f32, default: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        default.clamp(min, max)
    }
}

fn normalize_wheel_adjust_items(items: &mut Vec<WheelAdjustItemConfig>) {
    let mut normalized = Vec::with_capacity(WheelAdjustTarget::ALL.len());
    for target in WheelAdjustTarget::ALL {
        let mut entry = items
            .iter()
            .find(|item| item.target == target)
            .cloned()
            .unwrap_or_else(|| WheelAdjustItemConfig::default_for(target));
        let (min_step, max_step) = target.step_bounds();
        entry.coarse_step = entry.coarse_step.clamp(min_step, max_step);
        entry.fine_step = entry.fine_step.clamp(min_step, max_step);
        normalized.push(entry);
    }
    *items = normalized;
}

fn normalize_toolbar_buttons(buttons: &mut Vec<ToolbarButtonItem>) {
    let mut normalized = Vec::with_capacity(ToolbarButtonId::ALL.len());
    let mut seen = [false; 6];

    for item in buttons.iter() {
        let idx = toolbar_button_index(item.id);
        if !seen[idx] {
            seen[idx] = true;
            normalized.push(item.clone());
        }
    }

    for id in ToolbarButtonId::ALL {
        let idx = toolbar_button_index(id);
        if !seen[idx] {
            normalized.push(ToolbarButtonItem { id, visible: true });
        }
    }

    *buttons = normalized;
}

const fn toolbar_button_index(id: ToolbarButtonId) -> usize {
    match id {
        ToolbarButtonId::Pip => 0,
        ToolbarButtonId::Dark => 1,
        ToolbarButtonId::Topmost => 2,
        ToolbarButtonId::Anchor => 3,
        ToolbarButtonId::Spotlight => 4,
        ToolbarButtonId::Opacity => 5,
    }
}

fn merge_json_value(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(base_map), Value::Object(patch_map)) => {
            for (key, value) in patch_map {
                match base_map.get_mut(key) {
                    Some(existing) => merge_json_value(existing, value),
                    None => {
                        base_map.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (base_slot, patch_val) => {
            *base_slot = patch_val.clone();
        }
    }
}
