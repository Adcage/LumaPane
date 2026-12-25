use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc};
use std::time::Instant;

use lumapane_core::{
    AppConfig, CompiledAppRules, HotkeyModifiers, HwndId, KernelCommand,
    ManagedWindowProfileSnapshot, OverlayConfigMutation, ACRYLIC_BLUR_RADIUS_MAX_PX,
    ACRYLIC_BLUR_RADIUS_MIN_PX, ACRYLIC_OPACITY_MAX_PERCENT, ACRYLIC_OPACITY_MIN_PERCENT,
    DIMMER_LEVEL_MAX, DIMMER_LEVEL_MIN, PAPER_WARMTH_MAX, PAPER_WARMTH_MIN, SPOTLIGHT_BAND_HEIGHT_MAX_PX,
    SPOTLIGHT_BAND_HEIGHT_MIN_PX, SPOTLIGHT_CIRCLE_RADIUS_MAX_PX, SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
    SPOTLIGHT_DIM_OPACITY_MAX_PERCENT, SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
};
use tracing::{trace, warn};
use windows::core::Error as WinError;
use windows::Win32::UI::WindowsAndMessaging::{
    KillTimer,
    PostQuitMessage, SetTimer,
    EVENT_OBJECT_CREATE, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART,
};

use crate::dpi::hwnd_from_id;
use crate::hook::WinEventNotification;
use crate::hover_timer::{HoverOpacityAnimator, HOVER_ANIM_INTERVAL_MS, HOVER_POLL_INTERVAL_MS};
use crate::registry::{
    alpha_to_percent,
    WindowStateRegistry,
};
use crate::window::{
    is_screenshot_capture_window, is_valid_window, is_window_fullscreen, is_window_visible,
};

use super::pump::{query_cursor_pos, set_win32_timer_state, PendingKernelEvent};
use super::wheel_input::{compile_modifier_wheel_bindings, ModifierWheelBinding};
use super::{
    MODULE_NAME, OverlayConfigMutationCallback, OverlayController, RememberedAppStateCallback,
    TIMER_ID_HOVER_ANIM, TIMER_ID_HOVER_POLL, TIMER_ID_MODIFIER_WHEEL_ARM, TIMER_ID_UI_PERIODIC,
    UI_HIGH_FREQ_INTERVAL_MS, UI_PERIODIC_INTERVAL_MS,
};

pub(super) struct KernelRuntime {
    pub(super) wake_hwnd: HwndId,
    pub(super) excluded_pid: Option<u32>,
    pub(super) config: Arc<AppConfig>,
    pub(super) compiled_rules: CompiledAppRules,
    pub(super) registry: WindowStateRegistry,
    pub(super) hover_animator: HoverOpacityAnimator,
    pub(super) overlay: Box<dyn OverlayController>,
    pub(super) on_overlay_config_mutation: Option<OverlayConfigMutationCallback>,
    pub(super) on_remembered_app_state_changed: Option<RememberedAppStateCallback>,
    pub(super) cmd_rx: mpsc::Receiver<KernelCommand>,
    pub(super) start_instant: Instant,
    pub(super) hover_poll_timer_active: bool,
    pub(super) hover_anim_timer_active: bool,
    pub(super) ui_periodic_timer_active: bool,
    pub(super) ui_periodic_interval_ms: u32,
    pub(super) modifier_wheel_bindings: Vec<ModifierWheelBinding>,
    pub(super) modifier_wheel_raw_registered: bool,
    pub(super) modifier_wheel_suspended: bool,
    pub(super) modifier_wheel_arm_timer_active: bool,
    pub(super) pending_modifier_wheel_arm: Option<ModifierWheelBinding>,
    pub(super) modifier_wheel_other_key_down: bool,
    pub(super) modifier_wheel_toggle_candidate: Option<ModifierWheelBinding>,
    pub(super) last_triggered_modifier_chord: Option<HotkeyModifiers>,
    pub(super) pending_profile_hwnds: HashMap<HwndId, u64>,
    pub(super) auto_applied_hwnds: HashSet<HwndId>,
    pub(super) shutting_down: bool,
    pub(super) shutdown_cleaned_up: bool,
    pub(super) shutdown_acks: Vec<mpsc::SyncSender<()>>,
}

impl KernelRuntime {
    pub(super) fn monotonic_ms(&self) -> u64 {
        u64::try_from(self.start_instant.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    pub(super) fn dispatch_event(&mut self, event: PendingKernelEvent) {
        if self.shutting_down {
            return;
        }

        match event {
            PendingKernelEvent::WakeCommands => self.drain_commands(),
            PendingKernelEvent::Timer(timer_id) => self.handle_timer(timer_id),
            PendingKernelEvent::WinEvent(notification) => self.handle_win_event(notification),
            PendingKernelEvent::RawKey { vkey, is_up } => self.handle_raw_key(vkey, is_up),
        }
    }

    pub(super) fn drain_commands(&mut self) {
        while !self.shutting_down {
            let Ok(cmd) = self.cmd_rx.try_recv() else {
                break;
            };
            self.handle_command(cmd);
        }
    }

    pub(super) fn handle_command(&mut self, cmd: KernelCommand) {
        match cmd {
            KernelCommand::UpdateConfig(new_cfg) => self.handle_update_config(new_cfg),
            KernelCommand::ActOnForeground(fg_action) => self.handle_act_on_foreground(fg_action),
            KernelCommand::ActOnWindow { hwnd, action } => self.handle_act_on_window(hwnd, action),
            KernelCommand::RunBatchMacro(batch_action) => self.handle_batch_macro(batch_action),
            KernelCommand::UntopAllWindows => self.handle_untop_all_windows(),
            KernelCommand::RestoreAllWindows(reply_tx) => {
                let restored = self.handle_restore_all_windows();
                if let Some(tx) = reply_tx {
                    let _ = tx.send(restored);
                }
            }
            KernelCommand::QueryRuntimeStats(reply_tx) => {
                let mut stats = self.registry.stats();
                self.overlay.fill_overlay_stats(&mut stats);
                let _ = reply_tx.send(stats);
            }
            KernelCommand::QueryManagedProfiles(reply_tx) => {
                let mut snapshots: HashMap<HwndId, ManagedWindowProfileSnapshot> = HashMap::new();
                for entry in self.registry.entries() {
                    let opacity_percent = if entry.opacity_enabled && entry.target_alpha < 255 {
                        Some(alpha_to_percent(entry.target_alpha))
                    } else {
                        None
                    };
                    snapshots.insert(
                        entry.hwnd,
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
                snapshots.retain(|_, snap| {
                    snap.topmost
                        || snap.opacity_percent.is_some()
                        || snap.click_through
                        || snap.shader_effects.is_any_active()
                        || snap.acrylic_mode
                        || snap.spotlight_enabled
                        || snap.pip_crop_norm.is_some()
                });
                let _ = reply_tx.send(snapshots);
            }
            KernelCommand::SetModifierWheelSuspended(suspended) => {
                self.modifier_wheel_suspended = suspended;
                if suspended {
                    self.cancel_modifier_wheel_arm();
                    self.modifier_wheel_toggle_candidate = None;
                    self.last_triggered_modifier_chord = None;
                }
                self.sync_modifier_wheel_raw_input();
            }
            KernelCommand::Shutdown(ack_tx) => {
                self.shutting_down = true;
                self.shutdown_acks.push(ack_tx);
                self.perform_shutdown_cleanup();
                unsafe {
                    PostQuitMessage(0);
                }
            }
        }
    }

    pub(super) fn perform_shutdown_cleanup(&mut self) {
        if self.shutdown_cleaned_up {
            return;
        }
        self.shutdown_cleaned_up = true;
        self.shutting_down = true;

        self.kill_all_timers();
        self.unregister_modifier_wheel_raw_input();
        self.pending_profile_hwnds.clear();
        self.auto_applied_hwnds.clear();
        self.overlay.shutdown_all(&mut self.registry);
        self.hover_animator
            .reset_all_hover_restores(&mut self.registry);
        let _ = self.registry.restore_all_windows();
    }

    pub(super) fn handle_update_config(&mut self, new_cfg: Arc<AppConfig>) {
        match CompiledAppRules::compile(&new_cfg.app_rules) {
            Ok(compiled) => {
                self.compiled_rules = compiled;
            }
            Err(err) => {
                warn!(
                    module = MODULE_NAME,
                    action = "update_config_compile_rules",
                    error = %err,
                    "Failed to compile updated app rules; keeping previous rule engine"
                );
            }
        }

        if !new_cfg.opacity.restore_on_mouse_hover && self.config.opacity.restore_on_mouse_hover {
            self.hover_animator
                .reset_all_hover_restores(&mut self.registry);
        }

        let topmost_hwnds: Vec<HwndId> = self
            .registry
            .entries()
            .filter(|entry| entry.topmost_enabled)
            .map(|entry| entry.hwnd)
            .collect();

        for hwnd in topmost_hwnds {
            if !is_valid_window(hwnd) {
                self.handle_window_destroyed(hwnd);
                continue;
            }
            let _ = self
                .registry
                .on_window_maximize_check(hwnd, new_cfg.topmost.pause_when_maximized);
            let visible = self.should_show_topmost_border(hwnd, &new_cfg);
            self.overlay.sync_topmost_border(hwnd, visible, &new_cfg);
        }

        if new_cfg.filters.acrylic_opacity_percent != self.config.filters.acrylic_opacity_percent {
            self.sync_live_acrylic_host_opacity(new_cfg.filters.acrylic_opacity_percent);
        }

        self.config = new_cfg;
        self.modifier_wheel_bindings = compile_modifier_wheel_bindings(&self.config);
        self.cancel_modifier_wheel_arm();
        self.modifier_wheel_toggle_candidate = None;
        self.last_triggered_modifier_chord = None;
        self.sync_modifier_wheel_raw_input();
        self.overlay
            .on_config_updated(&self.config, &mut self.registry);
        self.sync_timers();
    }

    pub(super) fn sync_live_acrylic_host_opacity(&mut self, acrylic_opacity_percent: u8) {
        let acrylic_hwnds: Vec<HwndId> = self
            .registry
            .entries()
            .filter(|entry| {
                entry.acrylic_mode && entry.acrylic_host_alpha_applied && !entry.opacity_enabled
            })
            .map(|entry| entry.hwnd)
            .collect();

        for hwnd in acrylic_hwnds {
            if let Err(err) = self
                .registry
                .update_acrylic_opacity_if_applied(hwnd, acrylic_opacity_percent)
            {
                warn!(
                    module = MODULE_NAME,
                    action = "sync_live_acrylic_host_opacity",
                    hwnd = hwnd.as_i64(),
                    error = %err,
                    "Failed to update live Acrylic host alpha"
                );
            }
        }
    }


    pub(super) fn handle_timer(&mut self, timer_id: usize) {
        let now_ms = self.monotonic_ms();
        match timer_id {
            TIMER_ID_HOVER_POLL => {
                let suppressed = self.overlay.opacity_hover_suppressed_hwnd();
                self.hover_animator.poll_with_suppression(
                    now_ms,
                    self.config.opacity.hover_fade_duration_ms,
                    suppressed,
                    &mut self.registry,
                );
                self.sync_timers();
            }
            TIMER_ID_HOVER_ANIM => {
                self.hover_animator
                    .tick_animations(now_ms, &mut self.registry);
                self.sync_timers();
            }
            TIMER_ID_UI_PERIODIC => {
                self.apply_due_saved_profiles(now_ms);

                let high_freq = self.overlay.needs_high_freq_ui_tick();
                if high_freq {
                    let cursor = query_cursor_pos().unwrap_or((i32::MIN, i32::MIN));
                    self.overlay.on_high_freq_cursor_tick(
                        now_ms,
                        cursor,
                        &self.config,
                        &mut self.registry,
                    );
                }

                let periodic = self
                    .overlay
                    .needs_periodic_ui_tick(&self.config, &self.registry);

                if periodic || high_freq {
                    let actions = if periodic {
                        self.overlay
                            .on_periodic_ui_tick(now_ms, &self.config, &mut self.registry)
                    } else {
                        Vec::new()
                    };
                    let config_mutations = self.overlay.drain_config_mutations();
                    if !config_mutations.is_empty() {
                        let mut updated = (*self.config).clone();
                        let mut acrylic_opacity_changed: Option<u8> = None;
                        for mutation in &config_mutations {
                            match *mutation {
                                OverlayConfigMutation::SetPipHideOriginal(hide) => {
                                    updated.pip.hide_original_window = hide;
                                }
                                OverlayConfigMutation::SetSpotlightCircleRadius(radius) => {
                                    updated.spotlight.circle_radius_px = radius.clamp(
                                        SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
                                        SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
                                    );
                                }
                                OverlayConfigMutation::SetSpotlightBandHeight(height) => {
                                    updated.spotlight.band_height_px = height.clamp(
                                        SPOTLIGHT_BAND_HEIGHT_MIN_PX,
                                        SPOTLIGHT_BAND_HEIGHT_MAX_PX,
                                    );
                                }
                                OverlayConfigMutation::SetSpotlightDimOpacity(opacity) => {
                                    updated.spotlight.dim_opacity_percent = opacity.clamp(
                                        SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
                                        SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
                                    );
                                }
                                OverlayConfigMutation::SetSpotlightScope(scope) => {
                                    updated.spotlight.default_scope = scope;
                                }
                                OverlayConfigMutation::SetSpotlightShape(shape) => {
                                    updated.spotlight.default_shape = shape;
                                }
                                OverlayConfigMutation::SetPaperWarmth(warmth) => {
                                    updated.filters.paper_warmth =
                                        warmth.clamp(PAPER_WARMTH_MIN, PAPER_WARMTH_MAX);
                                }
                                OverlayConfigMutation::SetDimmerLevel(level) => {
                                    updated.filters.dimmer_level =
                                        level.clamp(DIMMER_LEVEL_MIN, DIMMER_LEVEL_MAX);
                                }
                                OverlayConfigMutation::SetAcrylicOpacity(opacity) => {
                                    let clamped = opacity.clamp(
                                        ACRYLIC_OPACITY_MIN_PERCENT,
                                        ACRYLIC_OPACITY_MAX_PERCENT,
                                    );
                                    updated.filters.acrylic_opacity_percent = clamped;
                                    acrylic_opacity_changed = Some(clamped);
                                }
                                OverlayConfigMutation::SetAcrylicBlurRadius(radius) => {
                                    updated.filters.acrylic_blur_radius = radius.clamp(
                                        ACRYLIC_BLUR_RADIUS_MIN_PX,
                                        ACRYLIC_BLUR_RADIUS_MAX_PX,
                                    );
                                }
                            }
                        }
                        self.config = Arc::new(updated);
                        if let Some(acrylic_pct) = acrylic_opacity_changed {
                            self.sync_live_acrylic_host_opacity(acrylic_pct);
                        }
                        self.overlay
                            .on_config_updated(&self.config, &mut self.registry);
                        if let Some(ref callback) = self.on_overlay_config_mutation {
                            for mutation in config_mutations {
                                callback(mutation);
                            }
                        }
                    }
                    for (hwnd, action) in actions {
                        self.handle_act_on_window(hwnd, action);
                    }
                }

                self.sync_timers();
            }
            TIMER_ID_MODIFIER_WHEEL_ARM => {
                self.handle_modifier_wheel_arm_timer();
            }
            _ => {}
        }
    }

    pub(super) fn handle_win_event(&mut self, notification: WinEventNotification) {
        let hwnd = notification.hwnd;
        if hwnd.raw() == 0 || hwnd == self.wake_hwnd {
            return;
        }

        match notification.event {
            EVENT_SYSTEM_FOREGROUND => {
                if self.config.general.allow_screen_capture && is_screenshot_capture_window(hwnd) {
                    trace!(
                        module = MODULE_NAME,
                        action = "ignore_screenshot_foreground",
                        hwnd = hwnd.as_i64(),
                        "Preserved active overlays while screenshot capture overlay is foreground"
                    );
                    return;
                }
                let fullscreen_active =
                    self.config.general.pause_in_fullscreen && is_window_fullscreen(hwnd);
                let fg_hwnd = if self.is_window_allowed_by_rules(hwnd) {
                    Some(hwnd)
                } else {
                    None
                };
                self.overlay.on_foreground_changed(
                    fg_hwnd,
                    fullscreen_active,
                    &self.config,
                    &mut self.registry,
                );
                self.sync_timers();
            }
            EVENT_OBJECT_LOCATIONCHANGE => {
                let is_managed = self.registry.entry(hwnd).is_some();
                if is_managed {
                    if let Ok(Some(_)) = self
                        .registry
                        .on_window_maximize_check(hwnd, self.config.topmost.pause_when_maximized)
                    {
                        let visible = self.should_show_topmost_border(hwnd, &self.config);
                        self.overlay
                            .sync_topmost_border(hwnd, visible, &self.config);
                    }
                    self.overlay
                        .on_window_location_changed(hwnd, &self.config, &mut self.registry);
                } else if self.is_window_allowed_by_rules(hwnd) {
                    self.overlay
                        .on_window_location_changed(hwnd, &self.config, &mut self.registry);
                }
            }
            EVENT_SYSTEM_MINIMIZESTART | EVENT_SYSTEM_MINIMIZEEND => {
                self.sync_managed_visibility_and_notify(hwnd);
                self.sync_timers();
            }
            EVENT_OBJECT_HIDE => {
                self.pending_profile_hwnds.remove(&hwnd);
                self.sync_managed_visibility_and_notify(hwnd);
                self.sync_timers();
            }
            EVENT_OBJECT_SHOW => {
                self.sync_managed_visibility_and_notify(hwnd);
                self.try_schedule_saved_profile(hwnd);
                self.sync_timers();
            }
            EVENT_OBJECT_CREATE => {
                if is_window_visible(hwnd) {
                    self.try_schedule_saved_profile(hwnd);
                    self.sync_timers();
                }
            }
            EVENT_OBJECT_DESTROY => {
                self.handle_window_destroyed(hwnd);
            }
            _ => {
                trace!(
                    module = MODULE_NAME,
                    action = "unhandled_win_event",
                    event = notification.event,
                    hwnd = hwnd.as_i64()
                );
            }
        }
    }

    pub(super) fn sync_managed_visibility_and_notify(&mut self, hwnd: HwndId) {
        if self.registry.entry(hwnd).is_some() {
            let _ = self
                .registry
                .on_window_maximize_check(hwnd, self.config.topmost.pause_when_maximized);
            if self
                .registry
                .entry(hwnd)
                .is_some_and(|entry| entry.topmost_enabled)
            {
                let visible = self.should_show_topmost_border(hwnd, &self.config);
                self.overlay
                    .sync_topmost_border(hwnd, visible, &self.config);
            }
            self.overlay.on_window_visibility_or_minimize_changed(
                hwnd,
                &self.config,
                &mut self.registry,
            );
        } else if self.is_non_excluded_root_window(hwnd) {
            self.overlay.on_window_visibility_or_minimize_changed(
                hwnd,
                &self.config,
                &mut self.registry,
            );
        }
    }

    pub(super) fn handle_window_destroyed(&mut self, hwnd: HwndId) {
        self.pending_profile_hwnds.remove(&hwnd);
        self.auto_applied_hwnds.remove(&hwnd);
        let removed = self.registry.on_window_destroyed(hwnd);
        self.overlay
            .on_window_destroyed(hwnd, &self.config, &mut self.registry);
        if removed {
            self.sync_timers();
        }
    }

    pub(super) fn sync_timers(&mut self) {
        if self.shutting_down {
            self.kill_all_timers();
            return;
        }

        let raw_wake = hwnd_from_id(self.wake_hwnd);

        let want_hover_poll = HoverOpacityAnimator::needs_polling_timer(
            &self.registry,
            self.config.opacity.restore_on_mouse_hover,
        );
        let want_hover_anim = self.hover_animator.has_active_animations();
        let want_high_freq = self.overlay.needs_high_freq_ui_tick();
        let want_ui_periodic = !self.pending_profile_hwnds.is_empty()
            || want_high_freq
            || self
                .overlay
                .needs_periodic_ui_tick(&self.config, &self.registry);
        let desired_ui_interval = if want_high_freq {
            UI_HIGH_FREQ_INTERVAL_MS
        } else {
            UI_PERIODIC_INTERVAL_MS
        };

        set_win32_timer_state(
            raw_wake,
            TIMER_ID_HOVER_POLL,
            HOVER_POLL_INTERVAL_MS,
            &mut self.hover_poll_timer_active,
            want_hover_poll,
        );
        set_win32_timer_state(
            raw_wake,
            TIMER_ID_HOVER_ANIM,
            HOVER_ANIM_INTERVAL_MS,
            &mut self.hover_anim_timer_active,
            want_hover_anim,
        );
        if want_ui_periodic {
            if !self.ui_periodic_timer_active || self.ui_periodic_interval_ms != desired_ui_interval
            {
                let res = unsafe { SetTimer(raw_wake, TIMER_ID_UI_PERIODIC, desired_ui_interval, None) };
                if res != 0 {
                    self.ui_periodic_timer_active = true;
                    self.ui_periodic_interval_ms = desired_ui_interval;
                } else {
                    let err = WinError::from_win32();
                    warn!(
                        module = MODULE_NAME,
                        action = "set_timer_failed",
                        timer_id = TIMER_ID_UI_PERIODIC,
                        interval_ms = desired_ui_interval,
                        error = %err,
                        "Failed to start or adjust Win32 UI periodic timer"
                    );
                }
            }
        } else if self.ui_periodic_timer_active {
            let _ = unsafe { KillTimer(raw_wake, TIMER_ID_UI_PERIODIC) };
            self.ui_periodic_timer_active = false;
            self.ui_periodic_interval_ms = 0;
        }
    }

    pub(super) fn kill_all_timers(&mut self) {
        let raw_wake = hwnd_from_id(self.wake_hwnd);
        set_win32_timer_state(
            raw_wake,
            TIMER_ID_HOVER_POLL,
            HOVER_POLL_INTERVAL_MS,
            &mut self.hover_poll_timer_active,
            false,
        );
        set_win32_timer_state(
            raw_wake,
            TIMER_ID_HOVER_ANIM,
            HOVER_ANIM_INTERVAL_MS,
            &mut self.hover_anim_timer_active,
            false,
        );
        if self.ui_periodic_timer_active {
            let _ = unsafe { KillTimer(raw_wake, TIMER_ID_UI_PERIODIC) };
            self.ui_periodic_timer_active = false;
            self.ui_periodic_interval_ms = 0;
        }
        self.cancel_modifier_wheel_arm();
    }

}
