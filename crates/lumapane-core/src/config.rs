//! Application configuration schema (v1), defaults, validation, clamping, and JSON patching.

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, CoreResult};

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
            hotkeys: HotkeysConfig::default(),
            app_rules: AppRulesConfig::default(),
        }
    }
}

/// General startup, elevation, fullscreen pause, and localization settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GeneralConfig {
    pub launch_at_startup: bool,
    pub run_as_admin: bool,
    pub pause_in_fullscreen: bool,
    pub language: String,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            launch_at_startup: false,
            run_as_admin: false,
            pause_in_fullscreen: true,
            language: "zh-CN".to_string(),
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
    #[default]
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
    Glass,
    Opacity,
}

impl ToolbarButtonId {
    /// Canonical default order of all six toolbar action buttons.
    pub const ALL: [Self; 6] = [
        Self::Pip,
        Self::Dark,
        Self::Topmost,
        Self::Anchor,
        Self::Glass,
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

/// Floating title-bar hover toolbar configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HoverToolbarConfig {
    pub enabled: bool,
    pub trigger_mode: ToolbarTriggerMode,
    pub hover_delay_ms: u32,
    pub theme: ToolbarTheme,
    pub buttons: Vec<ToolbarButtonItem>,
}

impl Default for HoverToolbarConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            trigger_mode: ToolbarTriggerMode::TopEdgeClick,
            hover_delay_ms: 180,
            theme: ToolbarTheme::Dark,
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

/// Window opacity and hover restoration settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OpacityConfig {
    pub default_opacity_percent: u8,
    pub restore_on_mouse_hover: bool,
    pub hover_fade_duration_ms: u32,
}

impl Default for OpacityConfig {
    fn default() -> Self {
        Self {
            default_opacity_percent: 75,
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

/// Minimum allowed frosted-glass Gaussian blur radius (`2.0` px).
pub const GLASS_BLUR_MIN_PX: f32 = 2.0;

/// Maximum allowed frosted-glass Gaussian blur radius (`48.0` px).
pub const GLASS_BLUR_MAX_PX: f32 = 48.0;

/// Dark mode and frosted-glass filter parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FiltersConfig {
    pub dark_auto_exempt_native_dark: bool,
    pub dark_smart_preserve_images: bool,
    pub glass_blur_radius: f32,
    pub glass_bg_opacity: f32,
    pub glass_text_opacity: f32,
    pub glass_image_opacity: f32,
}

impl Default for FiltersConfig {
    fn default() -> Self {
        Self {
            dark_auto_exempt_native_dark: true,
            dark_smart_preserve_images: true,
            glass_blur_radius: 18.0,
            glass_bg_opacity: 0.45,
            glass_text_opacity: 1.0,
            glass_image_opacity: 0.95,
        }
    }
}

/// Global keyboard shortcut bindings for single-window and batch operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HotkeysConfig {
    pub toggle_topmost: String,
    pub toggle_opacity: String,
    pub toggle_click_through: String,
    pub toggle_pip: String,
    pub toggle_pip_interact: String,
    pub start_pip_crop: String,
    pub toggle_dark: String,
    pub toggle_glass: String,
    pub toggle_anchor: String,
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
            toggle_click_through: "Alt+X".to_string(),
            toggle_pip: "Alt+Q".to_string(),
            toggle_pip_interact: "Alt+Shift+Q".to_string(),
            start_pip_crop: "Alt+C".to_string(),
            toggle_dark: "Alt+W".to_string(),
            toggle_glass: "Alt+G".to_string(),
            toggle_anchor: "Alt+S".to_string(),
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
    pub dark_mode: Option<bool>,
    pub glass_mode: Option<bool>,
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
            dark_mode: None,
            glass_mode: None,
            pip_crop_norm: None,
        }
    }
}

/// Application filtering rules and saved per-app profiles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppRulesConfig {
    pub filter_mode: RuleFilterMode,
    pub blacklist: Vec<String>,
    pub whitelist: Vec<String>,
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
            saved_profiles: Vec::new(),
        }
    }
}

/// Strictly parses a `#RRGGBB` 6-digit hexadecimal color string (case-insensitive) into `(r, g, b)`.
pub fn parse_hex_rgb(hex: &str) -> CoreResult<(u8, u8, u8)> {
    let bytes = hex.as_bytes();
    if bytes.len() != 7 || bytes[0] != b'#' || !bytes[1..].iter().all(u8::is_ascii_hexdigit) {
        return Err(CoreError::Validation {
            field: "topmost.borderColor",
            message: format!(
                "边框颜色 \"{hex}\" 格式无效，必须为 #RRGGBB 六位十六进制颜色值（例如 #3B82F6）"
            ),
        });
    }

    let r = u8::from_str_radix(&hex[1..3], 16).map_err(|_| CoreError::Validation {
        field: "topmost.borderColor",
        message: format!("边框颜色 \"{hex}\" 的红色通道解析失败"),
    })?;
    let g = u8::from_str_radix(&hex[3..5], 16).map_err(|_| CoreError::Validation {
        field: "topmost.borderColor",
        message: format!("边框颜色 \"{hex}\" 的绿色通道解析失败"),
    })?;
    let b = u8::from_str_radix(&hex[5..7], 16).map_err(|_| CoreError::Validation {
        field: "topmost.borderColor",
        message: format!("边框颜色 \"{hex}\" 的蓝色通道解析失败"),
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

        // Hover toolbar delay & button deduplication/completion
        self.hover_toolbar.hover_delay_ms = self.hover_toolbar.hover_delay_ms.clamp(0, 2000);
        normalize_toolbar_buttons(&mut self.hover_toolbar.buttons);

        // Topmost border color (strict validation + uppercase normalization) & bounds
        let (r, g, b) = parse_hex_rgb(&self.topmost.border_color)?;
        self.topmost.border_color = format!("#{r:02X}{g:02X}{b:02X}");
        self.topmost.border_width = self.topmost.border_width.clamp(1, 8);
        self.topmost.border_opacity = clamp_finite(self.topmost.border_opacity, 0.9, 0.1, 1.0);

        // Opacity safety floor (>= 10% prevents invisible windows)
        self.opacity.default_opacity_percent = self.opacity.default_opacity_percent.clamp(10, 100);
        self.opacity.hover_fade_duration_ms = self.opacity.hover_fade_duration_ms.clamp(0, 1000);

        // PiP bounds
        self.pip.hover_zoom_scale = clamp_finite(self.pip.hover_zoom_scale, 1.5, 1.0, 3.0);
        self.pip.magnifier_size_px = self.pip.magnifier_size_px.clamp(100, 400);
        self.pip.magnifier_zoom = clamp_finite(self.pip.magnifier_zoom, 2.5, 1.5, 5.0);

        // Anchors bounds
        self.anchors.max_count = self.anchors.max_count.clamp(1, 20);

        // Filters bounds
        self.filters.glass_blur_radius = clamp_finite(
            self.filters.glass_blur_radius,
            18.0,
            GLASS_BLUR_MIN_PX,
            GLASS_BLUR_MAX_PX,
        );
        self.filters.glass_bg_opacity =
            clamp_finite(self.filters.glass_bg_opacity, 0.45, 0.05, 1.0);
        self.filters.glass_text_opacity =
            clamp_finite(self.filters.glass_text_opacity, 1.0, 0.2, 1.0);
        self.filters.glass_image_opacity =
            clamp_finite(self.filters.glass_image_opacity, 0.95, 0.1, 1.0);

        // App rules saved profiles validation & clamping
        for profile in &mut self.app_rules.saved_profiles {
            if let Some(opacity) = profile.opacity_percent.as_mut() {
                *opacity = (*opacity).clamp(10, 100);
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
        ToolbarButtonId::Glass => 4,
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
