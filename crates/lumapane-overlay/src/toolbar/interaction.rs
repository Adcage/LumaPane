use lumapane_core::{
    AppConfig, HwndId, RectI32,
    SpotlightScope, SpotlightShape, ToolbarButtonId,
    WindowAction, WindowFilterToggleKind, WindowShaderEffects, ACRYLIC_BLUR_RADIUS_MAX_PX,
    ACRYLIC_BLUR_RADIUS_MIN_PX, ACRYLIC_OPACITY_MAX_PERCENT, ACRYLIC_OPACITY_MIN_PERCENT,
    PAPER_WARMTH_MAX, PAPER_WARMTH_MIN, SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
    SPOTLIGHT_CIRCLE_RADIUS_MIN_PX, SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
    SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
};
use lumapane_win32::{
    get_dpi_for_hwnd, get_extended_frame_bounds, is_window_maximized, percent_to_alpha,
    scale_dip_to_px, Win32Error, Win32Result,
    WindowStateRegistry,
};

use crate::d2d::D2dContext;
use crate::layered_hwnd::{
    LayeredInputEvent, LayeredSurfaceWindow,
    OverlayMouseButton,
};

use super::layout::*;
use super::probe::*;
use super::types::*;
use super::HoverToolbarOverlay;

impl HoverToolbarOverlay {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn advance_clickable_cue(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        left_button_down: bool,
        target_hwnd: HwndId,
        candidates: &[HwndId],
        visible_buttons: &[ToolbarButtonId],
        config: &AppConfig,
        registry: &WindowStateRegistry,
        extra_state_fn: &mut impl FnMut(HwndId) -> OverlayFeatureFlags,
        out_commands: &mut Vec<ToolbarCommand>,
    ) -> Win32Result<bool> {
        let target_bounds = match get_extended_frame_bounds(target_hwnd) {
            Ok(b) => b,
            Err(Win32Error::InvalidWindow(_)) => {
                self.clear_clickable_cue_state();
                let _ = self.hide_trigger_indicator_handle();
                return Ok(false);
            }
            Err(err) => return Err(err),
        };
        let trigger_zone =
            match compute_trigger_hotzone(target_hwnd, config.hover_toolbar.trigger_mode) {
            Ok(z) => z,
            Err(Win32Error::InvalidWindow(_)) => {
                self.clear_clickable_cue_state();
                let _ = self.hide_trigger_indicator_handle();
                return Ok(false);
            }
            Err(err) => return Err(err),
        };
        let dpi = get_dpi_for_hwnd(target_hwnd);
        let work_rect = query_work_rect_for_target(target_hwnd);
        let is_maximized = is_window_maximized(target_hwnd);
        let prev_offset_x = self
            .cue_anchor_offset_x
            .unwrap_or(cursor_screen.0.saturating_sub(target_bounds.left));
        let prev_anchor_cx = target_bounds.left.saturating_add(prev_offset_x);
        let prev_cue_rect = compute_clickable_cue_rect(
            target_bounds,
            trigger_zone,
            work_rect,
            prev_anchor_cx,
            is_maximized,
            dpi,
        );
        let cue_w = prev_cue_rect.width().max(1);
        let cue_h = prev_cue_rect.height().max(1);

        // Drain input events from the clickable pull-down cue first so a real click never gets
        // swallowed by the `left_button_down` resize-drag guard.
        let cue_events = self
            .trigger_indicator_window
            .as_ref()
            .map(LayeredSurfaceWindow::drain_input_events)
            .unwrap_or_default();
        let mut clicked = false;
        for event in cue_events {
            match event {
                LayeredInputEvent::MouseDown {
                    button: OverlayMouseButton::Left,
                    x,
                    y,
                } => {
                    self.cue_pressed = x >= 0 && x < cue_w && y >= 0 && y < cue_h;
                }
                LayeredInputEvent::MouseUp {
                    button: OverlayMouseButton::Left,
                    x,
                    y,
                } => {
                    let was_pressed = self.cue_pressed;
                    self.cue_pressed = false;
                    if was_pressed && x >= 0 && x < cue_w && y >= 0 && y < cue_h {
                        clicked = true;
                    }
                }
                LayeredInputEvent::MouseLeave | LayeredInputEvent::CaptureLost => {
                    self.cue_pressed = false;
                }
                LayeredInputEvent::MouseWheel { delta, .. } => {
                    if config.wheel_adjust.enabled
                        && config.wheel_adjust.top_edge_cue_wheel_opacity
                        && delta != 0
                    {
                        let notches = (i32::from(delta) / 120)
                            .clamp(-10, 10)
                            .max(if delta > 0 { 1 } else { -10 })
                            .min(if delta < 0 { -1 } else { 10 });
                        let step = i32::from(
                            config
                                .wheel_adjust
                                .item_for(lumapane_core::WheelAdjustTarget::Opacity)
                                .coarse_step
                                .max(1),
                        );
                        let delta_pct = (notches * step).clamp(-100, 100) as i16;
                        if delta_pct != 0 {
                            out_commands.push(ToolbarCommand::Window {
                                hwnd: target_hwnd,
                                action: WindowAction::AdjustOpacityPercent(delta_pct),
                            });
                        }
                    }
                }
                LayeredInputEvent::MouseMove { .. }
                | LayeredInputEvent::MouseDown { .. }
                | LayeredInputEvent::MouseUp { .. }
                | LayeredInputEvent::Timer { .. }
                | LayeredInputEvent::HotKey { .. } => {}
            }
        }

        if clicked {
            let locked_cx = prev_cue_rect.left.saturating_add(prev_cue_rect.width() / 2);
            self.clear_clickable_cue_state();
            let _ = self.hide_trigger_indicator_handle();
            self.dwell_target = None;
            self.dwell_started_ms = None;
            self.active_target = Some(target_hwnd);
            self.expanded = true;
            self.expanded_anchor_offset_x = Some(locked_cx.saturating_sub(target_bounds.left));
            self.expanded_trigger_rect = Some(prev_cue_rect);
            self.leave_started_ms = None;
            self.active_subpanel = None;
            self.subpanel_grace_started_ms = None;

            let overlay_flags = extra_state_fn(target_hwnd);
            self.last_overlay_flags = overlay_flags;
            let live_state = ToolbarTargetState::from_registry_and_overlays(
                target_hwnd,
                config,
                registry,
                overlay_flags,
            );
            self.sync_expanded_surfaces(
                d2d,
                now_ms,
                cursor_screen,
                target_hwnd,
                trigger_zone,
                visible_buttons,
                &live_state,
                config,
            )?;
            return Ok(true);
        }

        let (cx, cy) = cursor_screen;
        let bridge_pad = scale_dip_to_px(SAFE_BRIDGE_MARGIN_DIP, dpi).max(1);
        let in_top_glide_band = trigger_zone.contains_point(cx, cy)
            || (cx >= trigger_zone.left
                && cx <= trigger_zone.right
                && cy >= trigger_zone.top
                && cy <= prev_cue_rect.bottom);
        let in_cue_direct_prev = prev_cue_rect.contains_point(cx, cy);

        // If the user begins holding the primary mouse button outside the cue (e.g. resizing the
        // window edge), collapse the cue immediately so window dragging/resizing stays unobstructed.
        if left_button_down && !self.cue_pressed && !in_cue_direct_prev {
            self.clear_clickable_cue_state();
            let _ = self.hide_trigger_indicator_handle();
            return Ok(true);
        }

        // If an upper opaque window (e.g. a topmost floating sticker or tool window) covers the
        // cursor above `target_hwnd`, collapse the cue instead of drawing over it.
        if !self.cue_pressed
            && !in_cue_direct_prev
            && is_target_occluded_at_cursor(target_hwnd, cursor_screen, registry)
        {
            self.clear_clickable_cue_state();
            let _ = self.hide_trigger_indicator_handle();
            return Ok(false);
        }

        // If cursor moved directly into another higher-priority candidate window's top edge,
        // hand off immediately without waiting for leave grace.
        if !in_top_glide_band && !self.cue_pressed {
            if let Some(&first_candidate) = candidates.first() {
                if first_candidate != target_hwnd {
                    if let Ok(other_zone) = compute_trigger_hotzone(
                        first_candidate,
                        config.hover_toolbar.trigger_mode,
                    ) {
                        if other_zone.contains_point(cx, cy) {
                            self.clear_clickable_cue_state();
                            let _ = self.hide_trigger_indicator_handle();
                            return Ok(false);
                        }
                    }
                }
            }
        }

        if in_top_glide_band {
            let dt_ms = self
                .cue_last_tick_ms
                .map_or(u64::MAX, |prev| now_ms.saturating_sub(prev));
            self.cue_last_tick_ms = Some(now_ms);

            let desired_rect = compute_clickable_cue_rect(
                target_bounds,
                trigger_zone,
                work_rect,
                cx,
                is_maximized,
                dpi,
            );
            let desired_cx = desired_rect.left.saturating_add(desired_rect.width() / 2) as f32;
            let next_cx_f32 = if self.cue_pressed {
                self.cue_display_x.unwrap_or(prev_anchor_cx as f32)
            } else {
                let current_x = self.cue_display_x.unwrap_or(prev_anchor_cx as f32);
                smooth_cue_x(current_x, desired_cx, dt_ms)
            };
            self.cue_display_x = Some(next_cx_f32);
            let next_cx = next_cx_f32.round() as i32;
            let next_cue_rect = compute_clickable_cue_rect(
                target_bounds,
                trigger_zone,
                work_rect,
                next_cx,
                is_maximized,
                dpi,
            );
            let actual_cx = next_cue_rect.left.saturating_add(next_cue_rect.width() / 2);
            self.cue_anchor_offset_x = Some(actual_cx.saturating_sub(target_bounds.left));
            self.cue_leave_started_ms = None;
            self.cue_hovered = next_cue_rect.contains_point(cx, cy);
            self.show_clickable_top_edge_cue(
                d2d,
                target_hwnd,
                next_cue_rect,
                dpi,
                &config.hover_toolbar,
                self.cue_hovered,
                self.cue_pressed,
            )?;
            return Ok(true);
        }

        let in_cue_safe =
            self.cue_pressed || expand_rect(prev_cue_rect, bridge_pad).contains_point(cx, cy);
        if in_cue_safe {
            self.cue_last_tick_ms = Some(now_ms);
            self.cue_leave_started_ms = None;
            self.cue_hovered = in_cue_direct_prev;
            self.show_clickable_top_edge_cue(
                d2d,
                target_hwnd,
                prev_cue_rect,
                dpi,
                &config.hover_toolbar,
                self.cue_hovered,
                self.cue_pressed,
            )?;
            return Ok(true);
        }

        let leave_start = *self.cue_leave_started_ms.get_or_insert(now_ms);
        if now_ms.saturating_sub(leave_start) >= CUE_LEAVE_GRACE_MS {
            self.clear_clickable_cue_state();
            let _ = self.hide_trigger_indicator_handle();
            self.evaluate_collapsed_trigger(
                d2d,
                now_ms,
                cursor_screen,
                left_button_down,
                candidates,
                visible_buttons,
                config,
                registry,
                extra_state_fn,
            )?;
            return Ok(true);
        }

        self.cue_last_tick_ms = Some(now_ms);
        self.cue_hovered = false;
        self.show_clickable_top_edge_cue(
            d2d,
            target_hwnd,
            prev_cue_rect,
            dpi,
            &config.hover_toolbar,
            false,
            self.cue_pressed,
        )?;
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn evaluate_collapsed_trigger(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        left_button_down: bool,
        candidates: &[HwndId],
        visible_buttons: &[ToolbarButtonId],
        config: &AppConfig,
        registry: &WindowStateRegistry,
        extra_state_fn: &mut impl FnMut(HwndId) -> OverlayFeatureFlags,
    ) -> Win32Result<()> {
        // Suppress triggering while the user is actively dragging/resizing a window with LMB held.
        if left_button_down {
            self.dwell_target = None;
            self.dwell_started_ms = None;
            self.indicator_screen_rect = None;
            let _ = self.hide_trigger_indicator_handle();
            return Ok(());
        }

        let (cx, cy) = cursor_screen;
        let mut matched: Option<(HwndId, RectI32)> = None;

        // Check existing dwell target first so active dwell does not jitter between overlapping zones.
        if let Some(existing_dwell) = self.dwell_target {
            if candidates.contains(&existing_dwell) {
                if let Ok(zone) =
                    compute_trigger_hotzone(existing_dwell, config.hover_toolbar.trigger_mode)
                {
                    if zone.contains_point(cx, cy)
                        && !is_target_occluded_at_cursor(existing_dwell, cursor_screen, registry)
                    {
                        matched = Some((existing_dwell, zone));
                    }
                }
            }
        }

        if matched.is_none() {
            for &candidate in candidates {
                if let Ok(zone) =
                    compute_trigger_hotzone(candidate, config.hover_toolbar.trigger_mode)
                {
                    if zone.contains_point(cx, cy)
                        && !is_target_occluded_at_cursor(candidate, cursor_screen, registry)
                    {
                        matched = Some((candidate, zone));
                        break;
                    }
                }
            }
        }

        let Some((target_hwnd, trigger_zone)) = matched else {
            self.dwell_target = None;
            self.dwell_started_ms = None;
            self.indicator_screen_rect = None;
            let _ = self.hide_trigger_indicator_handle();
            return Ok(());
        };

        // In clickable top-edge cue modes (`TopEdgeClick` and `CenterArrow`), immediately reveal
        // the silky-gliding pull-down cue block at the pointer's horizontal position; clicking
        // the cue expands the full toolbar capsule beneath it.
        if uses_clickable_top_edge_cue(config.hover_toolbar.trigger_mode) {
            let target_bounds = match get_extended_frame_bounds(target_hwnd) {
                Ok(b) => b,
                Err(Win32Error::InvalidWindow(_)) => {
                    self.dwell_target = None;
                    self.dwell_started_ms = None;
                    return Ok(());
                }
                Err(err) => return Err(err),
            };
            let dpi = get_dpi_for_hwnd(target_hwnd);
            let work_rect = query_work_rect_for_target(target_hwnd);
            let cue_rect = compute_clickable_cue_rect(
                target_bounds,
                trigger_zone,
                work_rect,
                cursor_screen.0,
                is_window_maximized(target_hwnd),
                dpi,
            );
            let cue_center_x = cue_rect.left.saturating_add(cue_rect.width() / 2);

            self.dwell_target = None;
            self.dwell_started_ms = None;
            self.cue_target = Some(target_hwnd);
            self.cue_anchor_offset_x = Some(cue_center_x.saturating_sub(target_bounds.left));
            self.cue_display_x = Some(cue_center_x as f32);
            self.cue_last_tick_ms = Some(now_ms);
            self.cue_leave_started_ms = None;
            self.cue_pressed = false;
            self.cue_hovered = cue_rect.contains_point(cx, cy);
            self.show_clickable_top_edge_cue(
                d2d,
                target_hwnd,
                cue_rect,
                dpi,
                &config.hover_toolbar,
                self.cue_hovered,
                false,
            )?;
            return Ok(());
        }

        let delay_ms = u64::from(config.hover_toolbar.hover_delay_ms);
        let dwell_start = if self.dwell_target == Some(target_hwnd) {
            *self.dwell_started_ms.get_or_insert(now_ms)
        } else {
            self.dwell_target = Some(target_hwnd);
            self.dwell_started_ms = Some(now_ms);
            now_ms
        };

        if delay_ms > 0 && now_ms.saturating_sub(dwell_start) < delay_ms {
            self.indicator_screen_rect = None;
            let _ = self.hide_trigger_indicator_handle();
            return Ok(());
        }

        // Dwell threshold satisfied for auto-expanding modes -> hide chevron cue and expand toolbar.
        self.clear_clickable_cue_state();
        let _ = self.hide_trigger_indicator_handle();
        self.dwell_target = None;
        self.dwell_started_ms = None;
        self.active_target = Some(target_hwnd);
        self.expanded = true;
        self.expanded_anchor_offset_x = None;
        self.expanded_trigger_rect = None;
        self.leave_started_ms = None;
        self.active_subpanel = None;
        self.subpanel_grace_started_ms = None;

        let overlay_flags = extra_state_fn(target_hwnd);
        self.last_overlay_flags = overlay_flags;
        let live_state = ToolbarTargetState::from_registry_and_overlays(
            target_hwnd,
            config,
            registry,
            overlay_flags,
        );

        self.sync_expanded_surfaces(
            d2d,
            now_ms,
            cursor_screen,
            target_hwnd,
            trigger_zone,
            visible_buttons,
            &live_state,
            config,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn sync_expanded_surfaces(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        target_hwnd: HwndId,
        trigger_zone: RectI32,
        visible_buttons: &[ToolbarButtonId],
        live_state: &ToolbarTargetState,
        config: &AppConfig,
    ) -> Win32Result<()> {
        let target_bounds = match get_extended_frame_bounds(target_hwnd) {
            Ok(bounds) => bounds,
            Err(Win32Error::InvalidWindow(_)) => return self.hide_all(),
            Err(err) => return Err(err),
        };
        let dpi = get_dpi_for_hwnd(target_hwnd);
        let work_rect = query_work_rect_for_target(target_hwnd);
        let bridge_pad = scale_dip_to_px(SAFE_BRIDGE_MARGIN_DIP, dpi).max(1);

        let top_edge_anchor = if uses_clickable_top_edge_cue(config.hover_toolbar.trigger_mode) {
            let offset_x = self
                .expanded_anchor_offset_x
                .unwrap_or(target_bounds.width() / 2);
            let anchor_cx = target_bounds.left.saturating_add(offset_x);
            let cue_rect = compute_clickable_cue_rect(
                target_bounds,
                trigger_zone,
                work_rect,
                anchor_cx,
                is_window_maximized(target_hwnd),
                dpi,
            );
            self.expanded_trigger_rect = Some(cue_rect);
            Some((
                cue_rect.left.saturating_add(cue_rect.width() / 2),
                cue_rect
                    .bottom
                    .saturating_add(scale_dip_to_px(TOP_EDGE_CAPSULE_GAP_DIP, dpi).max(2)),
            ))
        } else {
            None
        };

        let next_capsule = compute_capsule_layout(
            target_bounds,
            trigger_zone,
            work_rect,
            dpi,
            config.hover_toolbar.trigger_mode,
            top_edge_anchor,
            visible_buttons,
        );

        let hovered_button = next_capsule.hit_test_screen(cursor_screen.0, cursor_screen.1);
        self.commit_capsule_surface(
            d2d,
            &next_capsule,
            config.hover_toolbar.theme,
            live_state,
            hovered_button,
        )?;

        // Determine desired secondary sub-panel state with active drag pinning and 220ms diagonal travel grace.
        let prev_subpanel = self.active_subpanel;
        let direct_subpanel = hovered_button.and_then(ToolbarSubPanelKind::for_button);
        let next_subpanel_kind = if self.active_drag.is_some() {
            match self.active_subpanel {
                Some(current_kind)
                    if next_capsule
                        .button_slot(current_kind.anchor_button())
                        .is_some() =>
                {
                    self.subpanel_grace_started_ms = None;
                    Some(current_kind)
                }
                _ => {
                    self.subpanel_grace_started_ms = None;
                    None
                }
            }
        } else if let Some(kind) = direct_subpanel {
            self.subpanel_grace_started_ms = None;
            Some(kind)
        } else if let Some(current_kind) = self.active_subpanel {
            if next_capsule
                .button_slot(current_kind.anchor_button())
                .is_none()
            {
                self.subpanel_grace_started_ms = None;
                None
            } else {
                let in_subpanel_zone = self.subpanel_layout.as_ref().is_some_and(|sub| {
                    expand_rect(sub.screen_rect, bridge_pad)
                        .contains_point(cursor_screen.0, cursor_screen.1)
                });
                if in_subpanel_zone && hovered_button.is_none() {
                    self.subpanel_grace_started_ms = None;
                    Some(current_kind)
                } else {
                    let grace_start = *self.subpanel_grace_started_ms.get_or_insert(now_ms);
                    if now_ms.saturating_sub(grace_start) >= TOOLBAR_GRACE_PERIOD_MS {
                        self.subpanel_grace_started_ms = None;
                        None
                    } else {
                        Some(current_kind)
                    }
                }
            }
        } else {
            self.subpanel_grace_started_ms = None;
            None
        };

        if prev_subpanel != next_subpanel_kind {
            self.active_drag = None;
            self.pressed_subpanel_control = None;
            self.last_drag_opacity_percent = None;
            self.last_drag_u8 = None;
            self.last_drag_u32 = None;
            if let Some(sub) = self.subpanel_window.as_ref() {
                let _ = sub.drain_input_events();
            }
        }

        self.active_subpanel = next_subpanel_kind;
        if let Some(kind) = next_subpanel_kind {
            if let Some(anchor_slot) = next_capsule.button_slot(kind.anchor_button()) {
                let next_sub = compute_subpanel_layout(
                    kind,
                    next_capsule.screen_rect,
                    anchor_slot.screen_rect,
                    work_rect,
                    dpi,
                );
                let client_x = cursor_screen.0.saturating_sub(next_sub.screen_rect.left);
                let client_y = cursor_screen.1.saturating_sub(next_sub.screen_rect.top);
                let hovered_discrete = next_sub.hit_test_discrete_client(client_x, client_y);
                self.commit_subpanel_surface(
                    d2d,
                    &next_sub,
                    config.hover_toolbar.theme,
                    live_state,
                    hovered_discrete,
                )?;
            } else {
                self.hide_subpanel_only()?;
            }
        } else {
            self.hide_subpanel_only()?;
        }

        self.sync_button_tooltip(
            d2d,
            now_ms,
            hovered_button,
            &next_capsule,
            work_rect,
            dpi,
            config.hover_toolbar.theme,
        )?;

        Ok(())
    }

    pub(super) fn drain_and_dispatch_inputs(
        &mut self,
        target_hwnd: HwndId,
        live_state: &mut ToolbarTargetState,
    ) -> Vec<ToolbarCommand> {
        let mut commands = Vec::new();

        let main_events = self
            .toolbar_window
            .as_ref()
            .map(LayeredSurfaceWindow::drain_input_events)
            .unwrap_or_default();

        let mut should_hide_tooltip = false;
        if let Some(capsule) = self.capsule_layout.as_ref() {
            for event in main_events {
                match event {
                    LayeredInputEvent::MouseDown {
                        button: OverlayMouseButton::Left,
                        x,
                        y,
                    } => {
                        self.active_drag = None;
                        self.last_drag_opacity_percent = None;
                        self.last_drag_u8 = None;
                        self.last_drag_u32 = None;
                        self.tooltip_hover_button = None;
                        self.tooltip_hover_started_ms = None;
                        self.tooltip_visible_text = None;
                        self.tooltip_screen_rect = None;
                        should_hide_tooltip = true;
                        self.pressed_toolbar_button = capsule.hit_test_client(x, y);
                    }
                    LayeredInputEvent::MouseUp {
                        button: OverlayMouseButton::Left,
                        x,
                        y,
                    } => {
                        if self.active_drag.take().is_some() {
                            self.last_drag_opacity_percent = None;
                            self.last_drag_u8 = None;
                            self.last_drag_u32 = None;
                            self.pressed_toolbar_button = None;
                            continue;
                        }
                        let released = capsule.hit_test_client(x, y);
                        if let Some(btn) = self.pressed_toolbar_button.take() {
                            if released == Some(btn) {
                                commands.push(ToolbarCommand::Window {
                                    hwnd: target_hwnd,
                                    action: button_to_window_action(btn),
                                });
                            }
                        }
                    }
                    LayeredInputEvent::MouseWheel {
                        delta,
                        x_screen,
                        y_screen,
                    } => {
                        if capsule.hit_test_screen(x_screen, y_screen)
                            == Some(ToolbarButtonId::Opacity)
                        {
                            let next_pct =
                                step_opacity_percent_by_wheel(live_state.opacity_percent, delta);
                            if next_pct != live_state.opacity_percent {
                                live_state.opacity_percent = next_pct;
                                commands.push(ToolbarCommand::Window {
                                    hwnd: target_hwnd,
                                    action: WindowAction::SetOpacityAlpha(percent_to_alpha(
                                        next_pct,
                                    )),
                                });
                            }
                        }
                    }
                    LayeredInputEvent::MouseLeave | LayeredInputEvent::CaptureLost => {
                        self.pressed_toolbar_button = None;
                    }
                    LayeredInputEvent::MouseMove { .. }
                    | LayeredInputEvent::MouseDown { .. }
                    | LayeredInputEvent::MouseUp { .. }
                    | LayeredInputEvent::Timer { .. }
                    | LayeredInputEvent::HotKey { .. } => {}
                }
            }
        }

        if should_hide_tooltip {
            let _ = self.hide_tooltip_handle();
        }

        let sub_events = self
            .subpanel_window
            .as_ref()
            .map(LayeredSurfaceWindow::drain_input_events)
            .unwrap_or_default();

        if let Some(sub_layout) = self.subpanel_layout.clone() {
            for event in sub_events {
                match event {
                    LayeredInputEvent::MouseDown {
                        button: OverlayMouseButton::Left,
                        x,
                        y,
                    } => {
                        if let Some((drag_kind, track_rect)) =
                            sub_layout.hit_test_slider_client(x, y, live_state)
                        {
                            self.active_drag = Some(drag_kind);
                            self.pressed_subpanel_control = None;
                            if let Some(sub_win) = self.subpanel_window.as_ref() {
                                sub_win.begin_mouse_capture();
                            }
                            self.emit_slider_drag_value(
                                drag_kind,
                                x,
                                track_rect,
                                true,
                                target_hwnd,
                                live_state,
                                &mut commands,
                            );
                            continue;
                        }
                        self.pressed_subpanel_control = sub_layout.hit_test_discrete_client(x, y);
                    }
                    LayeredInputEvent::MouseMove { x, .. } => {
                        if let Some(drag_kind) = self.active_drag {
                            if let Some(track_rect) = sub_layout.slider_track_for_drag(drag_kind) {
                                self.emit_slider_drag_value(
                                    drag_kind,
                                    x,
                                    track_rect,
                                    false,
                                    target_hwnd,
                                    live_state,
                                    &mut commands,
                                );
                            } else {
                                self.active_drag = None;
                                self.last_drag_opacity_percent = None;
                                self.last_drag_u8 = None;
                                self.last_drag_u32 = None;
                                if let Some(sub_win) = self.subpanel_window.as_ref() {
                                    sub_win.end_mouse_capture();
                                }
                            }
                        }
                    }
                    LayeredInputEvent::MouseUp {
                        button: OverlayMouseButton::Left,
                        x,
                        y,
                    } => {
                        if let Some(drag_kind) = self.active_drag.take() {
                            if let Some(sub_win) = self.subpanel_window.as_ref() {
                                sub_win.end_mouse_capture();
                            }
                            if let Some(track_rect) = sub_layout.slider_track_for_drag(drag_kind) {
                                self.emit_slider_drag_value(
                                    drag_kind,
                                    x,
                                    track_rect,
                                    false,
                                    target_hwnd,
                                    live_state,
                                    &mut commands,
                                );
                            }
                            self.last_drag_opacity_percent = None;
                            self.last_drag_u8 = None;
                            self.last_drag_u32 = None;
                            continue;
                        }

                        let released = sub_layout.hit_test_discrete_client(x, y);
                        if let Some(ctrl) = self.pressed_subpanel_control.take() {
                            if released == Some(ctrl) {
                                match ctrl {
                                    SubPanelDiscreteControl::OpacityClickThrough => {
                                        let next_ct = !live_state.click_through;
                                        live_state.click_through = next_ct;
                                        commands.push(ToolbarCommand::Window {
                                            hwnd: target_hwnd,
                                            action: WindowAction::SetClickThrough(next_ct),
                                        });
                                    }
                                    SubPanelDiscreteControl::PipItem(
                                        PipSubPanelItem::StartCrop,
                                    ) => {
                                        commands.push(ToolbarCommand::Window {
                                            hwnd: target_hwnd,
                                            action: WindowAction::StartPipCrop,
                                        });
                                    }
                                    SubPanelDiscreteControl::PipItem(
                                        PipSubPanelItem::ToggleInteract,
                                    ) => {
                                        live_state.pip_interact = !live_state.pip_interact;
                                        commands.push(ToolbarCommand::Window {
                                            hwnd: target_hwnd,
                                            action: WindowAction::TogglePipInteract,
                                        });
                                    }
                                    SubPanelDiscreteControl::PipItem(
                                        PipSubPanelItem::ToggleHideOriginal,
                                    ) => {
                                        let next_hide = !live_state.pip_hide_original;
                                        live_state.pip_hide_original = next_hide;
                                        commands
                                            .push(ToolbarCommand::SetPipHideOriginal(next_hide));
                                    }
                                    SubPanelDiscreteControl::FilterItem(item) => {
                                        let kind = match item {
                                            FilterSubPanelItem::SmartDark => {
                                                live_state.acrylic_active = false;
                                                live_state
                                                    .shader_effects
                                                    .toggle(WindowFilterToggleKind::SmartDark);
                                                WindowFilterToggleKind::SmartDark
                                            }
                                            FilterSubPanelItem::Monochrome => {
                                                live_state.acrylic_active = false;
                                                live_state
                                                    .shader_effects
                                                    .toggle(WindowFilterToggleKind::Monochrome);
                                                WindowFilterToggleKind::Monochrome
                                            }
                                            FilterSubPanelItem::PaperTint => {
                                                live_state.acrylic_active = false;
                                                live_state
                                                    .shader_effects
                                                    .toggle(WindowFilterToggleKind::PaperTint);
                                                WindowFilterToggleKind::PaperTint
                                            }
                                            FilterSubPanelItem::Dimmer => {
                                                live_state.acrylic_active = false;
                                                live_state
                                                    .shader_effects
                                                    .toggle(WindowFilterToggleKind::Dimmer);
                                                WindowFilterToggleKind::Dimmer
                                            }
                                            FilterSubPanelItem::Acrylic => {
                                                let next = !live_state.acrylic_active;
                                                live_state.acrylic_active = next;
                                                if next {
                                                    live_state.shader_effects =
                                                        WindowShaderEffects::default();
                                                }
                                                WindowFilterToggleKind::Acrylic
                                            }
                                        };
                                        commands.push(ToolbarCommand::Window {
                                            hwnd: target_hwnd,
                                            action: WindowAction::ToggleWindowFilter(kind),
                                        });
                                    }
                                    SubPanelDiscreteControl::SpotlightItem(item) => match item {
                                        SpotlightSubPanelItem::ScopeWindow => {
                                            live_state.spotlight_scope = SpotlightScope::Window;
                                            commands.push(ToolbarCommand::SetSpotlightScope(
                                                SpotlightScope::Window,
                                            ));
                                        }
                                        SpotlightSubPanelItem::ScopeDesktop => {
                                            live_state.spotlight_scope = SpotlightScope::Desktop;
                                            commands.push(ToolbarCommand::SetSpotlightScope(
                                                SpotlightScope::Desktop,
                                            ));
                                        }
                                        SpotlightSubPanelItem::ShapeCircle => {
                                            live_state.spotlight_shape = SpotlightShape::Circle;
                                            commands.push(ToolbarCommand::SetSpotlightShape(
                                                SpotlightShape::Circle,
                                            ));
                                        }
                                        SpotlightSubPanelItem::ShapeReadingRuler => {
                                            live_state.spotlight_shape =
                                                SpotlightShape::ReadingRuler;
                                            commands.push(ToolbarCommand::SetSpotlightShape(
                                                SpotlightShape::ReadingRuler,
                                            ));
                                        }
                                        SpotlightSubPanelItem::ShapeWindowCutout => {
                                            live_state.spotlight_shape =
                                                SpotlightShape::WindowCutout;
                                            commands.push(ToolbarCommand::SetSpotlightShape(
                                                SpotlightShape::WindowCutout,
                                            ));
                                        }
                                    },
                                }
                            }
                        }
                    }
                    LayeredInputEvent::MouseWheel { delta, .. } => match sub_layout.kind {
                        ToolbarSubPanelKind::Opacity => {
                            let next_pct =
                                step_opacity_percent_by_wheel(live_state.opacity_percent, delta);
                            if next_pct != live_state.opacity_percent {
                                live_state.opacity_percent = next_pct;
                                commands.push(ToolbarCommand::Window {
                                    hwnd: target_hwnd,
                                    action: WindowAction::SetOpacityAlpha(percent_to_alpha(
                                        next_pct,
                                    )),
                                });
                            }
                        }
                        ToolbarSubPanelKind::Filters => {
                            let step = if delta > 0 { 5_i32 } else { -5_i32 };
                            if live_state.acrylic_active {
                                let next = (i32::from(live_state.acrylic_opacity_percent) + step)
                                    .clamp(
                                        i32::from(ACRYLIC_OPACITY_MIN_PERCENT),
                                        i32::from(ACRYLIC_OPACITY_MAX_PERCENT),
                                    ) as u8;
                                if next != live_state.acrylic_opacity_percent {
                                    live_state.acrylic_opacity_percent = next;
                                    commands.push(ToolbarCommand::SetAcrylicOpacity(next));
                                }
                            } else {
                                let next = (i32::from(live_state.paper_warmth) + step).clamp(
                                    i32::from(PAPER_WARMTH_MIN),
                                    i32::from(PAPER_WARMTH_MAX),
                                ) as u8;
                                if next != live_state.paper_warmth {
                                    live_state.paper_warmth = next;
                                    commands.push(ToolbarCommand::SetPaperWarmth(next));
                                }
                            }
                        }
                        ToolbarSubPanelKind::Spotlight => {
                            let step = if delta > 0 { 10_i32 } else { -10_i32 };
                            let next = (live_state.spotlight_circle_radius_px as i32 + step)
                                .clamp(
                                    SPOTLIGHT_CIRCLE_RADIUS_MIN_PX as i32,
                                    SPOTLIGHT_CIRCLE_RADIUS_MAX_PX as i32,
                                ) as u32;
                            if next != live_state.spotlight_circle_radius_px {
                                live_state.spotlight_circle_radius_px = next;
                                commands.push(ToolbarCommand::SetSpotlightCircleRadius(next));
                            }
                        }
                        ToolbarSubPanelKind::Pip => {}
                    },
                    LayeredInputEvent::MouseLeave => {
                        if self.active_drag.is_none() {
                            self.pressed_subpanel_control = None;
                        }
                    }
                    LayeredInputEvent::CaptureLost => {
                        if let Some(sub_win) = self.subpanel_window.as_ref() {
                            sub_win.end_mouse_capture();
                        }
                        self.active_drag = None;
                        self.last_drag_opacity_percent = None;
                        self.last_drag_u8 = None;
                        self.last_drag_u32 = None;
                        self.pressed_subpanel_control = None;
                    }
                    LayeredInputEvent::MouseDown { .. }
                    | LayeredInputEvent::MouseUp { .. }
                    | LayeredInputEvent::Timer { .. }
                    | LayeredInputEvent::HotKey { .. } => {}
                }
            }
        }

        commands
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_slider_drag_value(
        &mut self,
        drag_kind: SliderDragKind,
        client_x: i32,
        track_rect: RectI32,
        force_emit: bool,
        target_hwnd: HwndId,
        live_state: &mut ToolbarTargetState,
        commands: &mut Vec<ToolbarCommand>,
    ) {
        match drag_kind {
            SliderDragKind::Opacity => {
                let pct = map_x_to_opacity_percent(client_x, track_rect.left, track_rect.right);
                if force_emit || self.last_drag_opacity_percent != Some(pct) {
                    self.last_drag_opacity_percent = Some(pct);
                    live_state.opacity_percent = pct;
                    commands.push(ToolbarCommand::Window {
                        hwnd: target_hwnd,
                        action: WindowAction::SetOpacityAlpha(percent_to_alpha(pct)),
                    });
                }
            }
            SliderDragKind::PaperWarmth => {
                let warmth = map_x_to_u8_range(
                    client_x,
                    track_rect.left,
                    track_rect.right,
                    PAPER_WARMTH_MIN,
                    PAPER_WARMTH_MAX,
                );
                if force_emit || self.last_drag_u8 != Some(warmth) {
                    self.last_drag_u8 = Some(warmth);
                    live_state.paper_warmth = warmth;
                    commands.push(ToolbarCommand::SetPaperWarmth(warmth));
                }
            }
            SliderDragKind::AcrylicOpacity => {
                let opacity = map_x_to_u8_range(
                    client_x,
                    track_rect.left,
                    track_rect.right,
                    ACRYLIC_OPACITY_MIN_PERCENT,
                    ACRYLIC_OPACITY_MAX_PERCENT,
                );
                if force_emit || self.last_drag_u8 != Some(opacity) {
                    self.last_drag_u8 = Some(opacity);
                    live_state.acrylic_opacity_percent = opacity;
                    commands.push(ToolbarCommand::SetAcrylicOpacity(opacity));
                }
            }
            SliderDragKind::AcrylicBlurRadius => {
                let radius = map_x_to_u8_range(
                    client_x,
                    track_rect.left,
                    track_rect.right,
                    ACRYLIC_BLUR_RADIUS_MIN_PX,
                    ACRYLIC_BLUR_RADIUS_MAX_PX,
                );
                if force_emit || self.last_drag_u8 != Some(radius) {
                    self.last_drag_u8 = Some(radius);
                    live_state.acrylic_blur_radius = radius;
                    commands.push(ToolbarCommand::SetAcrylicBlurRadius(radius));
                }
            }
            SliderDragKind::SpotlightRadius => {
                let radius = map_x_to_u32_range(
                    client_x,
                    track_rect.left,
                    track_rect.right,
                    SPOTLIGHT_CIRCLE_RADIUS_MIN_PX,
                    SPOTLIGHT_CIRCLE_RADIUS_MAX_PX,
                );
                if force_emit || self.last_drag_u32 != Some(radius) {
                    self.last_drag_u32 = Some(radius);
                    live_state.spotlight_circle_radius_px = radius;
                    commands.push(ToolbarCommand::SetSpotlightCircleRadius(radius));
                }
            }
            SliderDragKind::SpotlightDimOpacity => {
                let dim = map_x_to_u8_range(
                    client_x,
                    track_rect.left,
                    track_rect.right,
                    SPOTLIGHT_DIM_OPACITY_MIN_PERCENT,
                    SPOTLIGHT_DIM_OPACITY_MAX_PERCENT,
                );
                if force_emit || self.last_drag_u8 != Some(dim) {
                    self.last_drag_u8 = Some(dim);
                    live_state.spotlight_dim_opacity_percent = dim;
                    commands.push(ToolbarCommand::SetSpotlightDimOpacity(dim));
                }
            }
        }
    }

    pub(super) fn is_cursor_in_safe_envelope(
        &self,
        cursor_screen: (i32, i32),
        trigger_zone: RectI32,
        bridge_pad: i32,
    ) -> bool {
        if self.active_drag.is_some() {
            return true;
        }
        let (cx, cy) = cursor_screen;
        if expand_rect(trigger_zone, bridge_pad).contains_point(cx, cy) {
            return true;
        }
        if let Some(capsule) = self.capsule_layout.as_ref() {
            if expand_rect(capsule.screen_rect, bridge_pad).contains_point(cx, cy) {
                return true;
            }
            // Keep a vertical bridge corridor between the trigger strip and the expanded capsule
            // so moving the cursor downward from the top edge or minimize button never collapses it.
            let corridor = RectI32::new(
                trigger_zone
                    .left
                    .min(capsule.screen_rect.left)
                    .saturating_sub(bridge_pad),
                trigger_zone
                    .bottom
                    .min(capsule.screen_rect.top)
                    .saturating_sub(bridge_pad),
                trigger_zone
                    .right
                    .max(capsule.screen_rect.right)
                    .saturating_add(bridge_pad),
                trigger_zone
                    .top
                    .max(capsule.screen_rect.top)
                    .saturating_add(bridge_pad),
            );
            if corridor.contains_point(cx, cy) {
                return true;
            }
        }
        if self.active_subpanel.is_some() {
            if let Some(sub) = self.subpanel_layout.as_ref() {
                if expand_rect(sub.screen_rect, bridge_pad).contains_point(cx, cy) {
                    return true;
                }
            }
        }
        false
    }

}
