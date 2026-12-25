//! Desktop floating window anchors (`LumaPane.FloatingAnchor`) with `16x16` Z-order occlusion
//! detection, 3D visual hierarchy, multi-button mouse gestures, docking/drag repositioning, and
//! OLE `IDropTarget` 300ms drag-hover window wakeup.
//!
//! Enforces strict non-activating overlay invariants (`WS_EX_LAYERED | WS_EX_TOOLWINDOW |
//! WS_EX_NOACTIVATE | WS_EX_TOPMOST`, `WM_MOUSEACTIVATE -> MA_NOACTIVATE`, and
//! `WDA_EXCLUDEFROMCAPTURE`) without ever modifying external target windows' `GWL_EXSTYLE`.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use lumapane_core::{
    AnchorTitleDisplayMode, AppConfig, CompiledAppRules,
    HwndId, RectI32,
};
use lumapane_win32::{
    enumerate_visible_top_level_windows, extract_window_or_exe_icon_premultiplied_bgra32,
    get_dpi_for_hwnd, get_extended_frame_bounds, get_monitor_bounds_for_hwnd,
    get_virtual_screen_bounds, get_window_class_name, get_window_process_info, get_window_title,
    hwnd_from_id, is_shell_or_system_blacklisted_class, is_valid_window, is_window_cloaked,
    is_window_minimized, is_window_visible, scale_dip_to_px_f32, Win32Error,
    Win32Result,
};
use tracing::{debug, trace};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Ole::IDropTarget;
use windows::Win32::UI::WindowsAndMessaging::{
    KillTimer, PostMessageW, ShowWindow,
    SW_MINIMIZE, WM_CLOSE,
};

use crate::d2d::D2dContext;
use crate::layered_hwnd::{
    LayeredInputEvent, OverlayMouseButton,
};


mod drop_target;
mod layout;
mod render;
mod types;

pub use types::{
    compute_occlusion_ratio, AnchorCommand, AnchorMenuOption, AnchorVisualSpec,
    ANCHOR_DRAG_THRESHOLD_DIP, ANCHOR_DRAG_WAKE_DELAY_MS, ANCHOR_OCCLUSION_THRESHOLD,
    TIMER_ID_DRAG_HOVER_WAKE,
};

use drop_target::OleStaGuard;
use layout::{
    activate_target_window, clamp_rect_top_left, compute_anchor_surface_layout,
    compute_docked_anchor_position, dispatch_configured_mouse_action, hit_test_menu_item,
    resolve_clamp_bounds_for_point,
};
use render::draw_anchor_frame;
use types::{
    AnchorDrawParams, AnchorEntry, AnchorRenderCacheKey, CandidateWindowInfo, DragSession,
    PendingAnchorGesture, ICON_PREMUL_BYTE_LEN, MODULE_NAME,
    UI_FONT_FAMILY,
};

/// Manages non-activating desktop floating anchors (`LumaPane.FloatingAnchor`).
pub struct AnchorOverlayManager {
    // `entries` is declared before `_ole_guard` (and explicitly cleared in `Drop`) so all
    // `RevokeDragDrop` calls complete strictly before `OleUninitialize()`.
    entries: HashMap<HwndId, AnchorEntry>,
    manual_anchors: HashSet<HwndId>,
    pip_badge_anchors: HashSet<HwndId>,
    pip_minimized_anchors: HashSet<HwndId>,
    custom_positions: HashMap<HwndId, (i32, i32)>,
    exe_icon_cache: HashMap<String, Option<Arc<[u8]>>>,
    hwnd_icon_cache: HashMap<HwndId, Option<Arc<[u8]>>>,
    global_suspended: bool,
    _ole_guard: OleStaGuard,
}

impl Default for AnchorOverlayManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AnchorOverlayManager {
    fn drop(&mut self) {
        self.shutdown_all();
    }
}

impl AnchorOverlayManager {
    /// Creates an empty floating anchor manager and initializes STA OLE drag-drop support.
    #[must_use]
    pub fn new() -> Self {
        let ole_guard = OleStaGuard::init();
        Self {
            entries: HashMap::new(),
            manual_anchors: HashSet::new(),
            pip_badge_anchors: HashSet::new(),
            pip_minimized_anchors: HashSet::new(),
            custom_positions: HashMap::new(),
            exe_icon_cache: HashMap::new(),
            hwnd_icon_cache: HashMap::new(),
            global_suspended: false,
            _ole_guard: ole_guard,
        }
    }

    /// Toggles manual anchor pinning for `hwnd`, returning `true` when manually anchored.
    pub fn toggle_manual_anchor(&mut self, hwnd: HwndId) -> bool {
        if self.manual_anchors.remove(&hwnd) {
            false
        } else {
            self.manual_anchors.insert(hwnd);
            true
        }
    }

    /// Returns `true` if `hwnd` currently has manual anchor pinning enabled.
    #[must_use]
    pub fn is_manually_anchored(&self, hwnd: HwndId) -> bool {
        self.manual_anchors.contains(&hwnd)
    }

    /// Updates Picture-in-Picture badge and minimized-into-anchor status for `hwnd`.
    pub fn set_pip_anchor_state(
        &mut self,
        hwnd: HwndId,
        has_pip_badge: bool,
        is_pip_minimized: bool,
    ) {
        if has_pip_badge {
            self.pip_badge_anchors.insert(hwnd);
        } else {
            self.pip_badge_anchors.remove(&hwnd);
        }

        if is_pip_minimized {
            self.pip_minimized_anchors.insert(hwnd);
        } else {
            self.pip_minimized_anchors.remove(&hwnd);
        }

        if let Some(entry) = self.entries.get(&hwnd) {
            if let Ok(mut state) = entry.hover_state.lock() {
                state.is_pip_minimized = is_pip_minimized;
            }
        }
    }

    /// Toggles temporary global anchor visibility for `BatchMacroAction::ToggleAnchors`,
    /// returning `true` when anchors are active (not suspended) and `false` when suspended.
    pub fn toggle_global_anchors_macro(&mut self) -> bool {
        self.global_suspended = !self.global_suspended;
        if self.global_suspended {
            self.entries.clear();
        }
        !self.global_suspended
    }

    /// Returns `true` when global anchors are temporarily suspended via [`Self::toggle_global_anchors_macro`].
    #[must_use]
    pub fn is_globally_suspended(&self) -> bool {
        self.global_suspended
    }

    /// Recomputes Z-order occlusion, 3D visual hierarchy, screen docking, and Direct2D rendering.
    pub fn refresh_layout(
        &mut self,
        d2d: &mut D2dContext,
        z_ordered_windows: Option<&[HwndId]>,
        excluded_pid: Option<u32>,
        config: &AppConfig,
        rules: &CompiledAppRules,
    ) -> Win32Result<()> {
        if self.global_suspended {
            self.entries.clear();
            return Ok(());
        }

        let candidates = self.collect_eligible_candidates(z_ordered_windows, excluded_pid, rules);
        let mut exe_counts: HashMap<String, usize> = HashMap::new();
        for cand in &candidates {
            if !cand.exe_name.is_empty() {
                *exe_counts.entry(cand.exe_name.clone()).or_insert(0) += 1;
            }
        }

        let max_anchors = usize::from(config.anchors.max_count.clamp(1, 24));
        let mut higher_rects: Vec<RectI32> = Vec::with_capacity(candidates.len());
        let mut qualified: Vec<CandidateWindowInfo> = Vec::new();

        for cand in &candidates {
            let is_pip_min = self.pip_minimized_anchors.contains(&cand.hwnd);
            let is_manual = self.manual_anchors.contains(&cand.hwnd);
            let mode_enabled = config.anchors.auto_enabled || is_manual || is_pip_min;

            let is_occluded_enough = if is_pip_min {
                true
            } else if !cand.is_minimized {
                cand.bounds.is_some_and(|rect| {
                    compute_occlusion_ratio(rect, &higher_rects) >= ANCHOR_OCCLUSION_THRESHOLD
                })
            } else {
                false
            };

            if mode_enabled && is_occluded_enough && qualified.len() < max_anchors {
                qualified.push(cand.clone());
            }

            if !cand.is_minimized {
                if let Some(rect) = cand.bounds {
                    higher_rects.push(rect);
                }
            }
        }

        let active_set: HashSet<HwndId> = qualified.iter().map(|c| c.hwnd).collect();
        self.entries.retain(|hwnd, _| active_set.contains(hwnd));

        let total = qualified.len();
        let denom = (total.saturating_sub(1)).max(1) as f32;
        let mut placed_rects: Vec<RectI32> = Vec::with_capacity(total);

        for (rank, cand) in qualified.iter().enumerate() {
            let t = if total > 1 {
                (rank as f32) / denom
            } else {
                0.0
            };
            let orb_size_dip = if config.anchors.scale_by_z_order {
                (48.0 - 14.0 * t).round() as u32
            } else {
                44
            };
            let master_alpha = if config.anchors.fade_by_z_order {
                ((1.0 - 0.5 * t).clamp(0.5, 1.0) * 255.0).round() as u8
            } else {
                255
            };
            let has_mru_ring = config.anchors.highlight_ring_mru && rank == 0;

            let same_exe_count = if cand.exe_name.is_empty() {
                1
            } else {
                exe_counts.get(&cand.exe_name).copied().unwrap_or(1)
            };
            let has_title_text = !cand.title.trim().is_empty();
            let shows_title = match config.anchors.title_display_mode {
                AnchorTitleDisplayMode::Always => has_title_text,
                AnchorTitleDisplayMode::Never => false,
                AnchorTitleDisplayMode::MultiWindowOnly => has_title_text && same_exe_count >= 2,
            };
            let has_pip_badge = self.pip_badge_anchors.contains(&cand.hwnd)
                || self.pip_minimized_anchors.contains(&cand.hwnd);

            let spec = AnchorVisualSpec {
                rank,
                orb_size_dip,
                master_alpha,
                has_mru_ring,
                shows_title,
                has_pip_badge,
            };

            let icon_pixels = self.resolve_cached_icon_bgra32(cand.hwnd, &cand.exe_path);
            let dpi = get_dpi_for_hwnd(cand.hwnd);
            let is_pip_min = self.pip_minimized_anchors.contains(&cand.hwnd);

            let exclude_from_capture = !config.general.allow_screen_capture;
            let custom_pos = self.custom_positions.get(&cand.hwnd).copied();
            let entry = match self.entries.entry(cand.hwnd) {
                Entry::Occupied(occ) => {
                    let entry = occ.into_mut();
                    let _ = entry.window.set_exclude_from_capture(exclude_from_capture);
                    entry
                }
                Entry::Vacant(vac) => vac.insert(AnchorEntry::create(
                    cand.hwnd,
                    is_pip_min,
                    exclude_from_capture,
                )?),
            };
            if let Ok(mut hover_guard) = entry.hover_state.lock() {
                hover_guard.is_pip_minimized = is_pip_min;
            }

            let layout = compute_anchor_surface_layout(dpi, spec, entry.menu_open);
            let work_rect = get_monitor_bounds_for_hwnd(cand.hwnd)
                .map(|m| m.work_rect)
                .unwrap_or_else(|_| get_virtual_screen_bounds());

            let surface_w = layout.size.width as i32;
            let surface_h = layout.size.height as i32;

            let (screen_x, screen_y) = if let Some((cx, cy)) = custom_pos {
                let bounds_for_clamp = resolve_clamp_bounds_for_point(
                    cx.saturating_add(surface_w / 2),
                    cy.saturating_add(surface_h / 2),
                    work_rect,
                );
                clamp_rect_top_left(cx, cy, surface_w, surface_h, bounds_for_clamp)
            } else {
                compute_docked_anchor_position(
                    cand.bounds,
                    work_rect,
                    dpi,
                    surface_w,
                    surface_h,
                    config.anchors.dock_preference,
                    &placed_rects,
                )
            };

            let screen_rect = RectI32::new(
                screen_x,
                screen_y,
                screen_x.saturating_add(surface_w),
                screen_y.saturating_add(surface_h),
            );
            placed_rects.push(screen_rect);

            let effective_title = if spec.shows_title {
                cand.title.trim()
            } else {
                ""
            };
            let hovered_ring = entry.hovered && !spec.has_mru_ring;
            let render_key = AnchorRenderCacheKey {
                size: layout.size,
                dpi,
                orb_size_dip: spec.orb_size_dip,
                has_mru_ring: spec.has_mru_ring,
                hovered_ring,
                shows_title: spec.shows_title,
                title_text: effective_title.to_string(),
                has_pip_badge: spec.has_pip_badge,
                menu_open: entry.menu_open,
                hovered_menu_idx: if entry.menu_open {
                    entry.hovered_menu_idx
                } else {
                    None
                },
                has_icon_pixels: icon_pixels.is_some(),
            };

            let needs_redraw = entry.last_render_key.as_ref() != Some(&render_key)
                || entry.last_master_alpha != Some(spec.master_alpha);

            if needs_redraw {
                let badge_format = if spec.has_pip_badge {
                    let badge_font_px = scale_dip_to_px_f32(8.5, dpi).max(7.5);
                    Some(d2d.create_text_format(UI_FONT_FAMILY, badge_font_px, true)?)
                } else {
                    None
                };
                let title_format = if spec.shows_title && !effective_title.is_empty() {
                    let title_font_px = scale_dip_to_px_f32(10.5, dpi).max(9.0);
                    Some(d2d.create_single_line_ellipsis_format(
                        UI_FONT_FAMILY,
                        title_font_px,
                        false,
                    )?)
                } else {
                    None
                };
                let menu_format = if entry.menu_open {
                    let menu_font_px = scale_dip_to_px_f32(11.0, dpi).max(9.5);
                    Some(d2d.create_text_format(UI_FONT_FAMILY, menu_font_px, false)?)
                } else {
                    None
                };

                let draw_params = AnchorDrawParams {
                    dpi,
                    layout: &layout,
                    spec,
                    hovered_ring,
                    title_text: effective_title,
                    icon_pixels: icon_pixels.as_deref(),
                    hovered_menu_idx: entry.hovered_menu_idx,
                    badge_format: badge_format.as_ref(),
                    title_format: title_format.as_ref(),
                    menu_format: menu_format.as_ref(),
                };
                entry.window.render_and_commit(
                    d2d,
                    screen_x,
                    screen_y,
                    layout.size,
                    spec.master_alpha,
                    None,
                    true,
                    |rt, _dw, _sz| draw_anchor_frame(rt, &draw_params),
                )?;
                entry.last_render_key = Some(render_key);
                entry.last_master_alpha = Some(spec.master_alpha);
                entry.redraw_count = entry.redraw_count.saturating_add(1);
            } else if entry.window.position_px() != (screen_x, screen_y)
                || !entry.window.is_visible()
            {
                entry
                    .window
                    .move_without_redraw(screen_x, screen_y, None, true)?;
            }

            entry.visual_spec = spec;
            entry.layout = layout;
            entry.screen_rect = screen_rect;
            entry.dpi = dpi;
        }

        Ok(())
    }

    /// Processes mouse gestures, manual dragging, and 300ms OLE drag-hover wakeup timers,
    /// then refreshes active anchor layout.
    pub fn tick(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        z_ordered_windows: Option<&[HwndId]>,
        excluded_pid: Option<u32>,
        config: &AppConfig,
        rules: &CompiledAppRules,
    ) -> Win32Result<Vec<AnchorCommand>> {
        let mut commands = Vec::new();
        let mut gestures: Vec<PendingAnchorGesture> = Vec::new();
        let mut drag_moves: Vec<(HwndId, i32, i32)> = Vec::new();

        let active_targets: Vec<HwndId> = self.entries.keys().copied().collect();

        for target_hwnd in active_targets {
            let Some(entry) = self.entries.get_mut(&target_hwnd) else {
                continue;
            };

            let events = entry.window.drain_input_events();
            let batch_origin = entry.window.position_px();
            let drag_threshold_px =
                scale_dip_to_px_f32(ANCHOR_DRAG_THRESHOLD_DIP, entry.dpi).max(2.0);
            let drag_threshold_sq = drag_threshold_px * drag_threshold_px;
            let mut saw_hover_timer = false;

            for event in events {
                match event {
                    LayeredInputEvent::MouseMove { x, y } => {
                        let mut active_drag = false;
                        if let Some(drag) = entry.drag_session.as_mut() {
                            let cursor_screen_x = batch_origin.0.saturating_add(x);
                            let cursor_screen_y = batch_origin.1.saturating_add(y);
                            let dx = (cursor_screen_x - drag.press_screen_x) as f32;
                            let dy = (cursor_screen_y - drag.press_screen_y) as f32;
                            if drag.dragging || (dx * dx + dy * dy) >= drag_threshold_sq {
                                if !drag.dragging {
                                    entry.window.begin_mouse_capture();
                                }
                                drag.dragging = true;
                                drag.latest_pos = Some((
                                    cursor_screen_x.saturating_sub(drag.grab_client_x),
                                    cursor_screen_y.saturating_sub(drag.grab_client_y),
                                ));
                            }
                            active_drag = drag.dragging;
                        }

                        if !active_drag && entry.drag_session.is_none() {
                            entry.hovered = true;
                            if entry.menu_open {
                                entry.hovered_menu_idx = hit_test_menu_item(&entry.layout, x, y)
                                    .map(AnchorMenuOption::index);
                            }
                        }
                    }
                    LayeredInputEvent::MouseLeave => {
                        entry.hovered = false;
                        entry.hovered_menu_idx = None;
                    }
                    LayeredInputEvent::MouseDown { button, x, y } => {
                        entry.pressed_button = Some((button, x, y));
                        if button == OverlayMouseButton::Left {
                            let on_menu_item = entry.menu_open
                                && hit_test_menu_item(&entry.layout, x, y).is_some();
                            if !on_menu_item {
                                entry.drag_session = Some(DragSession {
                                    press_screen_x: batch_origin.0.saturating_add(x),
                                    press_screen_y: batch_origin.1.saturating_add(y),
                                    grab_client_x: x,
                                    grab_client_y: y,
                                    dragging: false,
                                    latest_pos: None,
                                });
                            }
                        }
                    }
                    LayeredInputEvent::MouseUp { button, x, y } => {
                        if button == OverlayMouseButton::Left {
                            entry.window.end_mouse_capture();
                            if let Some(drag) = entry.drag_session.take() {
                                if drag.dragging {
                                    let cursor_screen_x = batch_origin.0.saturating_add(x);
                                    let cursor_screen_y = batch_origin.1.saturating_add(y);
                                    let final_pos = drag.latest_pos.unwrap_or((
                                        cursor_screen_x.saturating_sub(drag.grab_client_x),
                                        cursor_screen_y.saturating_sub(drag.grab_client_y),
                                    ));
                                    drag_moves.push((target_hwnd, final_pos.0, final_pos.1));
                                    entry.pressed_button = None;
                                    continue;
                                }
                            }

                            if entry.menu_open {
                                if let Some(option) = hit_test_menu_item(&entry.layout, x, y) {
                                    entry.menu_open = false;
                                    entry.hovered_menu_idx = None;
                                    match option {
                                        AnchorMenuOption::Wake => {
                                            gestures.push(PendingAnchorGesture::Wake(target_hwnd));
                                        }
                                        AnchorMenuOption::Minimize => {
                                            gestures
                                                .push(PendingAnchorGesture::Minimize(target_hwnd));
                                        }
                                        AnchorMenuOption::Close => {
                                            gestures.push(PendingAnchorGesture::Close(target_hwnd));
                                        }
                                    }
                                    entry.pressed_button = None;
                                    continue;
                                }
                            }

                            if matches!(
                                entry.pressed_button,
                                Some((OverlayMouseButton::Left, _, _))
                            ) {
                                entry.menu_open = false;
                                gestures.push(PendingAnchorGesture::Wake(target_hwnd));
                            }
                        } else if button == OverlayMouseButton::Right {
                            if matches!(
                                entry.pressed_button,
                                Some((OverlayMouseButton::Right, _, _))
                            ) {
                                dispatch_configured_mouse_action(
                                    config.anchors.right_click_action,
                                    target_hwnd,
                                    entry,
                                    &mut gestures,
                                );
                            }
                        } else if button == OverlayMouseButton::Middle
                            && matches!(
                                entry.pressed_button,
                                Some((OverlayMouseButton::Middle, _, _))
                            )
                        {
                            dispatch_configured_mouse_action(
                                config.anchors.middle_click_action,
                                target_hwnd,
                                entry,
                                &mut gestures,
                            );
                        }
                        entry.pressed_button = None;
                    }
                    LayeredInputEvent::MouseWheel { .. } => {}
                    LayeredInputEvent::Timer { timer_id } => {
                        if timer_id == TIMER_ID_DRAG_HOVER_WAKE {
                            saw_hover_timer = true;
                        }
                    }
                    LayeredInputEvent::CaptureLost => {
                        entry.window.end_mouse_capture();
                        if let Some(drag) = entry.drag_session.take() {
                            if drag.dragging {
                                if let Some((nx, ny)) = drag.latest_pos {
                                    drag_moves.push((target_hwnd, nx, ny));
                                }
                                entry.pressed_button = None;
                            }
                        }
                    }
                    LayeredInputEvent::HotKey { .. } => {}
                }
            }

            // Apply live in-flight drag movement smoothly via 0-pixel redraw.
            if let Some(drag) = entry.drag_session.as_mut() {
                if drag.dragging {
                    if let Some((nx, ny)) = drag.latest_pos.take() {
                        drag_moves.push((target_hwnd, nx, ny));
                    }
                }
            }

            // Evaluate OLE 300ms drag-hover wakeup or immediate Drop wakeup.
            let mut ole_wake = false;
            if let Ok(mut state) = entry.hover_state.lock() {
                if state.pending_drop_wake {
                    state.pending_drop_wake = false;
                    ole_wake = true;
                } else if state.hover_active && !state.woken_during_hover {
                    let start_ms = *state.hover_started_ms.get_or_insert(now_ms);
                    let sim_elapsed = now_ms.saturating_sub(start_ms) >= ANCHOR_DRAG_WAKE_DELAY_MS;
                    let wall_elapsed = state.hover_started_instant.is_some_and(|t0| {
                        t0.elapsed() >= Duration::from_millis(ANCHOR_DRAG_WAKE_DELAY_MS)
                    });

                    if saw_hover_timer || sim_elapsed || wall_elapsed {
                        state.hover_active = false;
                        state.hover_started_instant = None;
                        state.hover_started_ms = None;
                        state.woken_during_hover = true;
                        ole_wake = true;
                    }
                }
            }

            if ole_wake {
                unsafe {
                    let _ = KillTimer(entry.window.hwnd(), TIMER_ID_DRAG_HOVER_WAKE);
                }
                gestures.push(PendingAnchorGesture::Wake(target_hwnd));
            }
        }

        for (target_hwnd, raw_x, raw_y) in drag_moves {
            let _ = self.set_anchor_position(target_hwnd, raw_x, raw_y);
        }

        let mut promoted_foreground: Vec<HwndId> = Vec::new();
        for gesture in gestures {
            match gesture {
                PendingAnchorGesture::Wake(target_hwnd) => {
                    self.entries.remove(&target_hwnd);
                    if self.pip_minimized_anchors.remove(&target_hwnd) {
                        commands.push(AnchorCommand::RestorePip(target_hwnd));
                    } else if activate_target_window(target_hwnd) {
                        promoted_foreground.push(target_hwnd);
                    }
                }
                PendingAnchorGesture::Minimize(target_hwnd) => {
                    self.entries.remove(&target_hwnd);
                    if is_valid_window(target_hwnd) {
                        unsafe {
                            let _ = ShowWindow(hwnd_from_id(target_hwnd), SW_MINIMIZE);
                        }
                        debug!(
                            module = MODULE_NAME,
                            action = "anchor_minimize_window",
                            target_hwnd = target_hwnd.as_i64(),
                            "Minimized background window directly via floating anchor"
                        );
                    }
                }
                PendingAnchorGesture::Close(target_hwnd) => {
                    if is_valid_window(target_hwnd) {
                        unsafe {
                            let _ = PostMessageW(
                                hwnd_from_id(target_hwnd),
                                WM_CLOSE,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                        debug!(
                            module = MODULE_NAME,
                            action = "anchor_post_close",
                            target_hwnd = target_hwnd.as_i64(),
                            "Posted WM_CLOSE to background window via floating anchor"
                        );
                    }
                }
            }
        }

        if let Some(explicit_slice) = z_ordered_windows {
            if promoted_foreground.is_empty() {
                self.refresh_layout(d2d, Some(explicit_slice), excluded_pid, config, rules)?;
            } else {
                let mut reordered: Vec<HwndId> = Vec::with_capacity(explicit_slice.len());
                for &woken in promoted_foreground.iter().rev() {
                    if explicit_slice.contains(&woken) && !reordered.contains(&woken) {
                        reordered.push(woken);
                    }
                }
                for &hwnd in explicit_slice {
                    if !reordered.contains(&hwnd) {
                        reordered.push(hwnd);
                    }
                }
                self.refresh_layout(d2d, Some(&reordered), excluded_pid, config, rules)?;
            }
        } else {
            self.refresh_layout(d2d, None, excluded_pid, config, rules)?;
        }

        Ok(commands)
    }

    /// Cleans up anchor windows, custom positions, manual/PiP state, and cached icons for a destroyed window.
    pub fn on_window_destroyed(&mut self, hwnd: HwndId) {
        self.entries.remove(&hwnd);
        self.manual_anchors.remove(&hwnd);
        self.pip_badge_anchors.remove(&hwnd);
        self.pip_minimized_anchors.remove(&hwnd);
        self.custom_positions.remove(&hwnd);
        self.hwnd_icon_cache.remove(&hwnd);
    }

    /// Returns the number of currently active floating anchor windows.
    #[must_use]
    pub fn active_anchor_count(&self) -> usize {
        self.entries.len()
    }

    /// Returns all target window handles currently represented by active floating anchor windows.
    #[must_use]
    pub fn active_target_hwnds(&self) -> Vec<HwndId> {
        self.entries.keys().copied().collect()
    }

    /// Synchronizes `WDA_EXCLUDEFROMCAPTURE` / `WDA_NONE` across all active floating anchors.
    pub fn set_exclude_from_capture(&mut self, exclude: bool) {
        for entry in self.entries.values_mut() {
            let _ = entry.window.set_exclude_from_capture(exclude);
        }
    }

    /// Returns `true` if `target_hwnd`'s active anchor is being dragged or has its inline menu open.
    #[must_use]
    pub fn is_user_interacting(&self, target_hwnd: HwndId) -> bool {
        self.entries
            .get(&target_hwnd)
            .is_some_and(|e| e.drag_session.is_some() || e.menu_open)
    }

    /// Returns the owned `LumaPane.FloatingAnchor` overlay `HwndId` for `target_hwnd`, if active.
    #[must_use]
    pub fn anchor_hwnd_for(&self, target_hwnd: HwndId) -> Option<HwndId> {
        self.entries.get(&target_hwnd).map(|e| e.window.hwnd_id())
    }

    /// Returns the screen-space bounding rectangle of `target_hwnd`'s active anchor in physical pixels.
    #[must_use]
    pub fn anchor_screen_rect(&self, target_hwnd: HwndId) -> Option<RectI32> {
        self.entries.get(&target_hwnd).map(|e| e.screen_rect)
    }

    /// Returns the computed 3D visual hierarchy and badge specification for `target_hwnd`'s active anchor.
    #[must_use]
    pub fn anchor_visual_spec(&self, target_hwnd: HwndId) -> Option<AnchorVisualSpec> {
        self.entries.get(&target_hwnd).map(|e| e.visual_spec)
    }

    /// Returns the registered COM `IDropTarget` bound to `target_hwnd`'s active anchor window.
    #[must_use]
    pub fn anchor_drop_target(&self, target_hwnd: HwndId) -> Option<IDropTarget> {
        self.entries
            .get(&target_hwnd)
            .and_then(|e| e.drop_target.clone())
    }

    /// Returns the cumulative Direct2D bitmap redraw count for `target_hwnd`'s active anchor.
    #[must_use]
    pub fn anchor_redraw_count(&self, target_hwnd: HwndId) -> Option<u64> {
        self.entries.get(&target_hwnd).map(|e| e.redraw_count)
    }

    /// Returns `true` if the inline quick-action menu (`AnchorMouseAction::Menu`) is currently open on `target_hwnd`'s anchor.
    #[must_use]
    pub fn is_anchor_menu_open(&self, target_hwnd: HwndId) -> bool {
        self.entries.get(&target_hwnd).is_some_and(|e| e.menu_open)
    }

    /// Returns the client-area hit rectangle of an inline menu row when the quick-action menu is open.
    #[must_use]
    pub fn anchor_menu_item_rect(
        &self,
        target_hwnd: HwndId,
        option: AnchorMenuOption,
    ) -> Option<RectI32> {
        let entry = self.entries.get(&target_hwnd)?;
        if !entry.menu_open {
            return None;
        }
        entry
            .layout
            .menu_item_rects
            .map(|rects| rects[option.index()])
    }

    /// Moves `target_hwnd`'s active anchor to `(x, y)` (clamped within desktop bounds) via 0-pixel redraw.
    pub fn set_anchor_position(&mut self, target_hwnd: HwndId, x: i32, y: i32) -> Win32Result<()> {
        if !is_valid_window(target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        let work_rect = get_monitor_bounds_for_hwnd(target_hwnd)
            .map(|m| m.work_rect)
            .unwrap_or_else(|_| get_virtual_screen_bounds());

        let entry = self
            .entries
            .get_mut(&target_hwnd)
            .ok_or(Win32Error::InvalidWindow(target_hwnd))?;

        let surface_w = entry.layout.size.width as i32;
        let surface_h = entry.layout.size.height as i32;
        let clamp_bounds = resolve_clamp_bounds_for_point(
            x.saturating_add(surface_w / 2),
            y.saturating_add(surface_h / 2),
            work_rect,
        );
        let (clamped_x, clamped_y) = clamp_rect_top_left(x, y, surface_w, surface_h, clamp_bounds);

        entry
            .window
            .move_without_redraw(clamped_x, clamped_y, None, true)?;
        entry.screen_rect = RectI32::new(
            clamped_x,
            clamped_y,
            clamped_x.saturating_add(surface_w),
            clamped_y.saturating_add(surface_h),
        );
        self.custom_positions
            .insert(target_hwnd, (clamped_x, clamped_y));

        trace!(
            module = MODULE_NAME,
            action = "set_anchor_position",
            target_hwnd = target_hwnd.as_i64(),
            x = clamped_x,
            y = clamped_y,
            "Moved floating anchor via 0-pixel SetWindowPos"
        );
        Ok(())
    }

    /// Revokes OLE drop targets and destroys all active floating anchor windows.
    pub fn shutdown_all(&mut self) {
        self.entries.clear();
        self.manual_anchors.clear();
        self.pip_badge_anchors.clear();
        self.pip_minimized_anchors.clear();
        self.custom_positions.clear();
        self.exe_icon_cache.clear();
        self.hwnd_icon_cache.clear();
    }

    fn collect_eligible_candidates(
        &self,
        z_ordered_windows: Option<&[HwndId]>,
        excluded_pid: Option<u32>,
        rules: &CompiledAppRules,
    ) -> Vec<CandidateWindowInfo> {
        let mut ordered_hwnds: Vec<HwndId> = match z_ordered_windows {
            Some(slice) => slice.to_vec(),
            None => {
                let mut list = enumerate_visible_top_level_windows(excluded_pid);
                for &pip_hwnd in &self.pip_minimized_anchors {
                    if !list.contains(&pip_hwnd) {
                        list.push(pip_hwnd);
                    }
                }
                list
            }
        };

        let mut seen = HashSet::with_capacity(ordered_hwnds.len());
        ordered_hwnds.retain(|hwnd| seen.insert(*hwnd));

        let mut out = Vec::with_capacity(ordered_hwnds.len());
        for hwnd in ordered_hwnds {
            if !is_valid_window(hwnd) || is_window_cloaked(hwnd) {
                continue;
            }

            let is_pip_min = self.pip_minimized_anchors.contains(&hwnd);
            if !is_pip_min && !is_window_visible(hwnd) {
                continue;
            }

            let class_name = get_window_class_name(hwnd);
            if class_name.is_empty() || is_shell_or_system_blacklisted_class(&class_name) {
                continue;
            }

            let proc_info = get_window_process_info(hwnd);
            if let Some(ex_pid) = excluded_pid {
                if proc_info.as_ref().is_some_and(|p| p.pid == ex_pid) {
                    continue;
                }
            }

            let (exe_name, exe_path) = match proc_info {
                Some(info) => (info.exe_name, info.exe_path),
                None => (String::new(), String::new()),
            };

            if !rules.is_process_allowed(&exe_name) {
                continue;
            }

            let is_minimized = is_window_minimized(hwnd);
            let bounds = if is_minimized {
                None
            } else {
                get_extended_frame_bounds(hwnd)
                    .ok()
                    .filter(|r| r.width() > 0 && r.height() > 0)
            };

            if !is_pip_min && !is_minimized && bounds.is_none() {
                continue;
            }

            let title = get_window_title(hwnd);
            out.push(CandidateWindowInfo {
                hwnd,
                exe_name,
                exe_path,
                title,
                bounds,
                is_minimized,
            });
        }

        out
    }

    fn resolve_cached_icon_bgra32(&mut self, hwnd: HwndId, exe_path: &str) -> Option<Arc<[u8]>> {
        const MAX_EXE_ICON_CACHE_ENTRIES: usize = 128;
        const MAX_HWND_ICON_CACHE_ENTRIES: usize = 128;

        if !exe_path.is_empty() {
            let key = exe_path.to_lowercase();
            if let Some(cached) = self.exe_icon_cache.get(&key) {
                return cached.clone();
            }
            if self.exe_icon_cache.len() >= MAX_EXE_ICON_CACHE_ENTRIES {
                self.exe_icon_cache.clear();
            }
            let extracted = extract_window_or_exe_icon_premultiplied_bgra32(hwnd, exe_path)
                .filter(|bytes| bytes.len() == ICON_PREMUL_BYTE_LEN)
                .map(Arc::<[u8]>::from);
            self.exe_icon_cache.insert(key, extracted.clone());
            return extracted;
        }

        if let Some(cached) = self.hwnd_icon_cache.get(&hwnd) {
            return cached.clone();
        }
        if self.hwnd_icon_cache.len() >= MAX_HWND_ICON_CACHE_ENTRIES {
            self.hwnd_icon_cache
                .retain(|cached_hwnd, _| is_valid_window(*cached_hwnd));
            if self.hwnd_icon_cache.len() >= MAX_HWND_ICON_CACHE_ENTRIES {
                self.hwnd_icon_cache.clear();
            }
        }
        let extracted = extract_window_or_exe_icon_premultiplied_bgra32(hwnd, "")
            .filter(|bytes| bytes.len() == ICON_PREMUL_BYTE_LEN)
            .map(Arc::<[u8]>::from);
        self.hwnd_icon_cache.insert(hwnd, extracted.clone());
        extracted
    }
}


#[cfg(test)]
mod tests;
