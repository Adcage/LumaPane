//! Global hotkey parsing, canonical normalization, and internal conflict analysis.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::config::HotkeysConfig;
use crate::error::{CoreError, CoreResult};

/// Enumeration of all 14 configurable global hotkey actions matching [`HotkeysConfig`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HotkeyAction {
    ToggleTopmost,
    ToggleOpacity,
    ToggleClickThrough,
    TogglePip,
    TogglePipInteract,
    StartPipCrop,
    ToggleDark,
    ToggleGlass,
    ToggleAnchor,
    BatchShrinkAll,
    BatchMinimizeAllPip,
    BatchExitAllPip,
    BatchUntopAll,
    BatchToggleAnchors,
}

impl HotkeyAction {
    /// Complete ordered list of all 14 hotkey actions.
    pub const ALL: [Self; 14] = [
        Self::ToggleTopmost,
        Self::ToggleOpacity,
        Self::ToggleClickThrough,
        Self::TogglePip,
        Self::TogglePipInteract,
        Self::StartPipCrop,
        Self::ToggleDark,
        Self::ToggleGlass,
        Self::ToggleAnchor,
        Self::BatchShrinkAll,
        Self::BatchMinimizeAllPip,
        Self::BatchExitAllPip,
        Self::BatchUntopAll,
        Self::BatchToggleAnchors,
    ];

    /// Reads the raw hotkey string bound to this action in [`HotkeysConfig`].
    #[must_use]
    pub fn get_from_config(self, cfg: &HotkeysConfig) -> &str {
        match self {
            Self::ToggleTopmost => &cfg.toggle_topmost,
            Self::ToggleOpacity => &cfg.toggle_opacity,
            Self::ToggleClickThrough => &cfg.toggle_click_through,
            Self::TogglePip => &cfg.toggle_pip,
            Self::TogglePipInteract => &cfg.toggle_pip_interact,
            Self::StartPipCrop => &cfg.start_pip_crop,
            Self::ToggleDark => &cfg.toggle_dark,
            Self::ToggleGlass => &cfg.toggle_glass,
            Self::ToggleAnchor => &cfg.toggle_anchor,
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
            Self::ToggleClickThrough => cfg.toggle_click_through = value,
            Self::TogglePip => cfg.toggle_pip = value,
            Self::TogglePipInteract => cfg.toggle_pip_interact = value,
            Self::StartPipCrop => cfg.start_pip_crop = value,
            Self::ToggleDark => cfg.toggle_dark = value,
            Self::ToggleGlass => cfg.toggle_glass = value,
            Self::ToggleAnchor => cfg.toggle_anchor = value,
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
            Self::ToggleClickThrough => "hotkeys.toggleClickThrough",
            Self::TogglePip => "hotkeys.togglePip",
            Self::TogglePipInteract => "hotkeys.togglePipInteract",
            Self::StartPipCrop => "hotkeys.startPipCrop",
            Self::ToggleDark => "hotkeys.toggleDark",
            Self::ToggleGlass => "hotkeys.toggleGlass",
            Self::ToggleAnchor => "hotkeys.toggleAnchor",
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
            Self::ToggleOpacity => "切换窗口透明度",
            Self::ToggleClickThrough => "切换点击穿透",
            Self::TogglePip => "切换画中画",
            Self::TogglePipInteract => "切换画中画交互模式",
            Self::StartPipCrop => "启动画中画区域裁剪",
            Self::ToggleDark => "切换智能暗黑模式",
            Self::ToggleGlass => "切换毛玻璃滤镜",
            Self::ToggleAnchor => "切换窗口悬浮锚点",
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

    let key = primary_key.ok_or_else(|| {
        hotkey_validation_error(format!("快捷键 \"{trimmed}\" 缺少主键，仅包含修饰键"))
    })?;

    if modifiers.is_empty() && !is_function_key(&key) {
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

/// Analyzes all 14 hotkey slots in [`HotkeysConfig`], reporting bound, disabled, invalid,
/// and internal duplicate conflict states.
#[must_use]
pub fn analyze_hotkeys_config(cfg: &HotkeysConfig) -> BTreeMap<HotkeyAction, HotkeyBindState> {
    let mut parsed_entries: Vec<(HotkeyAction, ParsedHotkey)> = Vec::new();
    let mut canonical_groups: BTreeMap<String, Vec<HotkeyAction>> = BTreeMap::new();
    let mut result: BTreeMap<HotkeyAction, HotkeyBindState> = BTreeMap::new();

    for action in HotkeyAction::ALL {
        let raw = action.get_from_config(cfg);
        match parse_and_normalize_hotkey(raw) {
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
        match parse_and_normalize_hotkey(raw) {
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
    parts.push(key);
    parts.join("+")
}

fn hotkey_validation_error(message: String) -> CoreError {
    CoreError::Validation {
        field: "hotkeys",
        message,
    }
}
