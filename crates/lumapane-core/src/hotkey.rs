//! Global hotkey parsing, canonical normalization, and internal conflict analysis.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::config::{HotkeysConfig, WheelAdjustTarget, WheelPrecision};
use crate::error::{CoreError, CoreResult};

/// Enumeration of all configurable global hotkey actions matching [`HotkeysConfig`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HotkeyAction {
    ToggleTopmost,
    ToggleOpacity,
    OpacityCoarseUp,
    OpacityCoarseDown,
    OpacityFineUp,
    OpacityFineDown,
    OpacityReset,
    ToggleClickThrough,
    TogglePip,
    TogglePipInteract,
    StartPipCrop,
    ToggleDark,
    #[serde(alias = "toggleGlass")]
    TogglePaper,
    ToggleMonochrome,
    ToggleDimmer,
    ToggleAcrylic,
    ToggleSpotlight,
    ToggleDesktopSpotlight,
    TriggerSpotlightPulse,
    ToggleAutoDimInactive,
    ToggleAnchor,
    ApplyRememberedState,
    WheelOpacityCoarse,
    WheelOpacityFine,
    WheelSpotlightSizeCoarse,
    WheelSpotlightSizeFine,
    WheelSpotlightDimCoarse,
    WheelSpotlightDimFine,
    WheelPaperWarmthCoarse,
    WheelPaperWarmthFine,
    WheelDimmerLevelCoarse,
    WheelDimmerLevelFine,
    WheelAcrylicOpacityCoarse,
    WheelAcrylicOpacityFine,
    BatchShrinkAll,
    BatchMinimizeAllPip,
    BatchExitAllPip,
    BatchUntopAll,
    BatchToggleAnchors,
}

impl HotkeyAction {
    /// Complete ordered list of all configurable hotkey actions.
    pub const ALL: [Self; 39] = [
        Self::ToggleTopmost,
        Self::ToggleOpacity,
        Self::OpacityCoarseUp,
        Self::OpacityCoarseDown,
        Self::OpacityFineUp,
        Self::OpacityFineDown,
        Self::OpacityReset,
        Self::ToggleClickThrough,
        Self::TogglePip,
        Self::TogglePipInteract,
        Self::StartPipCrop,
        Self::ToggleDark,
        Self::TogglePaper,
        Self::ToggleMonochrome,
        Self::ToggleDimmer,
        Self::ToggleAcrylic,
        Self::ToggleSpotlight,
        Self::ToggleDesktopSpotlight,
        Self::TriggerSpotlightPulse,
        Self::ToggleAutoDimInactive,
        Self::ToggleAnchor,
        Self::ApplyRememberedState,
        Self::WheelOpacityCoarse,
        Self::WheelOpacityFine,
        Self::WheelSpotlightSizeCoarse,
        Self::WheelSpotlightSizeFine,
        Self::WheelSpotlightDimCoarse,
        Self::WheelSpotlightDimFine,
        Self::WheelPaperWarmthCoarse,
        Self::WheelPaperWarmthFine,
        Self::WheelDimmerLevelCoarse,
        Self::WheelDimmerLevelFine,
        Self::WheelAcrylicOpacityCoarse,
        Self::WheelAcrylicOpacityFine,
        Self::BatchShrinkAll,
        Self::BatchMinimizeAllPip,
        Self::BatchExitAllPip,
        Self::BatchUntopAll,
        Self::BatchToggleAnchors,
    ];

    /// Returns `(target, precision)` when this action activates a wheel adjustment session.
    #[must_use]
    pub const fn wheel_adjust_spec(self) -> Option<(WheelAdjustTarget, WheelPrecision)> {
        match self {
            Self::WheelOpacityCoarse => Some((WheelAdjustTarget::Opacity, WheelPrecision::Coarse)),
            Self::WheelOpacityFine => Some((WheelAdjustTarget::Opacity, WheelPrecision::Fine)),
            Self::WheelSpotlightSizeCoarse => {
                Some((WheelAdjustTarget::SpotlightSize, WheelPrecision::Coarse))
            }
            Self::WheelSpotlightSizeFine => {
                Some((WheelAdjustTarget::SpotlightSize, WheelPrecision::Fine))
            }
            Self::WheelSpotlightDimCoarse => {
                Some((WheelAdjustTarget::SpotlightDim, WheelPrecision::Coarse))
            }
            Self::WheelSpotlightDimFine => {
                Some((WheelAdjustTarget::SpotlightDim, WheelPrecision::Fine))
            }
            Self::WheelPaperWarmthCoarse => {
                Some((WheelAdjustTarget::PaperWarmth, WheelPrecision::Coarse))
            }
            Self::WheelPaperWarmthFine => {
                Some((WheelAdjustTarget::PaperWarmth, WheelPrecision::Fine))
            }
            Self::WheelDimmerLevelCoarse => {
                Some((WheelAdjustTarget::DimmerLevel, WheelPrecision::Coarse))
            }
            Self::WheelDimmerLevelFine => {
                Some((WheelAdjustTarget::DimmerLevel, WheelPrecision::Fine))
            }
            Self::WheelAcrylicOpacityCoarse => {
                Some((WheelAdjustTarget::AcrylicOpacity, WheelPrecision::Coarse))
            }
            Self::WheelAcrylicOpacityFine => {
                Some((WheelAdjustTarget::AcrylicOpacity, WheelPrecision::Fine))
            }
            _ => None,
        }
    }

    /// Returns `true` when this action permits modifier-only bindings (such as `Alt+Shift` or
    /// `Ctrl+Alt`) for mouse-wheel continuous adjustment.
    #[must_use]
    pub const fn allows_modifier_only(self) -> bool {
        self.wheel_adjust_spec().is_some()
    }

    /// Reads the raw hotkey string bound to this action in [`HotkeysConfig`].
    #[must_use]
    pub fn get_from_config(self, cfg: &HotkeysConfig) -> &str {
        match self {
            Self::ToggleTopmost => &cfg.toggle_topmost,
            Self::ToggleOpacity => &cfg.toggle_opacity,
            Self::OpacityCoarseUp => &cfg.opacity_coarse_up,
            Self::OpacityCoarseDown => &cfg.opacity_coarse_down,
            Self::OpacityFineUp => &cfg.opacity_fine_up,
            Self::OpacityFineDown => &cfg.opacity_fine_down,
            Self::OpacityReset => &cfg.opacity_reset,
            Self::ToggleClickThrough => &cfg.toggle_click_through,
            Self::TogglePip => &cfg.toggle_pip,
            Self::TogglePipInteract => &cfg.toggle_pip_interact,
            Self::StartPipCrop => &cfg.start_pip_crop,
            Self::ToggleDark => &cfg.toggle_dark,
            Self::TogglePaper => &cfg.toggle_paper,
            Self::ToggleMonochrome => &cfg.toggle_monochrome,
            Self::ToggleDimmer => &cfg.toggle_dimmer,
            Self::ToggleAcrylic => &cfg.toggle_acrylic,
            Self::ToggleSpotlight => &cfg.toggle_spotlight,
            Self::ToggleDesktopSpotlight => &cfg.toggle_desktop_spotlight,
            Self::TriggerSpotlightPulse => &cfg.trigger_spotlight_pulse,
            Self::ToggleAutoDimInactive => &cfg.toggle_auto_dim_inactive,
            Self::ToggleAnchor => &cfg.toggle_anchor,
            Self::ApplyRememberedState => &cfg.apply_remembered_state,
            Self::WheelOpacityCoarse => &cfg.wheel_opacity_coarse,
            Self::WheelOpacityFine => &cfg.wheel_opacity_fine,
            Self::WheelSpotlightSizeCoarse => &cfg.wheel_spotlight_size_coarse,
            Self::WheelSpotlightSizeFine => &cfg.wheel_spotlight_size_fine,
            Self::WheelSpotlightDimCoarse => &cfg.wheel_spotlight_dim_coarse,
            Self::WheelSpotlightDimFine => &cfg.wheel_spotlight_dim_fine,
            Self::WheelPaperWarmthCoarse => &cfg.wheel_paper_warmth_coarse,
            Self::WheelPaperWarmthFine => &cfg.wheel_paper_warmth_fine,
            Self::WheelDimmerLevelCoarse => &cfg.wheel_dimmer_level_coarse,
            Self::WheelDimmerLevelFine => &cfg.wheel_dimmer_level_fine,
            Self::WheelAcrylicOpacityCoarse => &cfg.wheel_acrylic_opacity_coarse,
            Self::WheelAcrylicOpacityFine => &cfg.wheel_acrylic_opacity_fine,
            Self::BatchShrinkAll => &cfg.batch_shrink_all,
            Self::BatchMinimizeAllPip => &cfg.batch_minimize_all_pip,
            Self::BatchExitAllPip => &cfg.batch_exit_all_pip,
            Self::BatchUntopAll => &cfg.batch_untop_all,
            Self::BatchToggleAnchors => &cfg.batch_toggle_anchors,
        }
    }

    /// Writes a hotkey string into the corresponding field of [`HotkeysConfig`].
    pub fn set_in_config(self, cfg: &mut HotkeysConfig, value: String) {
        match self {
            Self::ToggleTopmost => cfg.toggle_topmost = value,
            Self::ToggleOpacity => cfg.toggle_opacity = value,
            Self::OpacityCoarseUp => cfg.opacity_coarse_up = value,
            Self::OpacityCoarseDown => cfg.opacity_coarse_down = value,
            Self::OpacityFineUp => cfg.opacity_fine_up = value,
            Self::OpacityFineDown => cfg.opacity_fine_down = value,
            Self::OpacityReset => cfg.opacity_reset = value,
            Self::ToggleClickThrough => cfg.toggle_click_through = value,
            Self::TogglePip => cfg.toggle_pip = value,
            Self::TogglePipInteract => cfg.toggle_pip_interact = value,
            Self::StartPipCrop => cfg.start_pip_crop = value,
            Self::ToggleDark => cfg.toggle_dark = value,
            Self::TogglePaper => cfg.toggle_paper = value,
            Self::ToggleMonochrome => cfg.toggle_monochrome = value,
            Self::ToggleDimmer => cfg.toggle_dimmer = value,
            Self::ToggleAcrylic => cfg.toggle_acrylic = value,
            Self::ToggleSpotlight => cfg.toggle_spotlight = value,
            Self::ToggleDesktopSpotlight => cfg.toggle_desktop_spotlight = value,
            Self::TriggerSpotlightPulse => cfg.trigger_spotlight_pulse = value,
            Self::ToggleAutoDimInactive => cfg.toggle_auto_dim_inactive = value,
            Self::ToggleAnchor => cfg.toggle_anchor = value,
            Self::ApplyRememberedState => cfg.apply_remembered_state = value,
            Self::WheelOpacityCoarse => cfg.wheel_opacity_coarse = value,
            Self::WheelOpacityFine => cfg.wheel_opacity_fine = value,
            Self::WheelSpotlightSizeCoarse => cfg.wheel_spotlight_size_coarse = value,
            Self::WheelSpotlightSizeFine => cfg.wheel_spotlight_size_fine = value,
            Self::WheelSpotlightDimCoarse => cfg.wheel_spotlight_dim_coarse = value,
            Self::WheelSpotlightDimFine => cfg.wheel_spotlight_dim_fine = value,
            Self::WheelPaperWarmthCoarse => cfg.wheel_paper_warmth_coarse = value,
            Self::WheelPaperWarmthFine => cfg.wheel_paper_warmth_fine = value,
            Self::WheelDimmerLevelCoarse => cfg.wheel_dimmer_level_coarse = value,
            Self::WheelDimmerLevelFine => cfg.wheel_dimmer_level_fine = value,
            Self::WheelAcrylicOpacityCoarse => cfg.wheel_acrylic_opacity_coarse = value,
            Self::WheelAcrylicOpacityFine => cfg.wheel_acrylic_opacity_fine = value,
            Self::BatchShrinkAll => cfg.batch_shrink_all = value,
            Self::BatchMinimizeAllPip => cfg.batch_minimize_all_pip = value,
            Self::BatchExitAllPip => cfg.batch_exit_all_pip = value,
            Self::BatchUntopAll => cfg.batch_untop_all = value,
            Self::BatchToggleAnchors => cfg.batch_toggle_anchors = value,
        }
    }

    /// Returns the camelCase configuration field path for error reporting.
    #[must_use]
    pub const fn config_field(self) -> &'static str {
        match self {
            Self::ToggleTopmost => "hotkeys.toggleTopmost",
            Self::ToggleOpacity => "hotkeys.toggleOpacity",
            Self::OpacityCoarseUp => "hotkeys.opacityCoarseUp",
            Self::OpacityCoarseDown => "hotkeys.opacityCoarseDown",
            Self::OpacityFineUp => "hotkeys.opacityFineUp",
            Self::OpacityFineDown => "hotkeys.opacityFineDown",
            Self::OpacityReset => "hotkeys.opacityReset",
            Self::ToggleClickThrough => "hotkeys.toggleClickThrough",
            Self::TogglePip => "hotkeys.togglePip",
            Self::TogglePipInteract => "hotkeys.togglePipInteract",
            Self::StartPipCrop => "hotkeys.startPipCrop",
            Self::ToggleDark => "hotkeys.toggleDark",
            Self::TogglePaper => "hotkeys.togglePaper",
            Self::ToggleMonochrome => "hotkeys.toggleMonochrome",
            Self::ToggleDimmer => "hotkeys.toggleDimmer",
            Self::ToggleAcrylic => "hotkeys.toggleAcrylic",
            Self::ToggleSpotlight => "hotkeys.toggleSpotlight",
            Self::ToggleDesktopSpotlight => "hotkeys.toggleDesktopSpotlight",
            Self::TriggerSpotlightPulse => "hotkeys.triggerSpotlightPulse",
            Self::ToggleAutoDimInactive => "hotkeys.toggleAutoDimInactive",
            Self::ToggleAnchor => "hotkeys.toggleAnchor",
            Self::ApplyRememberedState => "hotkeys.applyRememberedState",
            Self::WheelOpacityCoarse => "hotkeys.wheelOpacityCoarse",
            Self::WheelOpacityFine => "hotkeys.wheelOpacityFine",
            Self::WheelSpotlightSizeCoarse => "hotkeys.wheelSpotlightSizeCoarse",
            Self::WheelSpotlightSizeFine => "hotkeys.wheelSpotlightSizeFine",
            Self::WheelSpotlightDimCoarse => "hotkeys.wheelSpotlightDimCoarse",
            Self::WheelSpotlightDimFine => "hotkeys.wheelSpotlightDimFine",
            Self::WheelPaperWarmthCoarse => "hotkeys.wheelPaperWarmthCoarse",
            Self::WheelPaperWarmthFine => "hotkeys.wheelPaperWarmthFine",
            Self::WheelDimmerLevelCoarse => "hotkeys.wheelDimmerLevelCoarse",
            Self::WheelDimmerLevelFine => "hotkeys.wheelDimmerLevelFine",
            Self::WheelAcrylicOpacityCoarse => "hotkeys.wheelAcrylicOpacityCoarse",
            Self::WheelAcrylicOpacityFine => "hotkeys.wheelAcrylicOpacityFine",
            Self::BatchShrinkAll => "hotkeys.batchShrinkAll",
            Self::BatchMinimizeAllPip => "hotkeys.batchMinimizeAllPip",
            Self::BatchExitAllPip => "hotkeys.batchExitAllPip",
            Self::BatchUntopAll => "hotkeys.batchUntopAll",
            Self::BatchToggleAnchors => "hotkeys.batchToggleAnchors",
        }
    }

    /// Returns a user-facing Chinese label for this hotkey action.
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::ToggleTopmost => "切换窗口置顶",
            Self::ToggleOpacity => "切换预设透明度",
            Self::OpacityCoarseUp => "提高不透明度（粗调）",
            Self::OpacityCoarseDown => "降低不透明度（粗调）",
            Self::OpacityFineUp => "提高不透明度（细调）",
            Self::OpacityFineDown => "降低不透明度（细调）",
            Self::OpacityReset => "恢复 100% 清晰",
            Self::ToggleClickThrough => "切换点击穿透",
            Self::TogglePip => "切换画中画",
            Self::TogglePipInteract => "切换画中画交互模式",
            Self::StartPipCrop => "启动画中画区域裁剪",
            Self::ToggleDark => "切换智能暗黑",
            Self::TogglePaper => "切换护眼纸感阅读",
            Self::ToggleMonochrome => "切换墨水屏灰度",
            Self::ToggleDimmer => "切换单窗降亮度",
            Self::ToggleAcrylic => "切换半透磨砂背景",
            Self::ToggleSpotlight => "切换单窗聚光灯",
            Self::ToggleDesktopSpotlight => "切换全局桌面聚光灯",
            Self::TriggerSpotlightPulse => "触发聚光灯脉冲定位",
            Self::ToggleAutoDimInactive => "切换自动压暗非活动窗",
            Self::ToggleAnchor => "切换窗口悬浮锚点",
            Self::ApplyRememberedState => "恢复此应用上次配置",
            Self::WheelOpacityCoarse => "滚轮调节透明度（粗调）",
            Self::WheelOpacityFine => "滚轮调节透明度（细调）",
            Self::WheelSpotlightSizeCoarse => "滚轮调节聚光灯大小（粗调）",
            Self::WheelSpotlightSizeFine => "滚轮调节聚光灯大小（细调）",
            Self::WheelSpotlightDimCoarse => "滚轮调节聚光灯压暗（粗调）",
            Self::WheelSpotlightDimFine => "滚轮调节聚光灯压暗（细调）",
            Self::WheelPaperWarmthCoarse => "滚轮调节纸感暖度（粗调）",
            Self::WheelPaperWarmthFine => "滚轮调节纸感暖度（细调）",
            Self::WheelDimmerLevelCoarse => "滚轮调节单窗降亮（粗调）",
            Self::WheelDimmerLevelFine => "滚轮调节单窗降亮（细调）",
            Self::WheelAcrylicOpacityCoarse => "滚轮调节磨砂透明（粗调）",
            Self::WheelAcrylicOpacityFine => "滚轮调节磨砂透明（细调）",
            Self::BatchShrinkAll => "一键收缩全部窗口",
            Self::BatchMinimizeAllPip => "一键最小化全部画中画",
            Self::BatchExitAllPip => "一键退出全部画中画",
            Self::BatchUntopAll => "一键解除全部置顶",
            Self::BatchToggleAnchors => "一键显隐全部悬浮锚点",
        }
    }
}

/// Modifier key flags extracted from a parsed hotkey expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyModifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

impl HotkeyModifiers {
    /// Returns `true` when no modifier keys are active.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        !self.ctrl && !self.alt && !self.shift && !self.win
    }
}

/// Canonicalized representation of a validated global hotkey binding.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedHotkey {
    pub modifiers: HotkeyModifiers,
    pub key: String,
    pub canonical: String,
}

impl ParsedHotkey {
    /// Returns `true` when this binding consists solely of modifier keys without a primary key.
    #[must_use]
    pub fn is_modifier_only(&self) -> bool {
        self.key.is_empty() && !self.modifiers.is_empty()
    }
}

/// Runtime or static analysis status of a single hotkey action slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum HotkeyBindState {
    Bound {
        canonical: String,
    },
    Disabled,
    InternalConflict {
        canonical: String,
        #[serde(rename = "conflictsWith")]
        conflicts_with: Vec<HotkeyAction>,
        message: String,
    },
    SystemConflict {
        canonical: String,
        message: String,
    },
    Invalid {
        raw: String,
        message: String,
    },
}

/// Parses and normalizes a raw hotkey combination string into canonical `Ctrl+Alt+Shift+Win+<Key>` form.
///
/// An empty or whitespace-only string represents a disabled binding and returns `Ok(None)`.
pub fn parse_and_normalize_hotkey(raw: &str) -> CoreResult<Option<ParsedHotkey>> {
    parse_and_normalize_hotkey_with_options(raw, false)
}

/// Parses and normalizes a raw hotkey combination string according to the rules of `action`.
///
/// Wheel-adjust actions permit pure modifier-only bindings (e.g. `Alt+Shift`, `Ctrl+Alt`, `Alt`),
/// while standard toggle/macro actions require a non-modifier primary key.
pub fn parse_and_normalize_hotkey_for_action(
    action: HotkeyAction,
    raw: &str,
) -> CoreResult<Option<ParsedHotkey>> {
    parse_and_normalize_hotkey_with_options(raw, action.allows_modifier_only())
}

/// Parses and normalizes a raw hotkey combination string, optionally permitting pure modifier-only
/// chords (`allow_modifier_only = true`).
pub fn parse_and_normalize_hotkey_with_options(
    raw: &str,
    allow_modifier_only: bool,
) -> CoreResult<Option<ParsedHotkey>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    let tokens = split_hotkey_tokens(trimmed)?;
    let mut modifiers = HotkeyModifiers::default();
    let mut primary_key: Option<String> = None;

    for token in tokens {
        let lower = token.to_ascii_lowercase();
        match lower.as_str() {
            "ctrl" | "control" => {
                if modifiers.ctrl {
                    return Err(hotkey_validation_error(format!(
                        "快捷键 \"{trimmed}\" 包含重复的 Ctrl 修饰键"
                    )));
                }
                modifiers.ctrl = true;
            }
            "alt" | "menu" => {
                if modifiers.alt {
                    return Err(hotkey_validation_error(format!(
                        "快捷键 \"{trimmed}\" 包含重复的 Alt 修饰键"
                    )));
                }
                modifiers.alt = true;
            }
            "shift" => {
                if modifiers.shift {
                    return Err(hotkey_validation_error(format!(
                        "快捷键 \"{trimmed}\" 包含重复的 Shift 修饰键"
                    )));
                }
                modifiers.shift = true;
            }
            "win" | "super" | "meta" | "cmd" | "command" => {
                if modifiers.win {
                    return Err(hotkey_validation_error(format!(
                        "快捷键 \"{trimmed}\" 包含重复的 Win 修饰键"
                    )));
                }
                modifiers.win = true;
            }
            _ => {
                let normalized = normalize_primary_key(&token).ok_or_else(|| {
                    hotkey_validation_error(format!(
                        "快捷键 \"{trimmed}\" 包含不支持的按键 \"{token}\""
                    ))
                })?;
                if primary_key.is_some() {
                    return Err(hotkey_validation_error(format!(
                        "快捷键 \"{trimmed}\" 不能同时包含多个主键"
                    )));
                }
                primary_key = Some(normalized);
            }
        }
    }

    let key = match primary_key {
        Some(k) => k,
        None if allow_modifier_only && !modifiers.is_empty() => String::new(),
        None => {
            return Err(hotkey_validation_error(format!(
                "快捷键 \"{trimmed}\" 缺少主键，仅包含修饰键"
            )));
        }
    };

    if !key.is_empty() && modifiers.is_empty() && !is_function_key(&key) {
        return Err(hotkey_validation_error(format!(
            "快捷键 \"{trimmed}\" 必须至少包含一个修饰键（Ctrl/Alt/Shift/Win），或使用 F1–F24 功能键，避免拦截正常输入"
        )));
    }

    let canonical = format_canonical(modifiers, &key);
    Ok(Some(ParsedHotkey {
        modifiers,
        key,
        canonical,
    }))
}

/// Analyzes all hotkey slots in [`HotkeysConfig`], reporting bound, disabled, invalid,
/// and internal duplicate conflict states.
#[must_use]
pub fn analyze_hotkeys_config(cfg: &HotkeysConfig) -> BTreeMap<HotkeyAction, HotkeyBindState> {
    let mut parsed_entries: Vec<(HotkeyAction, ParsedHotkey)> = Vec::new();
    let mut canonical_groups: BTreeMap<String, Vec<HotkeyAction>> = BTreeMap::new();
    let mut result: BTreeMap<HotkeyAction, HotkeyBindState> = BTreeMap::new();

    for action in HotkeyAction::ALL {
        let raw = action.get_from_config(cfg);
        match parse_and_normalize_hotkey_for_action(action, raw) {
            Ok(None) => {
                result.insert(action, HotkeyBindState::Disabled);
            }
            Ok(Some(parsed)) => {
                canonical_groups
                    .entry(parsed.canonical.clone())
                    .or_default()
                    .push(action);
                parsed_entries.push((action, parsed));
            }
            Err(err) => {
                result.insert(
                    action,
                    HotkeyBindState::Invalid {
                        raw: raw.to_string(),
                        message: err.to_string(),
                    },
                );
            }
        }
    }

    for (action, parsed) in parsed_entries {
        let group = &canonical_groups[&parsed.canonical];
        if group.len() > 1 {
            let conflicts_with: Vec<HotkeyAction> = group
                .iter()
                .copied()
                .filter(|other| *other != action)
                .collect();
            let other_labels: Vec<&str> = conflicts_with
                .iter()
                .map(|other| other.label_zh())
                .collect();
            let message = format!(
                "快捷键 {} 与「{}」冲突",
                parsed.canonical,
                other_labels.join("、")
            );
            result.insert(
                action,
                HotkeyBindState::InternalConflict {
                    canonical: parsed.canonical,
                    conflicts_with,
                    message,
                },
            );
        } else {
            result.insert(
                action,
                HotkeyBindState::Bound {
                    canonical: parsed.canonical,
                },
            );
        }
    }

    result
}

/// Validates syntax and normalizes all hotkey strings in [`HotkeysConfig`] in place.
///
/// Empty/whitespace strings are normalized to `""` (disabled). Internal duplicates are permitted
/// here and surfaced via [`analyze_hotkeys_config`].
pub fn normalize_hotkeys_config(cfg: &mut HotkeysConfig) -> CoreResult<()> {
    let mut normalized_values: Vec<(HotkeyAction, String)> =
        Vec::with_capacity(HotkeyAction::ALL.len());

    for action in HotkeyAction::ALL {
        let raw = action.get_from_config(cfg);
        match parse_and_normalize_hotkey_for_action(action, raw) {
            Ok(None) => normalized_values.push((action, String::new())),
            Ok(Some(parsed)) => normalized_values.push((action, parsed.canonical)),
            Err(CoreError::Validation { message, .. }) => {
                return Err(CoreError::Validation {
                    field: action.config_field(),
                    message,
                });
            }
            Err(other) => return Err(other),
        }
    }

    for (action, value) in normalized_values {
        action.set_in_config(cfg, value);
    }

    Ok(())
}

fn split_hotkey_tokens(trimmed: &str) -> CoreResult<Vec<String>> {
    if trimmed == "+" {
        return Ok(vec!["Plus".to_string()]);
    }

    if let Some(without_last) = trimmed.strip_suffix('+') {
        let before_last = without_last.trim_end();
        if let Some(prefix) = before_last.strip_suffix('+') {
            if prefix.trim().is_empty() {
                return Err(hotkey_validation_error(format!(
                    "快捷键 \"{trimmed}\" 格式无效，存在多余的 '+' 分隔符"
                )));
            }
            let mut tokens = split_plain_segments(prefix, trimmed)?;
            tokens.push("Plus".to_string());
            return Ok(tokens);
        }
        return Err(hotkey_validation_error(format!(
            "快捷键 \"{trimmed}\" 格式无效，不能以 '+' 结尾"
        )));
    }

    split_plain_segments(trimmed, trimmed)
}

fn split_plain_segments(input: &str, original: &str) -> CoreResult<Vec<String>> {
    let mut tokens = Vec::new();
    for part in input.split('+') {
        let seg = part.trim();
        if seg.is_empty() {
            return Err(hotkey_validation_error(format!(
                "快捷键 \"{original}\" 格式无效，存在空的按键片段"
            )));
        }
        tokens.push(seg.to_string());
    }
    Ok(tokens)
}

fn normalize_primary_key(token: &str) -> Option<String> {
    let bytes = token.as_bytes();
    if bytes.len() == 1 {
        let ch = bytes[0] as char;
        if ch.is_ascii_alphabetic() {
            return Some(ch.to_ascii_uppercase().to_string());
        }
        if ch.is_ascii_digit() {
            return Some(ch.to_string());
        }
    }

    let lower = token.to_ascii_lowercase();

    // F1..=F24 (reject leading zeros such as F01 or out-of-range F0/F25)
    if let Some(num_str) = lower.strip_prefix('f') {
        if !num_str.is_empty()
            && !num_str.starts_with('0')
            && num_str.bytes().all(|b| b.is_ascii_digit())
        {
            if let Ok(num) = num_str.parse::<u8>() {
                if (1..=24).contains(&num) {
                    return Some(format!("F{num}"));
                }
            }
        }
    }

    let canonical = match lower.as_str() {
        "space" | "spacebar" => "Space",
        "tab" => "Tab",
        "enter" | "return" => "Enter",
        "escape" | "esc" => "Escape",
        "backspace" | "bksp" => "Backspace",
        "insert" | "ins" => "Insert",
        "delete" | "del" => "Delete",
        "home" => "Home",
        "end" => "End",
        "pageup" | "pgup" => "PageUp",
        "pagedown" | "pgdn" => "PageDown",
        "up" | "arrowup" => "Up",
        "down" | "arrowdown" => "Down",
        "left" | "arrowleft" => "Left",
        "right" | "arrowright" => "Right",
        "minus" | "-" => "Minus",
        "equal" | "equals" | "=" => "Equal",
        "plus" | "+" => "Plus",
        "bracketleft" | "[" => "BracketLeft",
        "bracketright" | "]" => "BracketRight",
        "backslash" | "\\" => "Backslash",
        "semicolon" | ";" => "Semicolon",
        "quote" | "'" => "Quote",
        "backquote" | "`" => "Backquote",
        "comma" | "," => "Comma",
        "period" | "." => "Period",
        "slash" | "/" => "Slash",
        _ => return None,
    };

    Some(canonical.to_string())
}

fn is_function_key(canonical_key: &str) -> bool {
    if let Some(num_str) = canonical_key.strip_prefix('F') {
        if let Ok(num) = num_str.parse::<u8>() {
            return (1..=24).contains(&num);
        }
    }
    false
}

fn format_canonical(modifiers: HotkeyModifiers, key: &str) -> String {
    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if modifiers.ctrl {
        parts.push("Ctrl");
    }
    if modifiers.alt {
        parts.push("Alt");
    }
    if modifiers.shift {
        parts.push("Shift");
    }
    if modifiers.win {
        parts.push("Win");
    }
    if !key.is_empty() {
        parts.push(key);
    }
    parts.join("+")
}

fn hotkey_validation_error(message: String) -> CoreError {
    CoreError::Validation {
        field: "hotkeys",
        message,
    }
}

struct KnownHotkeyFingerprint {
    canonical_upper: &'static str,
    exe_names_lower: &'static [&'static str],
    display_name: &'static str,
    display_name_en: &'static str,
    guidance: &'static str,
    guidance_en: &'static str,
    is_system_reserved: bool,
}

const KNOWN_HOTKEY_FINGERPRINTS: &[KnownHotkeyFingerprint] = &[
    // Messaging & screenshot suites
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+A",
        exe_names_lower: &["wechat.exe", "weixin.exe", "wechatappex.exe"],
        display_name: "微信",
        display_name_en: "WeChat",
        guidance: "默认「截取屏幕」快捷键；可在 微信 → 设置 → 快捷键 中修改或关闭",
        guidance_en: "Default screenshot hotkey; change in WeChat → Settings → Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "CTRL+ALT+W",
        exe_names_lower: &["wechat.exe", "weixin.exe"],
        display_name: "微信",
        display_name_en: "WeChat",
        guidance: "默认「打开微信」快捷键；可在 微信 → 设置 → 快捷键 中修改",
        guidance_en: "Default show-window hotkey; change in WeChat → Settings → Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "CTRL+ALT+A",
        exe_names_lower: &["qq.exe", "qqnt.exe"],
        display_name: "QQ",
        display_name_en: "QQ",
        guidance: "默认「QQ 截图」快捷键；可在 QQ → 设置 → 热键 中修改或取消",
        guidance_en: "Default screenshot hotkey; change in QQ → Settings → Hotkeys",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "CTRL+ALT+Z",
        exe_names_lower: &["qq.exe", "qqnt.exe"],
        display_name: "QQ",
        display_name_en: "QQ",
        guidance: "默认「提取消息」快捷键；可在 QQ → 设置 → 热键 中修改或取消",
        guidance_en: "Default retrieve-message hotkey; change in QQ → Settings → Hotkeys",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+A",
        exe_names_lower: &["wxwork.exe"],
        display_name: "企业微信",
        display_name_en: "WeCom",
        guidance: "默认截图快捷键；可在 企业微信 → 设置 → 快捷键 中修改",
        guidance_en: "Default screenshot hotkey; change in WeCom → Settings → Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "CTRL+SHIFT+A",
        exe_names_lower: &["wxwork.exe"],
        display_name: "企业微信",
        display_name_en: "WeCom",
        guidance: "默认截图快捷键；可在 企业微信 → 设置 → 快捷键 中修改",
        guidance_en: "Default screenshot hotkey; change in WeCom → Settings → Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "CTRL+SHIFT+A",
        exe_names_lower: &["dingtalk.exe"],
        display_name: "钉钉",
        display_name_en: "DingTalk",
        guidance: "默认截图快捷键；可在 钉钉 → 设置 → 快捷键 中修改",
        guidance_en: "Default screenshot hotkey; change in DingTalk → Settings → Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+A",
        exe_names_lower: &["dingtalk.exe"],
        display_name: "钉钉",
        display_name_en: "DingTalk",
        guidance: "默认截图快捷键；可在 钉钉 → 设置 → 快捷键 中修改",
        guidance_en: "Default screenshot hotkey; change in DingTalk → Settings → Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "CTRL+SHIFT+A",
        exe_names_lower: &["feishu.exe", "lark.exe"],
        display_name: "飞书",
        display_name_en: "Feishu / Lark",
        guidance: "默认截图快捷键；可在 飞书 → 设置 → 快捷键 中修改",
        guidance_en: "Default screenshot hotkey; change in Feishu/Lark → Settings → Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+A",
        exe_names_lower: &["feishu.exe", "lark.exe"],
        display_name: "飞书",
        display_name_en: "Feishu / Lark",
        guidance: "常见截图快捷键；可在 飞书 → 设置 → 快捷键 中检查",
        guidance_en: "Common screenshot shortcut; inspect in Feishu/Lark → Settings → Shortcuts",
        is_system_reserved: false,
    },
    // GPU overlays & capture tools
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+Z",
        exe_names_lower: &[
            "nvidia overlay.exe",
            "nvidia share.exe",
            "nvidia app.exe",
            "nvcontainer.exe",
        ],
        display_name: "NVIDIA App / GeForce Experience",
        display_name_en: "NVIDIA App / GeForce Experience",
        guidance: "默认游戏内浮层快捷键；按 Alt+Z 打开浮层 → 设置 → 快捷键 修改或关闭",
        guidance_en: "Default in-game overlay shortcut; open overlay (Alt+Z) → Settings → Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+R",
        exe_names_lower: &[
            "nvidia overlay.exe",
            "nvidia share.exe",
            "nvidia app.exe",
            "nvcontainer.exe",
        ],
        display_name: "NVIDIA App / GeForce Experience",
        display_name_en: "NVIDIA App / GeForce Experience",
        guidance: "默认性能统计浮层快捷键；可在 NVIDIA 浮层 → 设置 → 快捷键 中修改",
        guidance_en: "Default performance overlay shortcut; change in NVIDIA overlay → Settings → Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+F1",
        exe_names_lower: &["nvidia overlay.exe", "nvidia share.exe", "nvcontainer.exe"],
        display_name: "NVIDIA App / GeForce Experience",
        display_name_en: "NVIDIA App / GeForce Experience",
        guidance: "默认截屏快捷键；可在 NVIDIA 浮层 → 设置 → 快捷键 中修改",
        guidance_en: "Default screenshot shortcut; change in NVIDIA overlay → Settings → Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+F9",
        exe_names_lower: &["nvidia overlay.exe", "nvidia share.exe", "nvcontainer.exe"],
        display_name: "NVIDIA App / GeForce Experience",
        display_name_en: "NVIDIA App / GeForce Experience",
        guidance: "默认录制开关快捷键；可在 NVIDIA 浮层 → 设置 → 快捷键 中修改",
        guidance_en: "Default recording toggle; change in NVIDIA overlay → Settings → Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+F10",
        exe_names_lower: &["nvidia overlay.exe", "nvidia share.exe", "nvcontainer.exe"],
        display_name: "NVIDIA App / GeForce Experience",
        display_name_en: "NVIDIA App / GeForce Experience",
        guidance: "默认即时重放保存快捷键；可在 NVIDIA 浮层 → 设置 → 快捷键 中修改",
        guidance_en: "Default Instant Replay save shortcut; change in NVIDIA overlay settings",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+R",
        exe_names_lower: &["radeonsoftware.exe", "amdrsserv.exe", "amdow.exe"],
        display_name: "AMD Software: Adrenalin Edition",
        display_name_en: "AMD Software: Adrenalin Edition",
        guidance: "默认打开覆盖层快捷键；可在 AMD Software → 设置 → 热键 中关闭或修改",
        guidance_en: "Default overlay toggle; change in AMD Software → Settings → Hotkeys",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+Z",
        exe_names_lower: &["radeonsoftware.exe", "amdrsserv.exe", "amdow.exe"],
        display_name: "AMD Software: Adrenalin Edition",
        display_name_en: "AMD Software: Adrenalin Edition",
        guidance: "默认侧边栏覆盖层快捷键；可在 AMD Software → 设置 → 热键 中修改",
        guidance_en: "Default sidebar overlay shortcut; change in AMD Software → Settings → Hotkeys",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+I",
        exe_names_lower: &["arccontrol.exe", "arccontrolassist.exe"],
        display_name: "Intel Arc Control",
        display_name_en: "Intel Arc Control",
        guidance: "默认显卡控制浮层快捷键；可在 Intel Arc Control 设置中修改",
        guidance_en: "Default Arc overlay shortcut; change in Intel Arc Control settings",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "WIN+G",
        exe_names_lower: &["gamebar.exe", "gamebarftserver.exe"],
        display_name: "Xbox Game Bar",
        display_name_en: "Xbox Game Bar",
        guidance: "系统游戏栏快捷键；可在 Windows 设置 → 游戏 → Game Bar 中关闭",
        guidance_en: "Default Game Bar shortcut; disable in Windows Settings → Gaming → Game Bar",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+WIN+R",
        exe_names_lower: &["gamebar.exe", "gamebarftserver.exe"],
        display_name: "Xbox Game Bar",
        display_name_en: "Xbox Game Bar",
        guidance: "游戏栏录屏快捷键；可在 Xbox Game Bar → 设置 → 快捷方式 中修改",
        guidance_en: "Default recording shortcut; change in Xbox Game Bar → Settings → Shortcuts",
        is_system_reserved: false,
    },
    // Screenshot & productivity launchers
    KnownHotkeyFingerprint {
        canonical_upper: "F1",
        exe_names_lower: &["snipaste.exe"],
        display_name: "Snipaste",
        display_name_en: "Snipaste",
        guidance: "默认截屏快捷键；可在 Snipaste → 首选项 → 控制 中修改",
        guidance_en: "Default snip shortcut; change in Snipaste → Preferences → Control",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "F3",
        exe_names_lower: &["snipaste.exe"],
        display_name: "Snipaste",
        display_name_en: "Snipaste",
        guidance: "默认贴图快捷键；可在 Snipaste → 首选项 → 控制 中修改",
        guidance_en: "Default paste-image shortcut; change in Snipaste → Preferences → Control",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "F1",
        exe_names_lower: &["pixpin.exe"],
        display_name: "PixPin",
        display_name_en: "PixPin",
        guidance: "常见截图快捷键；可在 PixPin → 设置 → 快捷键 中修改",
        guidance_en: "Common capture shortcut; change in PixPin → Settings → Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+SPACE",
        exe_names_lower: &[
            "powertoys.exe",
            "powertoys.powerlauncher.exe",
            "powertoys.cmdpalui.exe",
        ],
        display_name: "Microsoft PowerToys",
        display_name_en: "Microsoft PowerToys",
        guidance: "PowerToys Run 默认唤起键；可在 PowerToys → PowerToys Run 中修改",
        guidance_en: "Default PowerToys Run shortcut; change in PowerToys → PowerToys Run",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "CTRL+WIN+T",
        exe_names_lower: &["powertoys.exe", "powertoys.alwaysontop.exe"],
        display_name: "Microsoft PowerToys (Always On Top)",
        display_name_en: "Microsoft PowerToys (Always On Top)",
        guidance: "PowerToys 始终置顶默认热键；可在 PowerToys → 始终置顶 中修改或关闭",
        guidance_en: "Default Always On Top shortcut; change in PowerToys → Always On Top",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "SHIFT+WIN+C",
        exe_names_lower: &["powertoys.exe", "powertoys.colorpickerui.exe"],
        display_name: "Microsoft PowerToys (Color Picker)",
        display_name_en: "Microsoft PowerToys (Color Picker)",
        guidance: "颜色选择器默认热键；可在 PowerToys → 颜色选择器 中修改",
        guidance_en: "Default Color Picker shortcut; change in PowerToys → Color Picker",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+SPACE",
        exe_names_lower: &["utools.exe"],
        display_name: "uTools",
        display_name_en: "uTools",
        guidance: "默认呼出搜索框快捷键；可在 uTools → 偏好设置 → 呼出快捷键 中修改",
        guidance_en: "Default launcher hotkey; change in uTools → Preferences",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+SPACE",
        exe_names_lower: &["flow.launcher.exe", "wox.exe"],
        display_name: "Flow Launcher / Wox",
        display_name_en: "Flow Launcher / Wox",
        guidance: "默认呼出搜索框快捷键；可在启动器设置 → 热键中修改",
        guidance_en: "Default launcher hotkey; change in Launcher Settings → Hotkey",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+SPACE",
        exe_names_lower: &["everything.exe"],
        display_name: "Everything",
        display_name_en: "Everything",
        guidance: "常见呼出搜索热键；可在 Everything → 工具 → 选项 → 快捷键 中检查",
        guidance_en: "Common search hotkey; inspect in Everything → Options → Keyboard",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "CTRL+BACKQUOTE",
        exe_names_lower: &["ditto.exe"],
        display_name: "Ditto 剪贴板",
        display_name_en: "Ditto Clipboard",
        guidance: "默认唤出剪贴板历史热键；可在 Ditto → 选项 → 快捷键 中修改",
        guidance_en: "Default clipboard history hotkey; change in Ditto → Options → Keyboard Shortcuts",
        is_system_reserved: false,
    },
    // Music players & translators
    KnownHotkeyFingerprint {
        canonical_upper: "CTRL+ALT+P",
        exe_names_lower: &["cloudmusic.exe"],
        display_name: "网易云音乐",
        display_name_en: "NetEase Cloud Music",
        guidance: "默认全局播放/暂停快捷键；可在 网易云音乐 → 设置 → 快捷键 中关闭全局快捷键",
        guidance_en: "Default global play/pause shortcut; change in NetEase Cloud Music → Settings → Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "CTRL+ALT+D",
        exe_names_lower: &["cloudmusic.exe"],
        display_name: "网易云音乐",
        display_name_en: "NetEase Cloud Music",
        guidance: "默认桌面歌词开关快捷键；可在 网易云音乐 → 设置 → 快捷键 中修改",
        guidance_en: "Default desktop lyrics toggle; change in NetEase Cloud Music → Settings → Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "CTRL+ALT+LEFT",
        exe_names_lower: &["cloudmusic.exe", "qqmusic.exe", "kugou.exe"],
        display_name: "音乐播放器（网易云 / QQ 音乐 / 酷狗）",
        display_name_en: "Music Player (NetEase / QQ Music / KuGou)",
        guidance: "默认全局「上一首」快捷键；可在播放器 设置 → 全局快捷键 中关闭",
        guidance_en: "Default global previous-track hotkey; disable in player Settings → Global Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "CTRL+ALT+RIGHT",
        exe_names_lower: &["cloudmusic.exe", "qqmusic.exe", "kugou.exe"],
        display_name: "音乐播放器（网易云 / QQ 音乐 / 酷狗）",
        display_name_en: "Music Player (NetEase / QQ Music / KuGou)",
        guidance: "默认全局「下一首」快捷键；可在播放器 设置 → 全局快捷键 中关闭",
        guidance_en: "Default global next-track hotkey; disable in player Settings → Global Shortcuts",
        is_system_reserved: false,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "ALT+X",
        exe_names_lower: &["pot.exe", "youdaodict.exe", "bob.exe", "deepl.exe"],
        display_name: "划词翻译工具",
        display_name_en: "Translation Utility",
        guidance: "常见划词/截图翻译快捷键；可在对应翻译软件的快捷键设置中修改",
        guidance_en: "Common translation shortcut; check the translator app's hotkey settings",
        is_system_reserved: false,
    },
    // Windows built-in OS reserved shortcuts
    KnownHotkeyFingerprint {
        canonical_upper: "SHIFT+WIN+S",
        exe_names_lower: &[],
        display_name: "Windows 系统截图工具",
        display_name_en: "Windows Snipping Tool",
        guidance: "Windows 系统保留热键，建议改用其他组合键",
        guidance_en: "Reserved by Windows OS; choose a different shortcut",
        is_system_reserved: true,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "WIN+L",
        exe_names_lower: &[],
        display_name: "Windows 系统锁屏",
        display_name_en: "Windows Lock Screen",
        guidance: "Windows 系统保留热键，不可覆盖，请换用其他组合键",
        guidance_en: "Reserved by Windows OS and cannot be overridden",
        is_system_reserved: true,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "WIN+D",
        exe_names_lower: &[],
        display_name: "Windows 显示桌面",
        display_name_en: "Windows Show Desktop",
        guidance: "Windows 系统保留热键，请换用其他组合键",
        guidance_en: "Reserved by Windows OS; choose another shortcut",
        is_system_reserved: true,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "WIN+E",
        exe_names_lower: &[],
        display_name: "Windows 文件资源管理器",
        display_name_en: "Windows File Explorer",
        guidance: "Windows 系统保留热键，请换用其他组合键",
        guidance_en: "Reserved by Windows OS; choose another shortcut",
        is_system_reserved: true,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "WIN+R",
        exe_names_lower: &[],
        display_name: "Windows 运行对话框",
        display_name_en: "Windows Run Dialog",
        guidance: "Windows 系统保留热键，请换用其他组合键",
        guidance_en: "Reserved by Windows OS; choose another shortcut",
        is_system_reserved: true,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "WIN+V",
        exe_names_lower: &[],
        display_name: "Windows 剪贴板历史",
        display_name_en: "Windows Clipboard History",
        guidance: "Windows 系统保留热键，请换用其他组合键",
        guidance_en: "Reserved by Windows OS; choose another shortcut",
        is_system_reserved: true,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "WIN+S",
        exe_names_lower: &[],
        display_name: "Windows 搜索",
        display_name_en: "Windows Search",
        guidance: "Windows 系统保留热键，请换用其他组合键",
        guidance_en: "Reserved by Windows OS; choose another shortcut",
        is_system_reserved: true,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "WIN+I",
        exe_names_lower: &[],
        display_name: "Windows 系统设置",
        display_name_en: "Windows Settings",
        guidance: "Windows 系统保留热键，请换用其他组合键",
        guidance_en: "Reserved by Windows OS; choose another shortcut",
        is_system_reserved: true,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "WIN+SPACE",
        exe_names_lower: &[],
        display_name: "Windows 输入法切换",
        display_name_en: "Windows Input Method Switcher",
        guidance: "Windows 系统保留热键，请换用其他组合键",
        guidance_en: "Reserved by Windows OS; choose another shortcut",
        is_system_reserved: true,
    },
    KnownHotkeyFingerprint {
        canonical_upper: "F12",
        exe_names_lower: &[],
        display_name: "Windows 调试器保留键",
        display_name_en: "Windows Debugger Reserved Key",
        guidance: "Windows 内核默认将单独 F12 保留给调试器，建议加修饰键（如 Ctrl+Alt+F12）",
        guidance_en: "Bare F12 is reserved for the Windows debugger; add modifiers (e.g. Ctrl+Alt+F12)",
        is_system_reserved: true,
    },
];

/// Matches a normalized canonical shortcut string against live running process executable names
/// and Windows OS reserved shortcuts to infer likely conflict owners without kernel drivers or hooks.
#[must_use]
pub fn match_likely_hotkey_owners(
    canonical: &str,
    running_exes: &[String],
) -> Vec<crate::protocol::HotkeyConflictCandidate> {
    let trimmed = canonical.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let canonical_upper = match parse_and_normalize_hotkey(trimmed) {
        Ok(Some(parsed)) => parsed.canonical.to_ascii_uppercase(),
        _ => trimmed.to_ascii_uppercase(),
    };

    // Map lowercase executable name -> first observed original-cased executable name.
    let mut running_map: BTreeMap<String, String> = BTreeMap::new();
    for raw_exe in running_exes {
        let exe = raw_exe.trim();
        if exe.is_empty() {
            continue;
        }
        let lower = exe.to_ascii_lowercase();
        running_map.entry(lower).or_insert_with(|| exe.to_string());
    }

    let mut matches = Vec::new();
    let mut seen_keys: std::collections::HashSet<(String, Option<String>)> =
        std::collections::HashSet::new();

    for entry in KNOWN_HOTKEY_FINGERPRINTS {
        if entry.canonical_upper != canonical_upper {
            continue;
        }

        if entry.is_system_reserved {
            let dedup_key = (entry.display_name.to_string(), None);
            if seen_keys.insert(dedup_key) {
                matches.push(crate::protocol::HotkeyConflictCandidate {
                    display_name: entry.display_name.to_string(),
                    display_name_en: entry.display_name_en.to_string(),
                    exe_name: None,
                    guidance: entry.guidance.to_string(),
                    guidance_en: entry.guidance_en.to_string(),
                    is_system_reserved: true,
                });
            }
            continue;
        }

        for expected_exe in entry.exe_names_lower {
            if let Some(actual_exe) = running_map.get(*expected_exe) {
                let dedup_key = (entry.display_name.to_string(), Some(actual_exe.to_ascii_lowercase()));
                if seen_keys.insert(dedup_key) {
                    matches.push(crate::protocol::HotkeyConflictCandidate {
                        display_name: entry.display_name.to_string(),
                        display_name_en: entry.display_name_en.to_string(),
                        exe_name: Some(actual_exe.clone()),
                        guidance: entry.guidance.to_string(),
                        guidance_en: entry.guidance_en.to_string(),
                        is_system_reserved: false,
                    });
                }
                break;
            }
        }
    }

    matches
}

#[cfg(test)]
mod fingerprint_tests {
    use super::*;

    #[test]
    fn matches_only_actually_running_processes_and_system_reserved_keys() {
        // When WeChat.exe is running, Alt+A identifies WeChat with preserved casing.
        let running = vec![
            "WeChat.exe".to_string(),
            "notepad.exe".to_string(),
            "RadeonSoftware.exe".to_string(),
        ];
        let alt_a = match_likely_hotkey_owners("Alt+A", &running);
        assert_eq!(alt_a.len(), 1);
        assert_eq!(alt_a[0].display_name, "微信");
        assert_eq!(alt_a[0].exe_name.as_deref(), Some("WeChat.exe"));
        assert!(!alt_a[0].is_system_reserved);

        // On an AMD machine (RadeonSoftware.exe running, no NVIDIA), Alt+Z reports AMD, not NVIDIA.
        let alt_z = match_likely_hotkey_owners("Alt+Z", &running);
        assert_eq!(alt_z.len(), 1);
        assert!(alt_z[0].display_name.contains("AMD"));
        assert_eq!(alt_z[0].exe_name.as_deref(), Some("RadeonSoftware.exe"));

        // Unknown shortcut with no matching running process returns empty (no guessing).
        let unknown = match_likely_hotkey_owners("Ctrl+Alt+F7", &running);
        assert!(unknown.is_empty());

        // Windows OS reserved shortcut matches regardless of running user processes.
        let win_shift_s = match_likely_hotkey_owners("Win+Shift+S", &[]);
        assert_eq!(win_shift_s.len(), 1);
        assert!(win_shift_s[0].is_system_reserved);
        assert_eq!(win_shift_s[0].exe_name, None);
    }
}
