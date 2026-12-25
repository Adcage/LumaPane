
use lumapane_core::{
    AppConfig, HwndId, RectI32, ToolbarTheme,
};
use lumapane_win32::{
    get_dpi_for_hwnd, is_valid_window, scale_dip_to_px, scale_dip_to_px_f32,
    Win32Result, WindowStateRegistry,
};

use crate::d2d::D2dContext;
use crate::layered_hwnd::{
    LayeredInputEvent, OverlayMouseButton,
};


use super::geometry::*;
use super::types::*;

impl PipManager {
    /// Deterministic cursor-driven tick processing PiP corner resizing, non-interact drag vs
    /// quick-restore click, hover temporary zoom, click-through top-strip rescue, and mini-bar buttons.
    pub fn tick_with_cursor(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        cursor_screen: (i32, i32),
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Vec<PipCommand>> {
        let mut commands: Vec<PipCommand> = Vec::new();
        let mut quick_restore_exits: Vec<HwndId> = Vec::new();
        let mut minibar_actions: Vec<PendingMiniBarAction> = Vec::new();
        let mut hovered_tooltip_candidate: Option<(HwndId, PipMiniBarButton, RectI32, RectI32, u32)> =
            None;

        let active_targets: Vec<HwndId> = self.sessions.keys().copied().collect();

        for target_hwnd in active_targets {
            if !is_valid_window(target_hwnd) {
                self.on_target_destroyed(target_hwnd, registry);
                continue;
            }

            let Some(session) = self.sessions.get_mut(&target_hwnd) else {
                continue;
            };

            if session.minimized_to_anchor {
                let _ = session.host.drain_input_events();
                let _ = session.minibar.drain_input_events();
                continue;
            }

            // 1. Drain and process PipMiniBar button events first.
            let mb_events = session.minibar.drain_input_events();
            for ev in mb_events {
                match ev {
                    LayeredInputEvent::MouseMove { x, y } => {
                        session.minibar_mouse_inside = true;
                        session.minibar_hovered_btn = session
                            .minibar_layout
                            .as_ref()
                            .and_then(|layout| hit_test_minibar_button(layout, x, y));
                    }
                    LayeredInputEvent::MouseLeave => {
                        session.minibar_mouse_inside = false;
                        session.minibar_hovered_btn = None;
                        session.minibar_pressed_btn = None;
                    }
                    LayeredInputEvent::MouseDown { button, x, y } => {
                        if let Some(btn) = session
                            .minibar_layout
                            .as_ref()
                            .and_then(|layout| hit_test_minibar_button(layout, x, y))
                        {
                            session.minibar_pressed_btn = Some((button, btn));
                        }
                    }
                    LayeredInputEvent::MouseUp { button, x, y } => {
                        let hit_btn = session
                            .minibar_layout
                            .as_ref()
                            .and_then(|layout| hit_test_minibar_button(layout, x, y));
                        if let Some((pressed_mouse_btn, pressed_btn)) =
                            session.minibar_pressed_btn.take()
                        {
                            if pressed_mouse_btn == button && hit_btn == Some(pressed_btn) {
                                match (button, pressed_btn) {
                                    (OverlayMouseButton::Left, PipMiniBarButton::Restore) => {
                                        minibar_actions.push(PendingMiniBarAction::RestoreAndExit(
                                            target_hwnd,
                                        ));
                                    }
                                    (OverlayMouseButton::Left, PipMiniBarButton::Interact) => {
                                        minibar_actions.push(PendingMiniBarAction::ToggleInteract(
                                            target_hwnd,
                                        ));
                                    }
                                    (OverlayMouseButton::Left, PipMiniBarButton::Crop) => {
                                        minibar_actions
                                            .push(PendingMiniBarAction::StartCrop(target_hwnd));
                                    }
                                    (OverlayMouseButton::Left, PipMiniBarButton::Freeze) => {
                                        minibar_actions
                                            .push(PendingMiniBarAction::ToggleFreeze(target_hwnd));
                                    }
                                    (OverlayMouseButton::Left, PipMiniBarButton::GhostOpacity) => {
                                        minibar_actions.push(
                                            PendingMiniBarAction::ToggleGhostAlpha(target_hwnd),
                                        );
                                    }
                                    (OverlayMouseButton::Right, PipMiniBarButton::GhostOpacity) => {
                                        minibar_actions.push(
                                            PendingMiniBarAction::ToggleClickThrough(target_hwnd),
                                        );
                                    }
                                    (OverlayMouseButton::Left, PipMiniBarButton::Close) => {
                                        minibar_actions
                                            .push(PendingMiniBarAction::ClosePip(target_hwnd));
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }

            // 2. Drain and process PipHostWindow input events.
            let host_events = session.host.drain_input_events();
            let batch_rect = session.displayed_rect;
            let dpi = get_dpi_for_hwnd(session.host.hwnd_id());
            let work_rect = query_work_rect_for_window(session.host.hwnd_id());
            let (min_w, max_w) = compute_pip_width_limits(dpi, work_rect);
            let drag_threshold_px = scale_dip_to_px_f32(PIP_DRAG_THRESHOLD_DIP, dpi);
            let drag_threshold_sq = drag_threshold_px * drag_threshold_px;

            let mut pending_resized_rect: Option<RectI32> = None;
            let mut pending_drag_origin: Option<(i32, i32)> = None;
            let mut just_finished_frame_gesture = false;
            let mut triggered_quick_restore = false;

            for ev in host_events {
                match ev {
                    PipHostInputEvent::MouseDown {
                        button: OverlayMouseButton::Left,
                        x,
                        y,
                        ..
                    } => {
                        let screen_x = batch_rect.left.saturating_add(x);
                        let screen_y = batch_rect.top.saturating_add(y);

                        if let Some(corner) =
                            hit_test_pip_corner(batch_rect.width(), batch_rect.height(), x, y, dpi)
                        {
                            session.host.begin_mouse_capture();
                            let start_rect = if session.hover_zoomed {
                                session.hover_zoomed = false;
                                session.displayed_rect = session.base_rect;
                                let _ = session.host.set_bounds(session.base_rect, true);
                                let _ = session.sync_dwm_thumbnail();
                                session.base_rect
                            } else {
                                batch_rect
                            };
                            let (corner_x, corner_y) = corner_point_of_rect(start_rect, corner);
                            let (offset_x, offset_y) = if start_rect == batch_rect {
                                (
                                    corner_x.saturating_sub(screen_x),
                                    corner_y.saturating_sub(screen_y),
                                )
                            } else {
                                (0, 0)
                            };
                            session.resize_session = Some(PipResizeSession {
                                corner,
                                start_rect,
                                corner_offset_x: offset_x,
                                corner_offset_y: offset_y,
                                latest_rect: None,
                            });
                            session.drag_session = None;
                            continue;
                        }

                        if session.interact_enabled {
                            session.push_interact_event(ev);
                        } else {
                            session.host.begin_mouse_capture();
                            let (grab_ox, grab_oy) = if session.hover_zoomed
                                && batch_rect.width() > 0
                                && batch_rect.height() > 0
                            {
                                let fx = (x as f32) / (batch_rect.width() as f32);
                                let fy = (y as f32) / (batch_rect.height() as f32);
                                (
                                    (fx * (session.base_rect.width() as f32)).round() as i32,
                                    (fy * (session.base_rect.height() as f32)).round() as i32,
                                )
                            } else {
                                (x, y)
                            };

                            session.drag_session = Some(PipDragSession {
                                press_screen_x: screen_x,
                                press_screen_y: screen_y,
                                grab_base_offset_x: grab_ox,
                                grab_base_offset_y: grab_oy,
                                dragging: false,
                                latest_origin: None,
                            });
                        }
                    }
                    PipHostInputEvent::MouseMove { x, y, .. } => {
                        let screen_x = batch_rect.left.saturating_add(x);
                        let screen_y = batch_rect.top.saturating_add(y);

                        if let Some(ref mut resize) = session.resize_session {
                            let target_corner_x = screen_x.saturating_add(resize.corner_offset_x);
                            let target_corner_y = screen_y.saturating_add(resize.corner_offset_y);
                            let next_rect = compute_aspect_locked_corner_resize(
                                resize.start_rect,
                                resize.corner,
                                target_corner_x,
                                target_corner_y,
                                session.aspect_ratio,
                                min_w,
                                max_w,
                            );
                            resize.latest_rect = Some(next_rect);
                            pending_resized_rect = Some(next_rect);
                            continue;
                        }

                        if !session.interact_enabled {
                            if let Some(ref mut drag) = session.drag_session {
                                let dx = screen_x.saturating_sub(drag.press_screen_x) as f32;
                                let dy = screen_y.saturating_sub(drag.press_screen_y) as f32;
                                if drag.dragging || (dx * dx + dy * dy) >= drag_threshold_sq {
                                    drag.dragging = true;
                                    let origin = (
                                        screen_x.saturating_sub(drag.grab_base_offset_x),
                                        screen_y.saturating_sub(drag.grab_base_offset_y),
                                    );
                                    drag.latest_origin = Some(origin);
                                    pending_drag_origin = Some(origin);
                                }
                            }
                        } else {
                            session.push_interact_event(ev);
                        }
                    }
                    PipHostInputEvent::MouseUp {
                        button: OverlayMouseButton::Left,
                        x,
                        y,
                        ..
                    } => {
                        session.host.end_mouse_capture();
                        let screen_x = batch_rect.left.saturating_add(x);
                        let screen_y = batch_rect.top.saturating_add(y);

                        if let Some(resize) = session.resize_session.take() {
                            let target_corner_x = screen_x.saturating_add(resize.corner_offset_x);
                            let target_corner_y = screen_y.saturating_add(resize.corner_offset_y);
                            let final_rect = resize.latest_rect.unwrap_or_else(|| {
                                compute_aspect_locked_corner_resize(
                                    resize.start_rect,
                                    resize.corner,
                                    target_corner_x,
                                    target_corner_y,
                                    session.aspect_ratio,
                                    min_w,
                                    max_w,
                                )
                            });
                            pending_resized_rect = Some(final_rect);
                            just_finished_frame_gesture = true;
                            continue;
                        }

                        if !session.interact_enabled {
                            if let Some(drag) = session.drag_session.take() {
                                let dx = screen_x.saturating_sub(drag.press_screen_x) as f32;
                                let dy = screen_y.saturating_sub(drag.press_screen_y) as f32;
                                if drag.dragging || (dx * dx + dy * dy) >= drag_threshold_sq {
                                    let final_origin = drag.latest_origin.unwrap_or((
                                        screen_x.saturating_sub(drag.grab_base_offset_x),
                                        screen_y.saturating_sub(drag.grab_base_offset_y),
                                    ));
                                    pending_drag_origin = Some(final_origin);
                                    just_finished_frame_gesture = true;
                                } else {
                                    triggered_quick_restore = true;
                                }
                            }
                        } else {
                            session.push_interact_event(ev);
                        }
                    }
                    PipHostInputEvent::CaptureLost => {
                        session.host.end_mouse_capture();
                        if let Some(resize) = session.resize_session.take() {
                            if let Some(final_rect) = resize.latest_rect {
                                pending_resized_rect = Some(final_rect);
                                just_finished_frame_gesture = true;
                            }
                        }
                        if let Some(drag) = session.drag_session.take() {
                            if drag.dragging {
                                if let Some(final_origin) = drag.latest_origin {
                                    pending_drag_origin = Some(final_origin);
                                    just_finished_frame_gesture = true;
                                }
                            }
                        }
                        if session.interact_enabled {
                            session.push_interact_event(PipHostInputEvent::CaptureLost);
                        }
                    }
                    other => {
                        if session.interact_enabled {
                            session.push_interact_event(other);
                        }
                    }
                }
            }

            if triggered_quick_restore {
                quick_restore_exits.push(target_hwnd);
                continue;
            }

            // Apply batched resize or drag updates to `base_rect` and `displayed_rect`.
            if let Some(resized) = pending_resized_rect {
                session.base_rect = resized;
                session.hover_zoomed = false;
                session.displayed_rect = resized;
                session.host.set_bounds(resized, true)?;
                session.sync_dwm_thumbnail()?;
            } else if let Some((raw_ox, raw_oy)) = pending_drag_origin {
                let bw = session.base_rect.width().max(1);
                let bh = session.base_rect.height().max(1);
                let clamp_bounds = resolve_clamp_bounds_for_point(
                    raw_ox.saturating_add(bw / 2),
                    raw_oy.saturating_add(bh / 2),
                    work_rect,
                );
                let (ox, oy) = clamp_rect_top_left(raw_ox, raw_oy, bw, bh, clamp_bounds);
                let next_base = RectI32::new(ox, oy, ox.saturating_add(bw), oy.saturating_add(bh));
                let size_changed =
                    session.displayed_rect.width() != bw || session.displayed_rect.height() != bh;
                session.base_rect = next_base;
                session.hover_zoomed = false;
                session.displayed_rect = next_base;
                if size_changed {
                    session.host.set_bounds(next_base, true)?;
                    session.sync_dwm_thumbnail()?;
                } else {
                    session.host.move_to(ox, oy)?;
                }
            }

            // Keep live DWM `rcSource` synchronized if the target window resized dynamically.
            if !session.frozen {
                if let Some(ref thumb) = session.thumbnail {
                    if let Ok(live_sz) = thumb.query_source_size(target_hwnd) {
                        if live_sz != session.source_size {
                            session.source_size = live_sz;
                            session.crop_pixel_rect = compute_crop_pixel_rect(
                                live_sz.0,
                                live_sz.1,
                                session.crop_rect.clone(),
                            );
                            session.sync_dwm_thumbnail()?;
                        }
                    }
                }
            }

            // 3. Evaluate cursor hover envelope, click-through top-36dp rescue, and non-interact hover zoom.
            let (cx, cy) = cursor_screen;
            let in_minibar = session.minibar_visible
                && session
                    .minibar_layout
                    .as_ref()
                    .is_some_and(|l| l.screen_rect.contains_point(cx, cy));

            if !in_minibar {
                session.minibar_mouse_inside = false;
            }

            let should_show_minibar = if session.pip_click_through {
                let rescue_h = scale_dip_to_px(PIP_RESCUE_TOP_ZONE_DIP, dpi)
                    .max(16)
                    .min(session.displayed_rect.height().max(16));
                let rescue_rect = RectI32::new(
                    session.displayed_rect.left,
                    session.displayed_rect.top,
                    session.displayed_rect.right,
                    session.displayed_rect.top.saturating_add(rescue_h),
                );
                rescue_rect.contains_point(cx, cy) || in_minibar
            } else {
                session.displayed_rect.contains_point(cx, cy) || in_minibar
            };

            let is_actively_manipulating = session.resize_session.is_some()
                || session.drag_session.as_ref().is_some_and(|d| d.dragging)
                || just_finished_frame_gesture;

            let can_hover_zoom = !session.interact_enabled
                && !session.pip_click_through
                && !is_actively_manipulating
                && config.pip.hover_zoom_scale.is_finite()
                && config.pip.hover_zoom_scale > 1.01;

            if can_hover_zoom && should_show_minibar {
                let target_zoom_rect = compute_hover_zoom_rect(
                    session.base_rect,
                    config.pip.hover_zoom_scale,
                    work_rect,
                );
                let zoomed_now = target_zoom_rect != session.base_rect;
                if session.displayed_rect != target_zoom_rect || session.hover_zoomed != zoomed_now
                {
                    session.displayed_rect = target_zoom_rect;
                    session.hover_zoomed = zoomed_now;
                    session.host.set_bounds(target_zoom_rect, true)?;
                    session.sync_dwm_thumbnail()?;
                }
            } else if session.hover_zoomed
                && (!should_show_minibar || (!can_hover_zoom && session.drag_session.is_none()))
            {
                session.hover_zoomed = false;
                session.displayed_rect = session.base_rect;
                session.host.set_bounds(session.base_rect, true)?;
                session.sync_dwm_thumbnail()?;
            }

            // Update hovered button on PipMiniBar from screen cursor so hover highlights respond crisply.
            if should_show_minibar {
                let preview_layout = compute_minibar_layout(session.displayed_rect, dpi);
                let local_x = cx.saturating_sub(preview_layout.screen_rect.left);
                let local_y = cy.saturating_sub(preview_layout.screen_rect.top);
                if let Some(btn) = hit_test_minibar_button(&preview_layout, local_x, local_y) {
                    session.minibar_hovered_btn = Some(btn);
                } else if !session.minibar_mouse_inside {
                    session.minibar_hovered_btn = None;
                }
            }

            session.refresh_minibar(d2d, should_show_minibar)?;

            if should_show_minibar
                && session.minibar_pressed_btn.is_none()
                && hovered_tooltip_candidate.is_none()
            {
                if let (Some(btn), Some(layout)) =
                    (session.minibar_hovered_btn, session.minibar_layout)
                {
                    let client_rc = layout.button_client_rects[btn.index()];
                    let ox = layout.screen_rect.left;
                    let oy = layout.screen_rect.top;
                    let btn_screen_rect = RectI32::new(
                        ox.saturating_add(client_rc.left),
                        oy.saturating_add(client_rc.top),
                        ox.saturating_add(client_rc.right),
                        oy.saturating_add(client_rc.bottom),
                    );
                    hovered_tooltip_candidate = Some((target_hwnd, btn, btn_screen_rect, work_rect, dpi));
                }
            }
        }

        if !quick_restore_exits.is_empty() || !minibar_actions.is_empty() {
            self.hide_minibar_tooltip();
        } else if let Some((target_hwnd, btn, anchor_rect, work_rect, dpi)) =
            hovered_tooltip_candidate
        {
            let hover_key = (target_hwnd, btn);
            let started_ms = if self.tooltip_hover_target == Some(hover_key) {
                *self.tooltip_hover_started_ms.get_or_insert(now_ms)
            } else {
                self.tooltip_hover_target = Some(hover_key);
                self.tooltip_hover_started_ms = Some(now_ms);
                self.tooltip_visible_text = None;
                self.tooltip_screen_rect = None;
                if let Some(tip) = self.tooltip_window.as_mut() {
                    let _ = tip.hide();
                }
                now_ms
            };

            if now_ms.saturating_sub(started_ms) >= crate::toolbar::TOOLTIP_HOVER_DELAY_MS {
                let label = pip_minibar_tooltip_label(btn);
                let rect = crate::toolbar::render_tooltip_pill(
                    &mut self.tooltip_window,
                    PIP_MINIBAR_TOOLTIP_WINDOW_OPTIONS,
                    d2d,
                    label,
                    anchor_rect,
                    work_rect,
                    dpi,
                    ToolbarTheme::Dark,
                    self.tooltip_visible_text.as_deref(),
                    self.tooltip_screen_rect,
                )?;
                self.tooltip_visible_text = Some(label.to_string());
                self.tooltip_screen_rect = Some(rect);
            }
        } else {
            self.hide_minibar_tooltip();
        }

        // Execute deferred quick-restore exits (`!interact_enabled` single left click).
        for target_hwnd in quick_restore_exits {
            let _ = self.exit_pip_internal(target_hwnd, true, registry)?;
        }

        // Execute deferred mini-control bar button commands.
        for action in minibar_actions {
            match action {
                PendingMiniBarAction::RestoreAndExit(hwnd) => {
                    let _ = self.exit_pip_internal(hwnd, true, registry)?;
                }
                PendingMiniBarAction::ClosePip(hwnd) => {
                    let _ = self.exit_pip_internal(hwnd, false, registry)?;
                }
                PendingMiniBarAction::ToggleInteract(hwnd) => {
                    if self.sessions.contains_key(&hwnd) {
                        let _ = self.toggle_interact(d2d, hwnd)?;
                    }
                }
                PendingMiniBarAction::StartCrop(hwnd) => {
                    if self.sessions.contains_key(&hwnd) {
                        commands.push(PipCommand::StartCrop(hwnd));
                    }
                }
                PendingMiniBarAction::ToggleFreeze(hwnd) => {
                    if self.sessions.contains_key(&hwnd) {
                        let _ = self.toggle_freeze(d2d, hwnd)?;
                    }
                }
                PendingMiniBarAction::ToggleGhostAlpha(hwnd) => {
                    if let Some(session) = self.sessions.get_mut(&hwnd) {
                        let next_alpha = if session.pip_alpha < PIP_OPAQUE_ALPHA {
                            PIP_OPAQUE_ALPHA
                        } else {
                            PIP_GHOST_ALPHA
                        };
                        session.host.set_alpha(next_alpha)?;
                        session.pip_alpha = next_alpha;
                        if session.minibar_visible {
                            session.refresh_minibar(d2d, true)?;
                        }
                    }
                }
                PendingMiniBarAction::ToggleClickThrough(hwnd) => {
                    if let Some(session) = self.sessions.get_mut(&hwnd) {
                        let next_ct = !session.pip_click_through;
                        session.host.set_click_through(next_ct)?;
                        session.pip_click_through = next_ct;
                        if next_ct && session.hover_zoomed {
                            session.hover_zoomed = false;
                            session.displayed_rect = session.base_rect;
                            session.host.set_bounds(session.base_rect, true)?;
                            session.sync_dwm_thumbnail()?;
                        }
                        if session.minibar_visible {
                            session.refresh_minibar(d2d, true)?;
                        }
                    }
                }
            }
        }

        Ok(commands)
    }

}
