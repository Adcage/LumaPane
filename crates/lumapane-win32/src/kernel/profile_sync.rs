use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use lumapane_core::{
    normalize_exe_name, AcrylicModuleState, AppConfig, ClickThroughModuleState, HwndId,
    ManagedWindowProfileSnapshot, NormalizedCropRect, OpacityModuleState, RememberedAppState, SavedAppProfile, SpotlightModuleState,
    TopmostModuleState, WindowAction,
    WindowFilterToggleKind, WindowMatchTarget, WindowShaderEffects, WindowStateBundle,
    WindowStateModuleRegistry, MAX_REMEMBERED_APPS, MODULE_ACRYLIC, MODULE_CLICK_THROUGH,
    MODULE_OPACITY, MODULE_PIP_CROP, MODULE_SHADER_EFFECTS, MODULE_SPOTLIGHT, MODULE_TOPMOST,
};
use tracing::{debug, info, warn};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetWindowThreadProcessId, GA_ROOT,
};

use crate::dpi::hwnd_from_id;
use crate::registry::{
    alpha_to_percent, percent_to_alpha, ManagedWindowEntry,
};
use crate::window::{
    get_window_class_name, get_window_process_info, get_window_title,
    is_eligible_target_window_with_pid_policy, is_shell_or_system_blacklisted_class,
    is_valid_window, is_window_cloaked, is_window_minimized,
    is_window_visible,
};

use super::runtime::KernelRuntime;
use super::{MODULE_NAME, PipOverlayAction, SAVED_PROFILE_APPLY_DELAY_MS};

impl KernelRuntime {
    pub(super) fn try_schedule_saved_profile(&mut self, hwnd: HwndId) {
        if self.auto_applied_hwnds.contains(&hwnd) || self.pending_profile_hwnds.contains_key(&hwnd)
        {
            return;
        }

        let has_auto_rule = self.find_matching_saved_profile(hwnd).is_some()
            || self.find_matching_remembered_app(hwnd, true).is_some();
        if has_auto_rule {
            let due_ms = self
                .monotonic_ms()
                .saturating_add(SAVED_PROFILE_APPLY_DELAY_MS);
            self.pending_profile_hwnds.insert(hwnd, due_ms);
            debug!(
                module = MODULE_NAME,
                action = "schedule_saved_profile",
                hwnd = hwnd.as_i64(),
                due_ms,
                "Scheduled delayed SavedAppProfile / RememberedAppState application for newly shown window"
            );
        }
    }

    pub(super) fn apply_due_saved_profiles(&mut self, now_ms: u64) {
        if self.pending_profile_hwnds.is_empty() {
            return;
        }

        let due_hwnds: Vec<HwndId> = self
            .pending_profile_hwnds
            .iter()
            .filter_map(|(&hwnd, &due_ms)| (now_ms >= due_ms).then_some(hwnd))
            .collect();

        for hwnd in due_hwnds {
            self.pending_profile_hwnds.remove(&hwnd);
            if self.auto_applied_hwnds.contains(&hwnd) {
                continue;
            }
            if !self.is_window_allowed_by_rules(hwnd) {
                continue;
            }

            if let Some(profile) = self.find_matching_saved_profile(hwnd) {
                self.auto_applied_hwnds.insert(hwnd);
                self.apply_saved_profile_to_window(hwnd, &profile);
                continue;
            }

            if let Some(remembered) = self.find_matching_remembered_app(hwnd, true) {
                self.auto_applied_hwnds.insert(hwnd);
                self.apply_window_state_bundle(
                    hwnd,
                    &remembered.state,
                    self.config.app_rules.skip_click_through_on_auto_restore,
                    "auto_apply_remembered_state",
                );
            }
        }
    }

    pub(super) fn apply_saved_profile_to_window(&mut self, hwnd: HwndId, profile: &SavedAppProfile) {
        let bundle = profile.to_state_bundle();
        self.apply_window_state_bundle(hwnd, &bundle, false, "applied_saved_app_profile");
        info!(
            module = MODULE_NAME,
            action = "applied_saved_app_profile",
            hwnd = hwnd.as_i64(),
            profile_id = %profile.id,
            exe_name = %profile.exe_name,
            "Automatically applied matched SavedAppProfile to newly shown window"
        );
    }

    pub(super) fn apply_window_state_bundle(
        &mut self,
        hwnd: HwndId,
        bundle: &WindowStateBundle,
        skip_unsafe_defaults: bool,
        reason: &'static str,
    ) {
        let effective = WindowStateModuleRegistry::builtin()
            .filter_for_auto_restore(bundle, skip_unsafe_defaults);
        if effective.is_empty() {
            return;
        }

        if let Some(state) = effective.get_typed::<TopmostModuleState>(MODULE_TOPMOST) {
            if state.enabled {
                if let Err(err) = self.execute_window_action(hwnd, WindowAction::SetTopmost(true)) {
                    warn!(
                        module = MODULE_NAME,
                        action = reason,
                        module_id = MODULE_TOPMOST,
                        hwnd = hwnd.as_i64(),
                        error = %err,
                        "Failed to apply topmost module from WindowStateBundle"
                    );
                }
            }
        }

        if let Some(state) = effective.get_typed::<OpacityModuleState>(MODULE_OPACITY) {
            let alpha = percent_to_alpha(state.percent);
            if let Err(err) = self.execute_window_action(hwnd, WindowAction::SetOpacityAlpha(alpha))
            {
                warn!(
                    module = MODULE_NAME,
                    action = reason,
                    module_id = MODULE_OPACITY,
                    hwnd = hwnd.as_i64(),
                    error = %err,
                    "Failed to apply opacity module from WindowStateBundle"
                );
            }
        }

        if let Some(state) = effective.get_typed::<ClickThroughModuleState>(MODULE_CLICK_THROUGH) {
            if state.enabled {
                if let Err(err) =
                    self.execute_window_action(hwnd, WindowAction::SetClickThrough(true))
                {
                    warn!(
                        module = MODULE_NAME,
                        action = reason,
                        module_id = MODULE_CLICK_THROUGH,
                        hwnd = hwnd.as_i64(),
                        error = %err,
                        "Failed to apply click-through module from WindowStateBundle"
                    );
                }
            }
        }

        if let Some(effects) = effective.get_typed::<WindowShaderEffects>(MODULE_SHADER_EFFECTS) {
            if effects.is_any_active() {
                if let Err(err) = self.execute_window_action(
                    hwnd,
                    WindowAction::SetWindowShaderEffects(effects),
                ) {
                    warn!(
                        module = MODULE_NAME,
                        action = reason,
                        module_id = MODULE_SHADER_EFFECTS,
                        hwnd = hwnd.as_i64(),
                        error = %err,
                        "Failed to apply shaderEffects module from WindowStateBundle"
                    );
                }
            }
        }

        if let Some(state) = effective.get_typed::<AcrylicModuleState>(MODULE_ACRYLIC) {
            if state.enabled {
                if let Err(err) = self.execute_window_action(
                    hwnd,
                    WindowAction::SetWindowFilter(WindowFilterToggleKind::Acrylic, true),
                ) {
                    warn!(
                        module = MODULE_NAME,
                        action = reason,
                        module_id = MODULE_ACRYLIC,
                        hwnd = hwnd.as_i64(),
                        error = %err,
                        "Failed to apply acrylic module from WindowStateBundle"
                    );
                }
            }
        }

        if let Some(state) = effective.get_typed::<SpotlightModuleState>(MODULE_SPOTLIGHT) {
            if state.enabled {
                if let Err(err) = self.execute_window_action(hwnd, WindowAction::SetSpotlight(true))
                {
                    warn!(
                        module = MODULE_NAME,
                        action = reason,
                        module_id = MODULE_SPOTLIGHT,
                        hwnd = hwnd.as_i64(),
                        error = %err,
                        "Failed to apply spotlight module from WindowStateBundle"
                    );
                }
            }
        }

        if let Some(crop) = effective.get_typed::<NormalizedCropRect>(MODULE_PIP_CROP) {
            if let Err(err) = self.overlay.handle_pip_action(
                hwnd,
                PipOverlayAction::Toggle { crop: Some(crop) },
                &self.config,
                &mut self.registry,
            ) {
                warn!(
                    module = MODULE_NAME,
                    action = reason,
                    module_id = MODULE_PIP_CROP,
                    hwnd = hwnd.as_i64(),
                    error = %err,
                    "Failed to apply pipCrop module from WindowStateBundle"
                );
            }
        }
    }

    pub(super) fn capture_window_state_bundle(&self, hwnd: HwndId) -> WindowStateBundle {
        let mut snapshots = HashMap::new();
        if let Some(entry) = self.registry.entry(hwnd) {
            let opacity_percent = if entry.opacity_enabled && entry.target_alpha < 255 {
                Some(alpha_to_percent(entry.target_alpha))
            } else {
                None
            };
            snapshots.insert(
                hwnd,
                ManagedWindowProfileSnapshot {
                    topmost: entry.topmost_enabled,
                    opacity_percent,
                    click_through: entry.click_through,
                    shader_effects: entry.shader_effects,
                    acrylic_mode: entry.acrylic_mode,
                    spotlight_enabled: entry.spotlight_enabled,
                    pip_crop_norm: None,
                },
            );
        }
        self.overlay.fill_managed_profile_snapshots(&mut snapshots);
        let Some(snap) = snapshots.remove(&hwnd) else {
            return WindowStateBundle::new();
        };
        WindowStateBundle::from_legacy_fields(
            snap.topmost.then_some(true),
            snap.opacity_percent,
            snap.click_through.then_some(true),
            snap.shader_effects,
            snap.acrylic_mode.then_some(true),
            snap.spotlight_enabled.then_some(true),
            snap.pip_crop_norm,
        )
    }

    pub(super) fn record_remembered_state_for_window(&mut self, hwnd: HwndId) {
        if !self.config.app_rules.auto_remember_last_state {
            return;
        }
        let exe_raw = self
            .registry
            .entry(hwnd)
            .map(|e| e.exe_name.clone())
            .or_else(|| get_window_process_info(hwnd).map(|p| p.exe_name));
        let Some(exe_raw) = exe_raw else {
            return;
        };
        let exe_name = normalize_exe_name(&exe_raw);
        if exe_name.is_empty() || !self.compiled_rules.is_process_allowed(&exe_name) {
            return;
        }

        let bundle = self.capture_window_state_bundle(hwnd);
        let existing_auto_apply = self
            .config
            .app_rules
            .remembered_apps
            .iter()
            .find(|item| item.exe_name == exe_name)
            .is_none_or(|item| item.auto_apply_on_launch);
        let existing_exists = self
            .config
            .app_rules
            .remembered_apps
            .iter()
            .any(|item| item.exe_name == exe_name);

        if bundle.is_empty() && !existing_exists {
            return;
        }

        let updated_at_ms = u64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
        )
        .unwrap_or(0);

        let title = get_window_title(hwnd);
        let display_name = (!title.trim().is_empty()).then_some(title);

        let record = RememberedAppState {
            exe_name: exe_name.clone(),
            display_name,
            auto_apply_on_launch: existing_auto_apply,
            updated_at_ms,
            state: bundle.clone(),
        };

        // Keep kernel's in-memory config synchronized immediately so reopening the app right away hits the latest memory.
        let mut updated_cfg = (*self.config).clone();
        if bundle.is_empty() {
            updated_cfg
                .app_rules
                .remembered_apps
                .retain(|item| item.exe_name != exe_name);
        } else if let Some(existing) = updated_cfg
            .app_rules
            .remembered_apps
            .iter_mut()
            .find(|item| item.exe_name == exe_name)
        {
            existing.state = record.state.clone();
            existing.updated_at_ms = record.updated_at_ms;
            if existing.display_name.is_none() {
                existing.display_name = record.display_name.clone();
            }
        } else {
            updated_cfg.app_rules.remembered_apps.push(record.clone());
        }
        updated_cfg.app_rules.remembered_apps.sort_by(|a, b| {
            b.updated_at_ms
                .cmp(&a.updated_at_ms)
                .then_with(|| a.exe_name.cmp(&b.exe_name))
        });
        updated_cfg
            .app_rules
            .remembered_apps
            .truncate(MAX_REMEMBERED_APPS);
        self.config = Arc::new(updated_cfg);

        if let Some(ref callback) = self.on_remembered_app_state_changed {
            callback(record);
        }
    }

    pub(super) fn find_matching_remembered_app(
        &self,
        hwnd: HwndId,
        require_auto_launch: bool,
    ) -> Option<RememberedAppState> {
        if require_auto_launch
            && (!self.config.app_rules.auto_remember_last_state
                || !self.config.app_rules.auto_apply_remembered_on_launch)
        {
            return None;
        }
        if !is_eligible_target_window_with_pid_policy(hwnd, self.excluded_pid) {
            return None;
        }
        let proc_info = get_window_process_info(hwnd)?;
        if !self.compiled_rules.is_process_allowed(&proc_info.exe_name) {
            return None;
        }
        let target_exe = normalize_exe_name(&proc_info.exe_name);
        self.config
            .app_rules
            .remembered_apps
            .iter()
            .find(|item| {
                item.exe_name == target_exe
                    && !item.state.is_empty()
                    && (!require_auto_launch || item.auto_apply_on_launch)
            })
            .cloned()
    }

    pub(super) fn find_matching_saved_profile(&self, hwnd: HwndId) -> Option<SavedAppProfile> {
        if !is_eligible_target_window_with_pid_policy(hwnd, self.excluded_pid) {
            return None;
        }

        let proc_info = get_window_process_info(hwnd)?;
        if !self.compiled_rules.is_process_allowed(&proc_info.exe_name) {
            return None;
        }

        let class_name = get_window_class_name(hwnd);
        let title = get_window_title(hwnd);
        let target = WindowMatchTarget {
            exe_name: &proc_info.exe_name,
            class_name: &class_name,
            title: &title,
        };

        self.compiled_rules.match_saved_profile(&target).cloned()
    }

    pub(super) fn is_window_allowed_by_rules(&self, hwnd: HwndId) -> bool {
        if !is_eligible_target_window_with_pid_policy(hwnd, self.excluded_pid) {
            return false;
        }

        let Some(proc_info) = get_window_process_info(hwnd) else {
            return false;
        };

        self.compiled_rules.is_process_allowed(&proc_info.exe_name)
    }

    pub(super) fn is_non_excluded_root_window(&self, hwnd: HwndId) -> bool {
        if !is_valid_window(hwnd) {
            return false;
        }

        let raw = hwnd_from_id(hwnd);
        if let Some(excluded) = self.excluded_pid {
            let mut pid: u32 = 0;
            unsafe {
                GetWindowThreadProcessId(raw, Some(&mut pid));
            }
            if pid == 0 || pid == excluded {
                return false;
            }
        }

        if unsafe { GetAncestor(raw, GA_ROOT) } != raw {
            return false;
        }

        let class_name = get_window_class_name(hwnd);
        !class_name.is_empty() && !is_shell_or_system_blacklisted_class(&class_name)
    }

    pub(super) fn should_show_topmost_border(&self, hwnd: HwndId, cfg: &AppConfig) -> bool {
        cfg.topmost.border_enabled
            && self
                .registry
                .entry(hwnd)
                .is_some_and(ManagedWindowEntry::is_effectively_topmost)
            && is_window_visible(hwnd)
            && !is_window_minimized(hwnd)
            && !is_window_cloaked(hwnd)
    }


}
