//! Composable, module-owned window state container (`WindowStateBundle`) and per-app memory records.
//!
//! Each window enhancement feature owns its own typed sub-model and validation/conflict rules via
//! [`WindowStateModuleHandler`]. The outer container (`WindowStateBundle`) stays completely generic
//! across live snapshots, remembered last-used states, and pinned application profiles.

use std::collections::{BTreeMap, HashSet};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{NormalizedCropRect, WindowShaderEffects};

/// Minimum allowed window opacity percentage (`3%`), preventing completely invisible windows.
pub const OPACITY_MIN_PERCENT: u8 = 3;
/// Maximum allowed window opacity percentage (`100%`).
pub const OPACITY_MAX_PERCENT: u8 = 100;

/// Minimum allowed coarse opacity step percentage (`1%`).
pub const OPACITY_COARSE_STEP_MIN: u8 = 1;
/// Maximum allowed coarse opacity step percentage (`50%`).
pub const OPACITY_COARSE_STEP_MAX: u8 = 50;
/// Default coarse opacity step percentage (`10%`).
pub const DEFAULT_OPACITY_COARSE_STEP_PERCENT: u8 = 10;

/// Minimum allowed fine opacity step percentage (`1%`).
pub const OPACITY_FINE_STEP_MIN: u8 = 1;
/// Maximum allowed fine opacity step percentage (`25%`).
pub const OPACITY_FINE_STEP_MAX: u8 = 25;
/// Default fine opacity step percentage (`2%`).
pub const DEFAULT_OPACITY_FINE_STEP_PERCENT: u8 = 2;

/// Maximum number of remembered per-app window state entries retained on disk (LRU eviction).
pub const MAX_REMEMBERED_APPS: usize = 128;

/// Built-in module key for Always-on-Top state.
pub const MODULE_TOPMOST: &str = "topmost";
/// Built-in module key for window opacity percentage state.
pub const MODULE_OPACITY: &str = "opacity";
/// Built-in module key for click-through state.
pub const MODULE_CLICK_THROUGH: &str = "clickThrough";
/// Built-in module key for composite GPU shader filter effects.
pub const MODULE_SHADER_EFFECTS: &str = "shaderEffects";
/// Built-in module key for true-acrylic frosted glass background mode.
pub const MODULE_ACRYLIC: &str = "acrylic";
/// Built-in module key for per-window focus spotlight mode.
pub const MODULE_SPOTLIGHT: &str = "spotlight";
/// Built-in module key for normalized PiP crop region.
pub const MODULE_PIP_CROP: &str = "pipCrop";

/// Typed sub-model owned by the `topmost` module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TopmostModuleState {
    pub enabled: bool,
}

/// Typed sub-model owned by the `opacity` module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OpacityModuleState {
    pub percent: u8,
}

impl Default for OpacityModuleState {
    fn default() -> Self {
        Self {
            percent: OPACITY_MAX_PERCENT,
        }
    }
}

/// Typed sub-model owned by the `clickThrough` module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ClickThroughModuleState {
    pub enabled: bool,
}

/// Typed sub-model owned by the `acrylic` module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AcrylicModuleState {
    pub enabled: bool,
}

/// Typed sub-model owned by the `spotlight` module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SpotlightModuleState {
    pub enabled: bool,
}

/// Unified, extensible container holding per-module window state payloads.
///
/// Live snapshots, remembered per-app last-used states, and pinned application profiles all share
/// this single container so a captured state can be copied, persisted, and re-applied directly
/// without duplicating fields across layers.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WindowStateBundle {
    pub modules: BTreeMap<String, Value>,
}

impl WindowStateBundle {
    /// Creates an empty bundle with no active module states.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` when no module state is stored in this bundle.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }

    /// Inserts or replaces a typed module payload by `module_id`.
    pub fn insert_typed<T: Serialize>(&mut self, module_id: impl Into<String>, value: &T) {
        if let Ok(json_val) = serde_json::to_value(value) {
            self.modules.insert(module_id.into(), json_val);
        }
    }

    /// Reads and deserializes a typed module payload if present and valid.
    #[must_use]
    pub fn get_typed<T: DeserializeOwned>(&self, module_id: &str) -> Option<T> {
        let raw = self.modules.get(module_id)?;
        serde_json::from_value(raw.clone()).ok()
    }

    /// Removes a module entry by `module_id`.
    pub fn remove(&mut self, module_id: &str) -> Option<Value> {
        self.modules.remove(module_id)
    }

    /// Returns `true` when the specified module key exists in the bundle.
    #[must_use]
    pub fn contains(&self, module_id: &str) -> bool {
        self.modules.contains_key(module_id)
    }

    /// Builds a normalized [`WindowStateBundle`] from legacy flat profile fields.
    #[must_use]
    pub fn from_legacy_fields(
        topmost: Option<bool>,
        opacity_percent: Option<u8>,
        click_through: Option<bool>,
        shader_effects: WindowShaderEffects,
        acrylic_mode: Option<bool>,
        spotlight_enabled: Option<bool>,
        pip_crop_norm: Option<NormalizedCropRect>,
    ) -> Self {
        let mut bundle = Self::new();
        if topmost == Some(true) {
            bundle.insert_typed(MODULE_TOPMOST, &TopmostModuleState { enabled: true });
        }
        if let Some(percent) = opacity_percent {
            let clamped = percent.clamp(OPACITY_MIN_PERCENT, OPACITY_MAX_PERCENT);
            if clamped < OPACITY_MAX_PERCENT {
                bundle.insert_typed(MODULE_OPACITY, &OpacityModuleState { percent: clamped });
            }
        }
        if click_through == Some(true) {
            bundle.insert_typed(
                MODULE_CLICK_THROUGH,
                &ClickThroughModuleState { enabled: true },
            );
        }
        if acrylic_mode == Some(true) {
            bundle.insert_typed(MODULE_ACRYLIC, &AcrylicModuleState { enabled: true });
        } else if shader_effects.is_any_active() {
            bundle.insert_typed(MODULE_SHADER_EFFECTS, &shader_effects);
        }
        if spotlight_enabled == Some(true) {
            bundle.insert_typed(MODULE_SPOTLIGHT, &SpotlightModuleState { enabled: true });
        }
        if let Some(mut crop) = pip_crop_norm {
            crop.clamp();
            bundle.insert_typed(MODULE_PIP_CROP, &crop);
        }
        WindowStateModuleRegistry::builtin().normalize_bundle(&bundle)
    }
}

/// Self-managed module specification injected into [`WindowStateModuleRegistry`].
pub trait WindowStateModuleHandler: Send + Sync {
    /// Stable module identifier used as key inside [`WindowStateBundle::modules`].
    fn id(&self) -> &'static str;

    /// Whether this module is safe to restore automatically on application launch by default.
    fn auto_restore_by_default(&self) -> bool {
        true
    }

    /// Module IDs that must be cleared when this module is active.
    fn conflicts_with(&self) -> &'static [&'static str] {
        &[]
    }

    /// Validates, clamps, and normalizes raw JSON payload into canonical form.
    /// Returning `None` indicates the module is at its default/inactive state and should be omitted.
    fn normalize(&self, raw: &Value) -> Option<Value>;
}

struct TopmostModuleHandler;
impl WindowStateModuleHandler for TopmostModuleHandler {
    fn id(&self) -> &'static str {
        MODULE_TOPMOST
    }

    fn normalize(&self, raw: &Value) -> Option<Value> {
        let state: TopmostModuleState = serde_json::from_value(raw.clone()).ok()?;
        state
            .enabled
            .then(|| serde_json::to_value(state).ok())
            .flatten()
    }
}

struct OpacityModuleHandler;
impl WindowStateModuleHandler for OpacityModuleHandler {
    fn id(&self) -> &'static str {
        MODULE_OPACITY
    }

    fn normalize(&self, raw: &Value) -> Option<Value> {
        let mut state: OpacityModuleState = serde_json::from_value(raw.clone()).ok()?;
        state.percent = state
            .percent
            .clamp(OPACITY_MIN_PERCENT, OPACITY_MAX_PERCENT);
        if state.percent >= OPACITY_MAX_PERCENT {
            return None;
        }
        serde_json::to_value(state).ok()
    }
}

struct ClickThroughModuleHandler;
impl WindowStateModuleHandler for ClickThroughModuleHandler {
    fn id(&self) -> &'static str {
        MODULE_CLICK_THROUGH
    }

    fn auto_restore_by_default(&self) -> bool {
        false
    }

    fn normalize(&self, raw: &Value) -> Option<Value> {
        let state: ClickThroughModuleState = serde_json::from_value(raw.clone()).ok()?;
        state
            .enabled
            .then(|| serde_json::to_value(state).ok())
            .flatten()
    }
}

struct ShaderEffectsModuleHandler;
impl WindowStateModuleHandler for ShaderEffectsModuleHandler {
    fn id(&self) -> &'static str {
        MODULE_SHADER_EFFECTS
    }

    fn normalize(&self, raw: &Value) -> Option<Value> {
        let state: WindowShaderEffects = serde_json::from_value(raw.clone()).ok()?;
        state
            .is_any_active()
            .then(|| serde_json::to_value(state).ok())
            .flatten()
    }
}

struct AcrylicModuleHandler;
impl WindowStateModuleHandler for AcrylicModuleHandler {
    fn id(&self) -> &'static str {
        MODULE_ACRYLIC
    }

    fn conflicts_with(&self) -> &'static [&'static str] {
        &[MODULE_SHADER_EFFECTS]
    }

    fn normalize(&self, raw: &Value) -> Option<Value> {
        let state: AcrylicModuleState = serde_json::from_value(raw.clone()).ok()?;
        state
            .enabled
            .then(|| serde_json::to_value(state).ok())
            .flatten()
    }
}

struct SpotlightModuleHandler;
impl WindowStateModuleHandler for SpotlightModuleHandler {
    fn id(&self) -> &'static str {
        MODULE_SPOTLIGHT
    }

    fn normalize(&self, raw: &Value) -> Option<Value> {
        let state: SpotlightModuleState = serde_json::from_value(raw.clone()).ok()?;
        state
            .enabled
            .then(|| serde_json::to_value(state).ok())
            .flatten()
    }
}

struct PipCropModuleHandler;
impl WindowStateModuleHandler for PipCropModuleHandler {
    fn id(&self) -> &'static str {
        MODULE_PIP_CROP
    }

    fn normalize(&self, raw: &Value) -> Option<Value> {
        let mut rect: NormalizedCropRect = serde_json::from_value(raw.clone()).ok()?;
        rect.clamp();
        serde_json::to_value(rect).ok()
    }
}

/// Registry holding all injected [`WindowStateModuleHandler`] instances.
pub struct WindowStateModuleRegistry {
    handlers: Vec<Box<dyn WindowStateModuleHandler>>,
}

impl WindowStateModuleRegistry {
    /// Creates an empty registry ready for custom module injection.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            handlers: Vec::new(),
        }
    }

    /// Creates a registry pre-populated with all built-in LumaPane window state modules.
    #[must_use]
    pub fn builtin() -> Self {
        let mut reg = Self::empty();
        reg.register(Box::new(TopmostModuleHandler));
        reg.register(Box::new(OpacityModuleHandler));
        reg.register(Box::new(ClickThroughModuleHandler));
        reg.register(Box::new(ShaderEffectsModuleHandler));
        reg.register(Box::new(AcrylicModuleHandler));
        reg.register(Box::new(SpotlightModuleHandler));
        reg.register(Box::new(PipCropModuleHandler));
        reg
    }

    /// Registers a module handler, replacing any existing handler with the same ID.
    pub fn register(&mut self, handler: Box<dyn WindowStateModuleHandler>) {
        let id = handler.id();
        self.handlers.retain(|existing| existing.id() != id);
        self.handlers.push(handler);
    }

    /// Normalizes a [`WindowStateBundle`] by delegating each known module to its registered handler,
    /// enforcing declared module conflicts, and preserving unknown forward-compatible modules verbatim.
    #[must_use]
    pub fn normalize_bundle(&self, input: &WindowStateBundle) -> WindowStateBundle {
        let mut normalized = WindowStateBundle::new();
        let mut handled_ids = HashSet::new();

        for handler in &self.handlers {
            let id = handler.id();
            handled_ids.insert(id);
            if let Some(raw) = input.modules.get(id) {
                if let Some(clean) = handler.normalize(raw) {
                    normalized.modules.insert(id.to_string(), clean);
                }
            }
        }

        // Preserve unknown module keys for forward compatibility across versions.
        for (key, value) in &input.modules {
            if !handled_ids.contains(key.as_str()) && !value.is_null() {
                normalized.modules.insert(key.clone(), value.clone());
            }
        }

        // Enforce module-declared mutual exclusions (e.g. acrylic clears shaderEffects).
        for handler in &self.handlers {
            if normalized.contains(handler.id()) {
                for conflict_id in handler.conflicts_with() {
                    normalized.remove(conflict_id);
                }
            }
        }

        normalized
    }

    /// Filters a bundle before automatic launch restoration according to each module's own
    /// [`WindowStateModuleHandler::auto_restore_by_default`] safety policy.
    #[must_use]
    pub fn filter_for_auto_restore(
        &self,
        input: &WindowStateBundle,
        skip_unsafe_defaults: bool,
    ) -> WindowStateBundle {
        let mut result = self.normalize_bundle(input);
        if skip_unsafe_defaults {
            for handler in &self.handlers {
                if !handler.auto_restore_by_default() {
                    result.remove(handler.id());
                }
            }
        }
        result
    }
}

/// Automatically remembered last-used window state record for an application executable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RememberedAppState {
    pub exe_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub auto_apply_on_launch: bool,
    pub updated_at_ms: u64,
    pub state: WindowStateBundle,
}

impl Default for RememberedAppState {
    fn default() -> Self {
        Self {
            exe_name: String::new(),
            display_name: None,
            auto_apply_on_launch: true,
            updated_at_ms: 0,
            state: WindowStateBundle::new(),
        }
    }
}
