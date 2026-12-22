//! Application process filtering (blacklist/whitelist) and saved per-window profile matching.

use std::collections::HashSet;
use std::path::Path;

use regex::Regex;

use crate::config::{AppRulesConfig, RuleFilterMode, SavedAppProfile};
use crate::error::{CoreError, CoreResult};

/// Normalizes an executable name or path to a lowercase filename with an `.exe` extension when absent.
///
/// Examples:
/// - `"mstsc.exe"` -> `"mstsc.exe"`
/// - `"C:\\Windows\\System32\\notepad.exe"` -> `"notepad.exe"`
/// - `"notepad"` -> `"notepad.exe"`
#[must_use]
pub fn normalize_exe_name(raw: &str) -> String {
    let filename = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if filename.is_empty() {
        return String::new();
    }

    let lower = filename.to_lowercase();
    if Path::new(&lower).extension().is_none() {
        format!("{lower}.exe")
    } else {
        lower
    }
}

/// Borrowed descriptor of a live window used to evaluate saved application rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowMatchTarget<'a> {
    pub exe_name: &'a str,
    pub class_name: &'a str,
    pub title: &'a str,
}

#[derive(Debug, Clone)]
struct CompiledProfile {
    normalized_exe: String,
    class_pattern_lower: Option<String>,
    title_regex: Option<Regex>,
    profile: SavedAppProfile,
}

/// Pre-compiled process filter lists and window profile matchers derived from [`AppRulesConfig`].
#[derive(Debug, Clone)]
pub struct CompiledAppRules {
    filter_mode: RuleFilterMode,
    blacklist: HashSet<String>,
    whitelist: HashSet<String>,
    profiles: Vec<CompiledProfile>,
}

/// Alias emphasizing the rule-evaluation engine role of [`CompiledAppRules`].
pub type AppRuleEngine = CompiledAppRules;

impl CompiledAppRules {
    /// Compiles blacklist/whitelist sets and title regular expressions on enabled saved profiles.
    pub fn compile(cfg: &AppRulesConfig) -> CoreResult<Self> {
        let blacklist = cfg
            .blacklist
            .iter()
            .map(|entry| normalize_exe_name(entry))
            .filter(|entry| !entry.is_empty())
            .collect();

        let whitelist = cfg
            .whitelist
            .iter()
            .map(|entry| normalize_exe_name(entry))
            .filter(|entry| !entry.is_empty())
            .collect();

        let mut profiles = Vec::new();
        for profile in &cfg.saved_profiles {
            if !profile.enabled {
                continue;
            }

            let normalized_exe = normalize_exe_name(&profile.exe_name);
            let class_pattern_lower = profile
                .class_pattern
                .as_deref()
                .map(str::trim)
                .filter(|pat| !pat.is_empty())
                .map(str::to_lowercase);

            let title_regex = match profile.title_regex.as_deref() {
                Some(pattern) if !pattern.is_empty() => {
                    let compiled = Regex::new(pattern).map_err(|err| CoreError::Validation {
                        field: "appRules.savedProfiles.titleRegex",
                        message: format!("标题正则表达式 \"{pattern}\" 无效：{err}"),
                    })?;
                    Some(compiled)
                }
                _ => None,
            };

            profiles.push(CompiledProfile {
                normalized_exe,
                class_pattern_lower,
                title_regex,
                profile: profile.clone(),
            });
        }

        Ok(Self {
            filter_mode: cfg.filter_mode,
            blacklist,
            whitelist,
            profiles,
        })
    }

    /// Returns the active process filtering strategy.
    #[must_use]
    pub const fn filter_mode(&self) -> RuleFilterMode {
        self.filter_mode
    }

    /// Returns whether the given process name or full path is allowed to be managed by LumaPane.
    #[must_use]
    pub fn is_process_allowed(&self, exe_name_or_path: &str) -> bool {
        let normalized = normalize_exe_name(exe_name_or_path);
        match self.filter_mode {
            RuleFilterMode::Blacklist => !self.blacklist.contains(&normalized),
            RuleFilterMode::Whitelist => {
                !normalized.is_empty() && self.whitelist.contains(&normalized)
            }
        }
    }

    /// Finds the first enabled [`SavedAppProfile`] matching `target`.
    ///
    /// Disallowed (blacklisted or non-whitelisted) processes always return `None`.
    #[must_use]
    pub fn match_saved_profile(&self, target: &WindowMatchTarget<'_>) -> Option<&SavedAppProfile> {
        if !self.is_process_allowed(target.exe_name) {
            return None;
        }

        let target_exe = normalize_exe_name(target.exe_name);
        if target_exe.is_empty() {
            return None;
        }
        let target_class = target.class_name.trim().to_lowercase();

        for entry in &self.profiles {
            if entry.normalized_exe.is_empty() || entry.normalized_exe != target_exe {
                continue;
            }

            if let Some(pattern) = &entry.class_pattern_lower {
                let class_matched = if pattern.contains('*') {
                    wildcard_match(pattern, &target_class)
                } else {
                    target_class == *pattern
                };
                if !class_matched {
                    continue;
                }
            }

            if let Some(regex) = &entry.title_regex {
                if !regex.is_match(target.title) {
                    continue;
                }
            }

            return Some(&entry.profile);
        }

        None
    }
}

/// Non-backtracking `*` wildcard matcher over Unicode scalar values.
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();

    let (mut pi, mut ti) = (0_usize, 0_usize);
    let mut star_idx: Option<usize> = None;
    let mut match_ti = 0_usize;

    while ti < t.len() {
        if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_ti = ti;
            pi += 1;
        } else if let Some(star) = star_idx {
            pi = star + 1;
            match_ti += 1;
            ti = match_ti;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }

    pi == p.len()
}
