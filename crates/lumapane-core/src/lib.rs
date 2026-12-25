//! Pure, platform-independent domain models and logic for LumaPane.
//!
//! This crate intentionally has zero dependency on Win32, Tauri, Wry, or Tao so
//! configuration schemas, hotkey parsing, and application rule matching remain
//! fast and deterministically testable in memory.

pub mod config;
pub mod error;
pub mod hotkey;
pub mod ledger;
pub mod protocol;
pub mod rules;
pub mod store;
pub mod window_state;

pub use config::{
    parse_hex_rgb, AcrylicTone, AnchorDockPreference, AnchorMouseAction, AnchorTitleDisplayMode,
    AnchorsConfig, AppConfig, AppRulesConfig, ConfigPatch, FiltersConfig, GeneralConfig,
    HotkeysConfig, HoverToolbarConfig, NormalizedCropRect, OpacityConfig, PaperPreset, PipConfig,
    RuleFilterMode, SavedAppProfile, SettingsAccentColor, SettingsThemeMode, SpotlightConfig,
    SpotlightScope, SpotlightShape, ToolbarButtonId, ToolbarButtonItem, ToolbarTheme,
    ToolbarTriggerMode, TopmostConfig, WheelAdjustConfig, WheelAdjustItemConfig, WheelAdjustTarget,
    WheelPrecision, WheelTriggerMode, WindowFilterToggleKind, WindowShaderEffects,
    ACRYLIC_BLUR_RADIUS_MAX_PX, ACRYLIC_BLUR_RADIUS_MIN_PX, ACRYLIC_OPACITY_MAX_PERCENT,
    ACRYLIC_OPACITY_MIN_PERCENT, CURRENT_SCHEMA_VERSION, DEFAULT_ACRYLIC_BLUR_RADIUS_PX,
    DEFAULT_CUE_BG_OPACITY, DEFAULT_WHEEL_TOGGLE_IDLE_MS, DIMMER_LEVEL_MAX, DIMMER_LEVEL_MIN,
    EINK_CONTRAST_MAX, EINK_CONTRAST_MIN, PAPER_DIM_WHITE_MAX, PAPER_DIM_WHITE_MIN,
    PAPER_SOFT_CONTRAST_MAX, PAPER_SOFT_CONTRAST_MIN, PAPER_WARMTH_MAX, PAPER_WARMTH_MIN,
    SPOTLIGHT_BAND_HEIGHT_MAX_PX, SPOTLIGHT_BAND_HEIGHT_MIN_PX, SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
    SPOTLIGHT_CIRCLE_RADIUS_MIN_PX, SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
    SPOTLIGHT_DIM_OPACITY_MIN_PERCENT, SPOTLIGHT_FEATHER_MAX_PX, SPOTLIGHT_FEATHER_MIN_PX,
    WHEEL_TOGGLE_IDLE_MAX_MS, WHEEL_TOGGLE_IDLE_MIN_MS,
};
pub use error::{CoreError, CoreResult};
pub use hotkey::{
    analyze_hotkeys_config, match_likely_hotkey_owners, normalize_hotkeys_config,
    parse_and_normalize_hotkey, parse_and_normalize_hotkey_for_action,
    parse_and_normalize_hotkey_with_options, HotkeyAction, HotkeyBindState, HotkeyModifiers,
    ParsedHotkey,
};
pub use ledger::{
    OriginalWindowSnapshot, RecoveryLedger, RecoveryLedgerStore, RectI32, LEDGER_SCHEMA_VERSION,
};
pub use protocol::{
    BatchMacroAction, ForegroundAction, GpuAdapterInfo, HotkeyConflictCandidate,
    HotkeyOwnerCaptureResult, HotkeyProbeResult, HwndId, IpcError, KernelCommand, KernelStats,
    ManagedWindowProfileSnapshot, OverlayConfigMutation, PatchConfigResult, RunningAppInfo,
    RuntimeStatus, WindowAction,
};
pub use rules::{normalize_exe_name, AppRuleEngine, CompiledAppRules, WindowMatchTarget};
pub use store::{atomic_write_json, resolve_data_paths, ConfigStore, DataPaths};
pub use window_state::{
    AcrylicModuleState, ClickThroughModuleState, OpacityModuleState, RememberedAppState,
    SpotlightModuleState, TopmostModuleState, WindowStateBundle, WindowStateModuleHandler,
    WindowStateModuleRegistry, DEFAULT_OPACITY_COARSE_STEP_PERCENT,
    DEFAULT_OPACITY_FINE_STEP_PERCENT, MAX_REMEMBERED_APPS, MODULE_ACRYLIC, MODULE_CLICK_THROUGH,
    MODULE_OPACITY, MODULE_PIP_CROP, MODULE_SHADER_EFFECTS, MODULE_SPOTLIGHT, MODULE_TOPMOST,
    OPACITY_COARSE_STEP_MAX, OPACITY_COARSE_STEP_MIN, OPACITY_FINE_STEP_MAX, OPACITY_FINE_STEP_MIN,
    OPACITY_MAX_PERCENT, OPACITY_MIN_PERCENT,
};

/// Returns the crate semantic version compiled into this binary.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_version_is_non_empty() {
        assert!(!crate_version().is_empty());
        assert_eq!(crate_version(), "0.1.0");
    }
}
