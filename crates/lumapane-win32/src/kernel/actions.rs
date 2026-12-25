use std::sync::Arc;

use lumapane_core::{
    parse_and_normalize_hotkey_for_action,
    BatchMacroAction, ForegroundAction, HwndId, WindowAction,
    WindowFilterToggleKind, WindowShaderEffects,
    OPACITY_MAX_PERCENT,
};
use tracing::{debug, warn};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use crate::dpi::id_from_hwnd;
use crate::error::Win32Result;
use crate::window::{
    is_valid_window, is_window_fullscreen,
};

use super::pump::query_cursor_pos;
use super::runtime::KernelRuntime;
use super::{
    find_click_through_window_at_point, parsed_hotkey_to_hold_spec, MODULE_NAME, PipOverlayAction,
    ToggleOrSet,
};

impl KernelRuntime {
    pub(super) fn handle_act_on_foreground(&mut self, fg_action: ForegroundAction) {
        match fg_action {
            ForegroundAction::ToggleDesktopSpotlight => {
                self.handle_batch_macro(BatchMacroAction::ToggleDesktopSpotlight);
                return;
            }
            ForegroundAction::TriggerSpotlightPulse => {
                self.handle_batch_macro(BatchMacroAction::TriggerSpotlightPulse);
                return;
            }
            ForegroundAction::TriggerWheelAdjust { target, precision } => {
                if !self.config.wheel_adjust.enabled
                    || !self.config.wheel_adjust.item_for(target).enabled
                {
                    return;
                }
                let shortcut_raw = target
                    .hotkey_action(precision)
                    .get_from_config(&self.config.hotkeys);
                let hold_keys = parse_and_normalize_hotkey_for_action(
                    target.hotkey_action(precision),
                    shortcut_raw,
                )
                .ok()
                .flatten()
                .map(|parsed| parsed_hotkey_to_hold_spec(&parsed))
                .unwrap_or_default();
                self.trigger_wheel_adjust_session(target, precision, hold_keys);
                return;
            }
            _ => {}
        }

        let cursor = query_cursor_pos().unwrap_or((i32::MIN, i32::MIN));

        // Clicking a ghost (WS_EX_TRANSPARENT) window cannot focus it, so pressing the
        // ToggleClickThrough hotkey while hovering a managed click-through window rescues it
        // directly instead of applying click-through to whatever window sits behind it.
        if fg_action == ForegroundAction::ToggleClickThrough {
            if let Some(ghost_hwnd) = find_click_through_window_at_point(&self.registry, cursor) {
                debug!(
                    module = MODULE_NAME,
                    action = "rescue_click_through_under_cursor",
                    hwnd = ghost_hwnd.as_i64(),
                    "Rescuing managed click-through window directly beneath cursor"
                );
                self.handle_act_on_window(ghost_hwnd, WindowAction::ToggleClickThrough);
                return;
            }
        }

        if let Some(override_hwnd) = self
            .overlay
            .resolve_hotkey_target_override(fg_action, cursor)
        {
            debug!(
                module = MODULE_NAME,
                action = "dispatch_hotkey_target_override",
                hwnd = override_hwnd.as_i64(),
                ?fg_action,
                "Resolved smart overlay hotkey target override instead of foreground window"
            );
            if let Some(win_action) = self.map_foreground_to_window_action(fg_action) {
                self.handle_act_on_window(override_hwnd, win_action);
            }
            return;
        }

        if fg_action == ForegroundAction::ToggleSpotlight {
            let raw_fg = unsafe { GetForegroundWindow() };
            let eligible_fg = (!raw_fg.0.is_null())
                .then(|| id_from_hwnd(raw_fg))
                .filter(|&fg_hwnd| {
                    if fg_hwnd == self.wake_hwnd {
                        return false;
                    }
                    let already_managed = self.registry.entry(fg_hwnd).is_some();
                    if !already_managed && !self.is_window_allowed_by_rules(fg_hwnd) {
                        return false;
                    }
                    let fullscreen_paused =
                        self.config.general.pause_in_fullscreen && is_window_fullscreen(fg_hwnd);
                    !fullscreen_paused || already_managed
                });
            if let Err(err) = self.overlay.handle_foreground_toggle_spotlight(
                eligible_fg,
                &self.config,
                &mut self.registry,
            ) {
                warn!(
                    module = MODULE_NAME,
                    action = "foreground_toggle_spotlight",
                    fg_hwnd = eligible_fg.map(HwndId::as_i64),
                    error = %err,
                    "Failed to toggle foreground/desktop spotlight"
                );
            } else if let Some(fg_hwnd) = eligible_fg {
                self.record_remembered_state_for_window(fg_hwnd);
            }
            self.sync_timers();
            return;
        }

        if let Some(win_action) = self.map_foreground_to_window_action(fg_action) {
            let raw_fg = unsafe { GetForegroundWindow() };
            if raw_fg.0.is_null() {
                return;
            }
            let fg_hwnd = id_from_hwnd(raw_fg);
            if fg_hwnd == self.wake_hwnd {
                return;
            }

            let already_managed = self.registry.entry(fg_hwnd).is_some();
            if !already_managed && !self.is_window_allowed_by_rules(fg_hwnd) {
                debug!(
                    module = MODULE_NAME,
                    action = "skip_foreground_action_disallowed",
                    hwnd = fg_hwnd.as_i64(),
                    ?fg_action,
                    "Skipped foreground action on ineligible or rule-excluded window"
                );
                return;
            }

            let fullscreen_paused =
                self.config.general.pause_in_fullscreen && is_window_fullscreen(fg_hwnd);
            if fullscreen_paused && fg_action != ForegroundAction::ToggleTopmost && !already_managed
            {
                debug!(
                    module = MODULE_NAME,
                    action = "skip_foreground_action_fullscreen",
                    hwnd = fg_hwnd.as_i64(),
                    ?fg_action,
                    "Skipped non-topmost foreground action while fullscreen pause is active"
                );
                return;
            }

            self.handle_act_on_window(fg_hwnd, win_action);
        }
    }

    pub(super) fn handle_act_on_window(&mut self, hwnd: HwndId, action: WindowAction) {
        if hwnd.raw() == 0 || hwnd == self.wake_hwnd {
            return;
        }

        if !is_valid_window(hwnd) {
            self.handle_window_destroyed(hwnd);
            return;
        }

        let already_managed = self.registry.entry(hwnd).is_some();
        if !already_managed && !self.is_window_allowed_by_rules(hwnd) {
            debug!(
                module = MODULE_NAME,
                action = "skip_window_action_disallowed",
                hwnd = hwnd.as_i64(),
                ?action,
                "Skipped window action on ineligible or blacklisted target window"
            );
            return;
        }

        match self.execute_window_action(hwnd, action) {
            Ok(()) => {
                if !matches!(action, WindowAction::ApplyRememberedState) {
                    self.record_remembered_state_for_window(hwnd);
                }
            }
            Err(err) => {
                warn!(
                    module = MODULE_NAME,
                    action = "execute_window_action",
                    hwnd = hwnd.as_i64(),
                    ?action,
                    error = %err,
                    "Failed to execute window action on external HWND"
                );
            }
        }

        self.sync_timers();
    }

    pub(super) fn execute_window_action(&mut self, hwnd: HwndId, action: WindowAction) -> Win32Result<()> {
        match action {
            WindowAction::ToggleTopmost => {
                let effective = self
                    .registry
                    .toggle_topmost(hwnd, self.config.topmost.pause_when_maximized)?;
                let visible = effective && self.should_show_topmost_border(hwnd, &self.config);
                self.overlay
                    .sync_topmost_border(hwnd, visible, &self.config);
            }
            WindowAction::SetTopmost(enabled) => {
                let effective = self.registry.set_topmost(
                    hwnd,
                    enabled,
                    self.config.topmost.pause_when_maximized,
                )?;
                let visible = effective && self.should_show_topmost_border(hwnd, &self.config);
                self.overlay
                    .sync_topmost_border(hwnd, visible, &self.config);
            }
            WindowAction::ToggleOpacityPreset => {
                let enabled = self
                    .registry
                    .toggle_opacity_preset(hwnd, self.config.opacity.default_opacity_percent)?;
                if !enabled && self.registry.is_acrylic_mode(hwnd) {
                    let _ = self.registry.set_acrylic_mode(
                        hwnd,
                        true,
                        self.config.filters.acrylic_opacity_percent,
                    );
                }
            }
            WindowAction::AdjustOpacityPercent(delta_percent) => {
                let next_pct = self.registry.adjust_opacity_percent(hwnd, delta_percent)?;
                if next_pct >= OPACITY_MAX_PERCENT && self.registry.is_acrylic_mode(hwnd) {
                    let _ = self.registry.set_acrylic_mode(
                        hwnd,
                        true,
                        self.config.filters.acrylic_opacity_percent,
                    );
                }
            }
            WindowAction::ResetOpacity => {
                self.registry.set_opacity_alpha(hwnd, 255)?;
                if self.registry.is_acrylic_mode(hwnd) {
                    let _ = self.registry.set_acrylic_mode(
                        hwnd,
                        true,
                        self.config.filters.acrylic_opacity_percent,
                    );
                }
            }
            WindowAction::SetOpacityAlpha(alpha) => {
                self.registry.set_opacity_alpha(hwnd, alpha)?;
                if self.registry.is_acrylic_mode(hwnd)
                    && self
                        .registry
                        .entry(hwnd)
                        .is_some_and(|e| !e.opacity_enabled && !e.acrylic_host_alpha_applied)
                {
                    let _ = self.registry.set_acrylic_mode(
                        hwnd,
                        true,
                        self.config.filters.acrylic_opacity_percent,
                    );
                }
            }
            WindowAction::ToggleClickThrough => {
                self.registry.toggle_click_through(hwnd)?;
            }
            WindowAction::SetClickThrough(enabled) => {
                self.registry.set_click_through(hwnd, enabled)?;
            }
            WindowAction::TogglePip => {
                self.overlay.handle_pip_action(
                    hwnd,
                    PipOverlayAction::Toggle { crop: None },
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::TogglePipInteract => {
                self.overlay.handle_pip_action(
                    hwnd,
                    PipOverlayAction::ToggleInteract,
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::StartPipCrop => {
                self.overlay.handle_pip_action(
                    hwnd,
                    PipOverlayAction::StartCrop,
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::ToggleDark => {
                self.overlay.handle_toggle_quick_filter_or_clear(
                    hwnd,
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::SetDark(enabled) => {
                self.overlay.handle_window_filter_action(
                    hwnd,
                    WindowFilterToggleKind::SmartDark,
                    ToggleOrSet::Set(enabled),
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::ToggleWindowFilter(kind) => {
                self.overlay.handle_window_filter_action(
                    hwnd,
                    kind,
                    ToggleOrSet::Toggle,
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::SetWindowFilter(kind, enabled) => {
                self.overlay.handle_window_filter_action(
                    hwnd,
                    kind,
                    ToggleOrSet::Set(enabled),
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::SetWindowShaderEffects(effects) => {
                self.overlay.handle_set_shader_effects(
                    hwnd,
                    effects,
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::ToggleSpotlight => {
                self.overlay.handle_spotlight_action(
                    hwnd,
                    ToggleOrSet::Toggle,
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::SetSpotlight(enabled) => {
                self.overlay.handle_spotlight_action(
                    hwnd,
                    ToggleOrSet::Set(enabled),
                    &self.config,
                    &mut self.registry,
                )?;
            }
            WindowAction::ToggleAnchor => {
                self.overlay
                    .handle_anchor_toggle(hwnd, &self.config, &mut self.registry)?;
            }
            WindowAction::ApplyRememberedState => {
                if let Some(remembered) = self.find_matching_remembered_app(hwnd, false) {
                    self.apply_window_state_bundle(
                        hwnd,
                        &remembered.state,
                        self.config.app_rules.skip_click_through_on_auto_restore,
                        "manual_apply_remembered_state",
                    );
                }
            }
            WindowAction::Restore => {
                self.overlay.sync_topmost_border(hwnd, false, &self.config);
                let _ = self.overlay.handle_pip_action(
                    hwnd,
                    PipOverlayAction::Exit,
                    &self.config,
                    &mut self.registry,
                );
                let _ = self.overlay.handle_set_shader_effects(
                    hwnd,
                    WindowShaderEffects::default(),
                    &self.config,
                    &mut self.registry,
                );
                let _ = self.overlay.handle_window_filter_action(
                    hwnd,
                    WindowFilterToggleKind::Acrylic,
                    ToggleOrSet::Set(false),
                    &self.config,
                    &mut self.registry,
                );
                let _ = self.overlay.handle_spotlight_action(
                    hwnd,
                    ToggleOrSet::Set(false),
                    &self.config,
                    &mut self.registry,
                );
                if self.registry.is_manual_anchor(hwnd) {
                    let _ =
                        self.overlay
                            .handle_anchor_toggle(hwnd, &self.config, &mut self.registry);
                }
                self.registry.restore_window(hwnd)?;
            }
        }

        Ok(())
    }

    pub(super) fn handle_untop_all_windows(&mut self) {
        let affected = self.registry.untop_all_windows();
        for hwnd in affected {
            self.overlay.sync_topmost_border(hwnd, false, &self.config);
        }
        self.sync_timers();
    }

    pub(super) fn handle_batch_macro(&mut self, batch_action: BatchMacroAction) {
        if batch_action == BatchMacroAction::UntopAll {
            self.handle_untop_all_windows();
        }
        if batch_action == BatchMacroAction::ToggleAutoDimInactive {
            let mut updated = (*self.config).clone();
            updated.spotlight.auto_dim_inactive_enabled =
                !updated.spotlight.auto_dim_inactive_enabled;
            self.config = Arc::new(updated);
            self.overlay
                .on_config_updated(&self.config, &mut self.registry);
        }
        if let Err(err) =
            self.overlay
                .handle_batch_macro(batch_action, &self.config, &mut self.registry)
        {
            warn!(
                module = MODULE_NAME,
                action = "handle_batch_macro",
                ?batch_action,
                error = %err,
                "Overlay batch macro execution returned error"
            );
        }
        self.sync_timers();
    }

    pub(super) fn handle_restore_all_windows(&mut self) -> usize {
        self.pending_profile_hwnds.clear();
        self.overlay.shutdown_all(&mut self.registry);
        self.hover_animator
            .reset_all_hover_restores(&mut self.registry);
        let restored = self.registry.restore_all_windows();
        self.sync_timers();
        restored
    }


    pub(super) fn map_foreground_to_window_action(&self, fg_action: ForegroundAction) -> Option<WindowAction> {
        match fg_action {
            ForegroundAction::ToggleTopmost => Some(WindowAction::ToggleTopmost),
            ForegroundAction::ToggleOpacityPreset => Some(WindowAction::ToggleOpacityPreset),
            ForegroundAction::OpacityCoarseUp => Some(WindowAction::AdjustOpacityPercent(
                i16::from(self.config.opacity.coarse_step_percent),
            )),
            ForegroundAction::OpacityCoarseDown => Some(WindowAction::AdjustOpacityPercent(
                -i16::from(self.config.opacity.coarse_step_percent),
            )),
            ForegroundAction::OpacityFineUp => Some(WindowAction::AdjustOpacityPercent(i16::from(
                self.config.opacity.fine_step_percent,
            ))),
            ForegroundAction::OpacityFineDown => Some(WindowAction::AdjustOpacityPercent(
                -i16::from(self.config.opacity.fine_step_percent),
            )),
            ForegroundAction::OpacityReset => Some(WindowAction::ResetOpacity),
            ForegroundAction::SetOpacityAlpha(alpha) => Some(WindowAction::SetOpacityAlpha(alpha)),
            ForegroundAction::ToggleClickThrough => Some(WindowAction::ToggleClickThrough),
            ForegroundAction::TogglePip => Some(WindowAction::TogglePip),
            ForegroundAction::TogglePipInteract => Some(WindowAction::TogglePipInteract),
            ForegroundAction::StartPipCrop => Some(WindowAction::StartPipCrop),
            ForegroundAction::ToggleDark => Some(WindowAction::ToggleDark),
            ForegroundAction::TogglePaper => Some(WindowAction::ToggleWindowFilter(
                WindowFilterToggleKind::PaperTint,
            )),
            ForegroundAction::ToggleMonochrome => Some(WindowAction::ToggleWindowFilter(
                WindowFilterToggleKind::Monochrome,
            )),
            ForegroundAction::ToggleDimmer => Some(WindowAction::ToggleWindowFilter(
                WindowFilterToggleKind::Dimmer,
            )),
            ForegroundAction::ToggleAcrylic => Some(WindowAction::ToggleWindowFilter(
                WindowFilterToggleKind::Acrylic,
            )),
            ForegroundAction::ToggleSpotlight => Some(WindowAction::ToggleSpotlight),
            ForegroundAction::ToggleDesktopSpotlight
            | ForegroundAction::TriggerSpotlightPulse
            | ForegroundAction::TriggerWheelAdjust { .. } => None,
            ForegroundAction::ToggleAnchor => Some(WindowAction::ToggleAnchor),
            ForegroundAction::ApplyRememberedState => Some(WindowAction::ApplyRememberedState),
        }
    }

}
