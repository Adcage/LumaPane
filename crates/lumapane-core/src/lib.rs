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

pub use config::{
    parse_hex_rgb, AnchorDockPreference, AnchorMouseAction, AnchorTitleDisplayMode, AnchorsConfig,
    AppConfig, AppRulesConfig, ConfigPatch, FiltersConfig, GeneralConfig, HotkeysConfig,
    HoverToolbarConfig, NormalizedCropRect, OpacityConfig, PipConfig, RuleFilterMode,
    SavedAppProfile, ToolbarButtonId, ToolbarButtonItem, ToolbarTheme, ToolbarTriggerMode,
    TopmostConfig, CURRENT_SCHEMA_VERSION,
};
pub use error::{CoreError, CoreResult};
pub use hotkey::{
    analyze_hotkeys_config, normalize_hotkeys_config, parse_and_normalize_hotkey, HotkeyAction,
    HotkeyBindState, HotkeyModifiers, ParsedHotkey,
};
pub use ledger::{
    OriginalWindowSnapshot, RecoveryLedger, RecoveryLedgerStore, RectI32, LEDGER_SCHEMA_VERSION,
};
pub use protocol::{
    BatchMacroAction, ForegroundAction, GpuAdapterInfo, HwndId, IpcError, KernelCommand,
    KernelStats, PatchConfigResult, RunningAppInfo, RuntimeStatus, WindowAction,
};
pub use rules::{normalize_exe_name, AppRuleEngine, CompiledAppRules, WindowMatchTarget};
pub use store::{atomic_write_json, resolve_data_paths, ConfigStore, DataPaths};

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
