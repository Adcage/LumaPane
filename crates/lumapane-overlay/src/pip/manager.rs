use std::collections::{HashSet, VecDeque};
use std::rc::Rc;

use lumapane_core::{
    AppConfig, CompiledAppRules, HwndId, NormalizedCropRect, RectI32,
    WindowMatchTarget,
};
use lumapane_win32::{
    enumerate_visible_top_level_windows, get_dpi_for_hwnd, get_extended_frame_bounds, get_window_class_name,
    get_window_process_info, get_window_title, hwnd_from_id,
    is_shell_or_system_blacklisted_class, is_valid_window, is_window_cloaked, is_window_minimized,
    is_window_visible, Win32Error,
    Win32Result, WindowStateRegistry,
};
use tracing::{debug, info, warn};
use windows::Win32::Foundation::POINT;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetCursorPos,
    GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_TOP, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE,
    SW_RESTORE,
};

use crate::anchors::AnchorOverlayManager;
use crate::d2d::D2dContext;
use crate::layered_hwnd::{LayeredSurfaceWindow, LayeredWindowOptions};


use super::geometry::*;
use super::render::capture_window_print_surface;
use super::types::*;
use super::{DwmThumbnailGuard, PipHostWindow};


impl PipManager {
    /// Creates an empty Picture-in-Picture manager.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` when periodic UI ticks are needed to drive active PiP hover/mini-bar states.
    #[must_use]
    pub fn needs_periodic_tick(&self) -> bool {
        !self.sessions.is_empty()
    }

    /// Returns the total number of active PiP sessions (including anchor-minimized PiP sessions).
    #[must_use]
    pub fn active_pip_count(&self) -> usize {
        self.sessions.len()
    }

    /// Returns the number of currently visible (non-anchor-minimized) PiP windows.
    #[must_use]
    pub fn visible_pip_count(&self) -> usize {
        self.sessions
            .values()
            .filter(|s| !s.minimized_to_anchor)
            .count()
    }

    /// Returns `true` if `target_hwnd` currently has an active PiP session.
    #[must_use]
    pub fn has_pip(&self, target_hwnd: HwndId) -> bool {
        self.sessions.contains_key(&target_hwnd)
    }

    /// Returns a diagnostic snapshot of `target_hwnd`'s active PiP session, if any.
    #[must_use]
    pub fn pip_session_snapshot(&self, target_hwnd: HwndId) -> Option<PipSessionSnapshot> {
        self.sessions.get(&target_hwnd).map(PipSession::snapshot)
    }

    /// Returns all target window handles currently managed in PiP sessions.
    #[must_use]
    pub fn active_target_hwnds(&self) -> Vec<HwndId> {
        self.sessions.keys().copied().collect()
    }

    /// Returns the source window handle whose visible PiP host or mini-bar covers `cursor`,
    /// searching most recently created/interacted sessions first.
    #[must_use]
    pub fn target_hwnd_at_point(&self, cursor: (i32, i32)) -> Option<HwndId> {
        for &target_hwnd in self.session_order.iter().rev() {
            let Some(session) = self.sessions.get(&target_hwnd) else {
                continue;
            };
            if session.minimized_to_anchor {
                continue;
            }
            if session.displayed_rect.contains_point(cursor.0, cursor.1) {
                return Some(target_hwnd);
            }
            if session.minibar_visible
                && session
                    .minibar_layout
                    .is_some_and(|layout| layout.screen_rect.contains_point(cursor.0, cursor.1))
            {
                return Some(target_hwnd);
            }
        }
        None
    }

    /// Returns the most recently created/restored visible PiP session's source window handle,
    /// falling back to any active PiP session when all sessions are anchor-minimized.
    #[must_use]
    pub fn most_recent_active_target_hwnd(&self) -> Option<HwndId> {
        for &target_hwnd in self.session_order.iter().rev() {
            if let Some(session) = self.sessions.get(&target_hwnd) {
                if !session.minimized_to_anchor {
                    return Some(target_hwnd);
                }
            }
        }
        self.session_order
            .iter()
            .rev()
            .copied()
            .find(|hwnd| self.sessions.contains_key(hwnd))
    }

    /// Returns `true` if `target_hwnd`'s PiP window is actively being dragged or corner-resized.
    #[must_use]
    pub fn is_user_interacting(&self, target_hwnd: HwndId) -> bool {
        self.sessions
            .get(&target_hwnd)
            .is_some_and(|s| s.drag_session.is_some() || s.resize_session.is_some())
    }

    /// Returns the active runtime `hide_original_window` override, if set via toolbar or settings.
    #[must_use]
    pub fn hide_original_override(&self) -> Option<bool> {
        self.hide_original_override
    }

    /// Returns the currently displayed native tooltip text for a hovered `PipMiniBar` button, if any.
    #[must_use]
    pub fn active_tooltip_text(&self) -> Option<&str> {
        self.tooltip_visible_text.as_deref()
    }

    /// Returns the screen-space bounding rectangle of the currently visible `PipMiniBar` tooltip, if any.
    #[must_use]
    pub fn tooltip_screen_rect(&self) -> Option<RectI32> {
        self.tooltip_screen_rect
    }

    pub(super) fn hide_minibar_tooltip(&mut self) {
        self.tooltip_hover_target = None;
        self.tooltip_hover_started_ms = None;
        self.tooltip_visible_text = None;
        self.tooltip_screen_rect = None;
        if let Some(tip) = self.tooltip_window.as_mut() {
            let _ = tip.hide();
        }
    }

    /// Returns the screen-space bounding box of `btn` on `target_hwnd`'s top mini-control bar,
    /// when the session exists and its mini-bar layout has been computed.
    #[must_use]
    pub fn minibar_button_screen_rect(
        &self,
        target_hwnd: HwndId,
        btn: PipMiniBarButton,
    ) -> Option<RectI32> {
        let session = self.sessions.get(&target_hwnd)?;
        if !session.minibar_visible {
            return None;
        }
        let layout = session.minibar_layout?;
        let client_rc = layout.button_client_rects[btn.index()];
        let ox = layout.screen_rect.left;
        let oy = layout.screen_rect.top;
        Some(RectI32::new(
            ox.saturating_add(client_rc.left),
            oy.saturating_add(client_rc.top),
            ox.saturating_add(client_rc.right),
            oy.saturating_add(client_rc.bottom),
        ))
    }

    /// Synchronizes `WDA_EXCLUDEFROMCAPTURE` / `WDA_NONE` across all active PiP windows and mini-bars.
    pub fn set_exclude_from_capture(&mut self, exclude: bool) {
        for session in self.sessions.values_mut() {
            let _ = session.host.set_exclude_from_capture(exclude);
            let _ = session.minibar.set_exclude_from_capture(exclude);
        }
    }

    /// Updates the runtime `hide_original_window` override (`ToolbarCommand::SetPipHideOriginal(bool)`)
    /// and live-hides or live-restores all active PiP source windows through [`WindowStateRegistry`].
    pub fn set_hide_original_override(
        &mut self,
        hide: bool,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        self.hide_original_override = Some(hide);
        let targets: Vec<HwndId> = self.sessions.keys().copied().collect();

        for target_hwnd in targets {
            if !is_valid_window(target_hwnd) {
                self.on_target_destroyed(target_hwnd, registry);
                continue;
            }

            let currently_hidden = self
                .sessions
                .get(&target_hwnd)
                .is_some_and(|s| s.hide_original_active)
                || registry
                    .entry(target_hwnd)
                    .is_some_and(|e| e.pip_hidden_active);

            if hide && !currently_hidden {
                registry.enter_pip_keepalive_hide(target_hwnd)?;
                if let Some(session) = self.sessions.get_mut(&target_hwnd) {
                    session.hide_original_active = true;
                }
            } else if !hide && currently_hidden {
                registry.exit_pip_restore(target_hwnd)?;
                if let Some(session) = self.sessions.get_mut(&target_hwnd) {
                    session.hide_original_active = false;
                }
            }
        }

        Ok(())
    }

    /// Toggles Picture-in-Picture mode for `target_hwnd`:
    /// spawns a new PiP window and returns `Ok(true)` when inactive, or exits PiP and restores
    /// `target_hwnd` returning `Ok(false)` when already active.
    pub fn toggle_pip(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
        initial_crop: Option<NormalizedCropRect>,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<bool> {
        if self.sessions.contains_key(&target_hwnd) {
            let _ = self.exit_pip(target_hwnd, registry)?;
            return Ok(false);
        }

        self.create_pip_session(d2d, target_hwnd, initial_crop, config, registry)?;
        Ok(true)
    }

    /// Exits an active PiP session for `target_hwnd`, unregistering its DWM thumbnail, destroying
    /// `PipHost` and `PipMiniBar`, and restoring the original window via [`WindowStateRegistry::exit_pip_restore`].
    pub fn exit_pip(
        &mut self,
        target_hwnd: HwndId,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<bool> {
        self.exit_pip_internal(target_hwnd, false, registry)
    }

    /// Updates or clears the normalized `rcSource` crop region for an active PiP window,
    /// reshaping `base_rect` to preserve the cropped aspect ratio and updating DWM thumbnail properties.
    pub fn set_crop_rect(
        &mut self,
        target_hwnd: HwndId,
        crop: Option<NormalizedCropRect>,
    ) -> Win32Result<()> {
        if !is_valid_window(target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        let sanitized_crop = crop.map(|mut c| {
            c.clamp();
            c
        });

        let work_rect = query_work_rect_for_window(target_hwnd);
        let session = self
            .sessions
            .get_mut(&target_hwnd)
            .ok_or(Win32Error::InvalidWindow(target_hwnd))?;

        if let Some(ref thumb) = session.thumbnail {
            if let Ok(sz) = thumb.query_source_size(target_hwnd) {
                session.source_size = sz;
            }
        }

        let crop_px = compute_crop_pixel_rect(
            session.source_size.0,
            session.source_size.1,
            sanitized_crop.clone(),
        );
        let new_aspect = sanitize_aspect_ratio(
            (crop_px.width().max(1) as f32) / (crop_px.height().max(1) as f32),
        );

        let dpi = get_dpi_for_hwnd(session.host.hwnd_id());
        let (min_w, max_w) = compute_pip_width_limits(dpi, work_rect);
        let max_h =
            (((work_rect.height().max(200) as f32) * PIP_WORK_AREA_MAX_HEIGHT_RATIO).round()
                as i32)
                .max(64);

        let mut next_w = session.base_rect.width().clamp(min_w, max_w);
        let mut next_h = ((next_w as f32) / new_aspect).round().max(1.0) as i32;
        if next_h > max_h {
            next_h = max_h;
            next_w = ((next_h as f32) * new_aspect).round().max(1.0) as i32;
        }

        let center_x = session
            .base_rect
            .left
            .saturating_add(session.base_rect.width() / 2);
        let center_y = session
            .base_rect
            .top
            .saturating_add(session.base_rect.height() / 2);
        let (bx, by) = clamp_rect_top_left(
            center_x.saturating_sub(next_w / 2),
            center_y.saturating_sub(next_h / 2),
            next_w,
            next_h,
            work_rect,
        );
        let next_base = RectI32::new(bx, by, bx.saturating_add(next_w), by.saturating_add(next_h));

        session.crop_rect = sanitized_crop.clone();
        session.crop_pixel_rect = crop_px;
        session.aspect_ratio = new_aspect;
        session.base_rect = next_base;
        session.hover_zoomed = false;
        session.displayed_rect = next_base;

        session.host.update_crop_in_paint_state(sanitized_crop);
        if !session.minimized_to_anchor {
            session.host.set_bounds(session.displayed_rect, true)?;
        }
        session.sync_dwm_thumbnail()?;

        debug!(
            module = MODULE_NAME,
            action = "set_crop_rect",
            target_hwnd = target_hwnd.as_i64(),
            crop_w = crop_px.width(),
            crop_h = crop_px.height(),
            "Updated PiP DWM rcSource crop region and aspect-locked window dimensions"
        );
        Ok(())
    }

    /// Explicitly sets Interact mode on an active PiP session, returning the updated state.
    pub fn set_interact(&mut self, target_hwnd: HwndId, enabled: bool) -> Win32Result<bool> {
        let session = self
            .sessions
            .get_mut(&target_hwnd)
            .ok_or(Win32Error::InvalidWindow(target_hwnd))?;

        session.interact_enabled = enabled;
        session.drag_session = None;
        session.host.set_keyboard_activation_allowed(enabled && !session.pip_click_through);
        if !enabled {
            session.interact_events.clear();
        } else if session.hover_zoomed {
            session.hover_zoomed = false;
            session.displayed_rect = session.base_rect;
            if !session.minimized_to_anchor {
                session.host.set_bounds(session.displayed_rect, true)?;
                session.sync_dwm_thumbnail()?;
            }
        }

        Ok(session.interact_enabled)
    }

    /// Toggles Interact input-forwarding mode on `target_hwnd`'s PiP window and refreshes its mini-bar.
    pub fn toggle_interact(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
    ) -> Win32Result<bool> {
        let current = self
            .sessions
            .get(&target_hwnd)
            .ok_or(Win32Error::InvalidWindow(target_hwnd))?
            .interact_enabled;
        let next = self.set_interact(target_hwnd, !current)?;

        if let Some(session) = self.sessions.get_mut(&target_hwnd) {
            if session.minibar_visible {
                session.refresh_minibar(d2d, true)?;
            }
        }
        Ok(next)
    }

    /// Sets static freeze-frame mode (`PrintWindow` snapshot + DWM thumbnail `fVisible = FALSE`)
    /// or resumes live zero-copy DWM composition (`fVisible = TRUE`).
    pub fn set_frozen(&mut self, target_hwnd: HwndId, frozen: bool) -> Win32Result<bool> {
        if !is_valid_window(target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        if !self.sessions.contains_key(&target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        if frozen {
            let captured_dib = capture_window_print_surface(target_hwnd)?;
            let session = self
                .sessions
                .get_mut(&target_hwnd)
                .ok_or(Win32Error::InvalidWindow(target_hwnd))?;

            let prev_frozen = session.frozen;
            let prev_source_size = session.source_size;
            let prev_crop_px = session.crop_pixel_rect;

            let sz = captured_dib.size();
            session.source_size = (sz.width as i32, sz.height as i32);
            session.crop_pixel_rect = compute_crop_pixel_rect(
                session.source_size.0,
                session.source_size.1,
                session.crop_rect.clone(),
            );
            session.frozen = true;
            if let Err(err) = session.sync_dwm_thumbnail() {
                session.frozen = prev_frozen;
                session.source_size = prev_source_size;
                session.crop_pixel_rect = prev_crop_px;
                return Err(err);
            }
            session.host.set_paint_state(
                true,
                session.crop_rect.clone(),
                Some(Rc::new(captured_dib)),
            );
        } else {
            let session = self
                .sessions
                .get_mut(&target_hwnd)
                .ok_or(Win32Error::InvalidWindow(target_hwnd))?;

            let prev_frozen = session.frozen;
            let prev_source_size = session.source_size;
            let prev_crop_px = session.crop_pixel_rect;

            if let Some(ref thumb) = session.thumbnail {
                if let Ok(sz) = thumb.query_source_size(target_hwnd) {
                    session.source_size = sz;
                    session.crop_pixel_rect =
                        compute_crop_pixel_rect(sz.0, sz.1, session.crop_rect.clone());
                }
            }
            session.frozen = false;
            if let Err(err) = session.sync_dwm_thumbnail() {
                session.frozen = prev_frozen;
                session.source_size = prev_source_size;
                session.crop_pixel_rect = prev_crop_px;
                return Err(err);
            }
            session.host.set_paint_state(false, None, None);
        }

        debug!(
            module = MODULE_NAME,
            action = "set_frozen",
            target_hwnd = target_hwnd.as_i64(),
            frozen,
            "Switched PiP session between live DWM composition and static PrintWindow snapshot"
        );
        Ok(frozen)
    }

    /// Toggles static `PrintWindow` freeze-frame mode on `target_hwnd`'s PiP session and updates its mini-bar.
    pub fn toggle_freeze(
        &mut self,
        d2d: &mut D2dContext,
        target_hwnd: HwndId,
    ) -> Win32Result<bool> {
        let current = self
            .sessions
            .get(&target_hwnd)
            .ok_or(Win32Error::InvalidWindow(target_hwnd))?
            .frozen;
        let next = self.set_frozen(target_hwnd, !current)?;

        if let Some(session) = self.sessions.get_mut(&target_hwnd) {
            if session.minibar_visible {
                session.refresh_minibar(d2d, true)?;
            }
        }
        Ok(next)
    }

    /// Repositions `target_hwnd`'s PiP window to `(x, y)` (clamped within desktop bounds)
    /// without pixel redraw — used by manual drag and `Auto-Move` content avoidance.
    pub fn set_pip_window_position(
        &mut self,
        target_hwnd: HwndId,
        x: i32,
        y: i32,
    ) -> Win32Result<()> {
        let session = self
            .sessions
            .get_mut(&target_hwnd)
            .ok_or(Win32Error::InvalidWindow(target_hwnd))?;

        let w = session.base_rect.width().max(1);
        let h = session.base_rect.height().max(1);
        let work_rect = query_work_rect_for_window(session.host.hwnd_id());
        let clamp_bounds = resolve_clamp_bounds_for_point(
            x.saturating_add(w / 2),
            y.saturating_add(h / 2),
            work_rect,
        );
        let (cx, cy) = clamp_rect_top_left(x, y, w, h, clamp_bounds);

        let next_base = RectI32::new(cx, cy, cx.saturating_add(w), cy.saturating_add(h));
        session.base_rect = next_base;
        session.hover_zoomed = false;
        session.displayed_rect = next_base;

        if !session.minimized_to_anchor {
            if session.host.bounds.width() == w && session.host.bounds.height() == h {
                session.host.move_to(cx, cy)?;
            } else {
                session.host.set_bounds(next_base, true)?;
                session.sync_dwm_thumbnail()?;
            }

            if session.minibar_visible {
                let dpi = get_dpi_for_hwnd(session.host.hwnd_id());
                let layout = compute_minibar_layout(session.displayed_rect, dpi);
                session.minibar.move_without_redraw(
                    layout.screen_rect.left,
                    layout.screen_rect.top,
                    Some(HWND_TOPMOST),
                    true,
                )?;
                session.minibar_layout = Some(layout);
            }
        }

        Ok(())
    }

    /// Drains queued [`PipHostInputEvent`]s captured on `target_hwnd`'s PiP window while
    /// `interact_enabled == true`.
    pub fn drain_interact_events(&mut self, target_hwnd: HwndId) -> Vec<PipHostInputEvent> {
        let Some(session) = self.sessions.get_mut(&target_hwnd) else {
            return Vec::new();
        };

        if !session.interact_enabled {
            session.interact_events.clear();
            return Vec::new();
        }

        let mut out: Vec<PipHostInputEvent> = session.interact_events.drain(..).collect();
        let fresh = session.host.drain_input_events();
        out.extend(fresh);
        out
    }

    /// Shrinks all eligible non-minimized desktop windows into PiP previews (`BatchMacroAction::ShrinkAll`),
    /// returning the count of newly created PiP sessions.
    pub fn shrink_all_non_minimized(
        &mut self,
        d2d: &mut D2dContext,
        candidate_windows: Option<&[HwndId]>,
        excluded_pid: Option<u32>,
        config: &AppConfig,
        rules: &CompiledAppRules,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<usize> {
        let raw_candidates: Vec<HwndId> = match candidate_windows {
            Some(slice) => slice.to_vec(),
            None => enumerate_visible_top_level_windows(excluded_pid),
        };

        let mut seen = HashSet::with_capacity(raw_candidates.len());
        let mut shrunk_count = 0_usize;

        for hwnd in raw_candidates {
            if !seen.insert(hwnd) || self.sessions.contains_key(&hwnd) {
                continue;
            }
            if !is_valid_window(hwnd)
                || !is_window_visible(hwnd)
                || is_window_minimized(hwnd)
                || is_window_cloaked(hwnd)
            {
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

            let exe_name = proc_info.as_ref().map_or("", |info| info.exe_name.as_str());
            if !exe_name.is_empty() && !rules.is_process_allowed(exe_name) {
                continue;
            }
            if exe_name.is_empty()
                && rules.filter_mode() == lumapane_core::RuleFilterMode::Whitelist
            {
                continue;
            }

            let title = get_window_title(hwnd);
            let initial_crop = rules
                .match_saved_profile(&WindowMatchTarget {
                    exe_name,
                    class_name: &class_name,
                    title: &title,
                })
                .and_then(|profile| profile.pip_crop_norm.clone());

            match self.create_pip_session(d2d, hwnd, initial_crop, config, registry) {
                Ok(()) => {
                    shrunk_count += 1;
                }
                Err(err) => {
                    warn!(
                        module = MODULE_NAME,
                        action = "shrink_all_skip_window",
                        target_hwnd = hwnd.as_i64(),
                        error = %err,
                        "Skipped window during ShrinkAll batch PiP creation"
                    );
                }
            }
        }

        info!(
            module = MODULE_NAME,
            action = "shrink_all_non_minimized",
            shrunk_count,
            total_pip_count = self.sessions.len(),
            "Completed ShrinkAll batch PiP operation"
        );
        Ok(shrunk_count)
    }

    /// Hides all currently visible PiP windows into floating desktop anchors with PiP badges
    /// (`BatchMacroAction::MinimizeAllPip`), returning the number of minimized PiP windows.
    pub fn minimize_all_pip_to_anchors(
        &mut self,
        anchors: &mut AnchorOverlayManager,
    ) -> Win32Result<usize> {
        let mut minimized_count = 0_usize;

        for (&target_hwnd, session) in &mut self.sessions {
            if session.minimized_to_anchor {
                continue;
            }

            session.hide_minibar();
            session.hover_zoomed = false;
            session.displayed_rect = session.base_rect;
            session.drag_session = None;
            session.resize_session = None;
            session.minimized_to_anchor = true;
            let _ = session.sync_dwm_thumbnail();
            session.host.hide()?;
            anchors.set_pip_anchor_state(target_hwnd, true, true);
            minimized_count += 1;
        }

        info!(
            module = MODULE_NAME,
            action = "minimize_all_pip_to_anchors",
            minimized_count,
            "Minimized active PiP sessions into floating desktop anchors"
        );
        Ok(minimized_count)
    }

    /// Restores a previously anchor-minimized PiP window when `AnchorCommand::RestorePip(target_hwnd)` fires.
    pub fn restore_minimized_pip(
        &mut self,
        _d2d: &mut D2dContext,
        target_hwnd: HwndId,
        anchors: &mut AnchorOverlayManager,
    ) -> Win32Result<bool> {
        if !is_valid_window(target_hwnd) {
            self.sessions.remove(&target_hwnd);
            self.session_order.retain(|&id| id != target_hwnd);
            anchors.set_pip_anchor_state(target_hwnd, false, false);
            return Ok(false);
        }

        let Some(session) = self.sessions.get_mut(&target_hwnd) else {
            anchors.set_pip_anchor_state(target_hwnd, false, false);
            return Ok(false);
        };

        if !session.minimized_to_anchor {
            anchors.set_pip_anchor_state(target_hwnd, false, false);
            return Ok(false);
        }

        session.minimized_to_anchor = false;
        session.hover_zoomed = false;
        session.displayed_rect = session.base_rect;
        session.host.set_bounds(session.displayed_rect, true)?;
        session.sync_dwm_thumbnail()?;
        if session.frozen {
            session.host.invalidate();
        }
        self.session_order.retain(|&id| id != target_hwnd);
        self.session_order.push(target_hwnd);
        anchors.set_pip_anchor_state(target_hwnd, false, false);

        info!(
            module = MODULE_NAME,
            action = "restore_minimized_pip",
            target_hwnd = target_hwnd.as_i64(),
            "Restored anchor-minimized PiP window"
        );
        Ok(true)
    }

    /// Exits all active and anchor-minimized PiP sessions (`BatchMacroAction::ExitAllPip`) and
    /// restores all original source windows back to their pre-PiP screen placements.
    pub fn exit_all_pip(
        &mut self,
        registry: &mut WindowStateRegistry,
        mut anchors: Option<&mut AnchorOverlayManager>,
    ) -> Win32Result<usize> {
        let targets: Vec<HwndId> = self.sessions.keys().copied().collect();
        let mut exited_count = 0_usize;

        for target_hwnd in targets {
            if let Some(ref mut anchor_mgr) = anchors {
                anchor_mgr.set_pip_anchor_state(target_hwnd, false, false);
            }
            if self.exit_pip_internal(target_hwnd, false, registry)? {
                exited_count += 1;
            }
        }

        info!(
            module = MODULE_NAME,
            action = "exit_all_pip",
            exited_count,
            "Exited all PiP sessions and restored source windows"
        );
        Ok(exited_count)
    }

    /// Queries the live physical cursor position via `GetCursorPos` and advances PiP gestures,
    /// hover zoom, and top mini-control bars.
    pub fn tick(
        &mut self,
        d2d: &mut D2dContext,
        now_ms: u64,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<Vec<PipCommand>> {
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt) }.map_err(|source| Win32Error::WinApi {
            context: "GetCursorPos(PipManager::tick)",
            source,
        })?;
        self.tick_with_cursor(d2d, now_ms, (pt.x, pt.y), config, registry)
    }

    /// Tears down any active PiP session when `target_hwnd` is destroyed externally (`EVENT_OBJECT_DESTROY`).
    pub fn on_target_destroyed(&mut self, target_hwnd: HwndId, registry: &mut WindowStateRegistry) {
        self.session_order.retain(|&id| id != target_hwnd);
        if let Some(mut session) = self.sessions.remove(&target_hwnd) {
            session.teardown_windows();
            debug!(
                module = MODULE_NAME,
                action = "on_target_destroyed",
                target_hwnd = target_hwnd.as_i64(),
                "Cleaned up PiP host, mini-bar, and DWM thumbnail for destroyed target window"
            );
        }
        registry.on_window_destroyed(target_hwnd);
    }

    /// Destroys all active PiP windows (unregistering DWM thumbnails first) and restores every
    /// valid PiP-hidden source window back to its pre-PiP screen placement.
    pub fn shutdown_all(&mut self, registry: &mut WindowStateRegistry) {
        self.hide_minibar_tooltip();
        self.tooltip_window = None;
        let targets: Vec<HwndId> = self.sessions.keys().copied().collect();
        for target_hwnd in targets {
            let _ = self.exit_pip_internal(target_hwnd, false, registry);
        }
    }

    pub(super) fn create_pip_session(
        &mut self,
        _d2d: &mut D2dContext,
        target_hwnd: HwndId,
        initial_crop: Option<NormalizedCropRect>,
        config: &AppConfig,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<()> {
        if !is_valid_window(target_hwnd) {
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        // Snapshot extended frame bounds, DPI, and monitor work area BEFORE keep-alive hiding moves the source window!
        let initial_placement_rect = get_extended_frame_bounds(target_hwnd)?;
        let dpi = get_dpi_for_hwnd(target_hwnd);
        let work_rect = query_work_rect_for_window(target_hwnd);

        let sanitized_crop = initial_crop.map(|mut c| {
            c.clamp();
            c
        });

        let exclude_from_capture = !config.general.allow_screen_capture;
        let mut host = PipHostWindow::create_with_capture_exclusion(exclude_from_capture)?;
        let minibar = LayeredSurfaceWindow::create(LayeredWindowOptions {
            exclude_from_capture,
            ..PIP_MINIBAR_WINDOW_OPTIONS
        })?;
        let thumbnail = DwmThumbnailGuard::register(host.hwnd(), hwnd_from_id(target_hwnd))?;
        let source_size = thumbnail.query_source_size(target_hwnd)?;
        let crop_pixel_rect =
            compute_crop_pixel_rect(source_size.0, source_size.1, sanitized_crop.clone());
        let aspect_ratio = sanitize_aspect_ratio(
            (crop_pixel_rect.width().max(1) as f32) / (crop_pixel_rect.height().max(1) as f32),
        );

        let base_rect = compute_initial_pip_base_rect(
            initial_placement_rect,
            aspect_ratio,
            dpi,
            work_rect,
            self.sessions.len(),
        );

        host.update_crop_in_paint_state(sanitized_crop.clone());
        host.set_bounds(base_rect, true)?;
        thumbnail.update_properties(
            crop_pixel_rect,
            base_rect.width(),
            base_rect.height(),
            true,
        )?;

        let should_hide_original = self
            .hide_original_override
            .unwrap_or(config.pip.hide_original_window);
        if should_hide_original {
            registry.enter_pip_keepalive_hide(target_hwnd)?;
        }

        let session = PipSession {
            thumbnail: Some(thumbnail),
            minibar,
            host,
            target_hwnd,
            source_size,
            crop_rect: sanitized_crop,
            crop_pixel_rect,
            aspect_ratio,
            base_rect,
            displayed_rect: base_rect,
            interact_enabled: false,
            frozen: false,
            hide_original_active: should_hide_original,
            hover_zoomed: false,
            pip_alpha: PIP_OPAQUE_ALPHA,
            pip_click_through: false,
            minimized_to_anchor: false,
            minibar_visible: false,
            minibar_layout: None,
            minibar_hovered_btn: None,
            minibar_mouse_inside: false,
            minibar_pressed_btn: None,
            last_minibar_key: None,
            drag_session: None,
            resize_session: None,
            interact_events: VecDeque::new(),
        };

        info!(
            module = MODULE_NAME,
            action = "create_pip_session",
            target_hwnd = target_hwnd.as_i64(),
            pip_hwnd = session.host.hwnd_id().as_i64(),
            hide_original = should_hide_original,
            pip_w = base_rect.width(),
            pip_h = base_rect.height(),
            "Created hardware DWM Picture-in-Picture session"
        );

        self.sessions.insert(target_hwnd, session);
        self.session_order.retain(|&id| id != target_hwnd);
        self.session_order.push(target_hwnd);
        Ok(())
    }

    pub(super) fn exit_pip_internal(
        &mut self,
        target_hwnd: HwndId,
        activate_target: bool,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<bool> {
        let Some(mut session) = self.sessions.remove(&target_hwnd) else {
            self.session_order.retain(|&id| id != target_hwnd);
            return Ok(false);
        };
        self.session_order.retain(|&id| id != target_hwnd);

        let was_hidden = session.hide_original_active;
        // Unregister DWM thumbnail FIRST, then drop PipMiniBar and PipHostWindow.
        session.teardown_windows();
        drop(session);

        if is_valid_window(target_hwnd) {
            let needs_restore = was_hidden
                || registry
                    .entry(target_hwnd)
                    .is_some_and(|e| e.pip_hidden_active);
            if needs_restore {
                registry.exit_pip_restore(target_hwnd)?;
            }
            if activate_target {
                let _ = activate_restored_target_window(target_hwnd);
            }
        } else {
            registry.on_window_destroyed(target_hwnd);
        }

        info!(
            module = MODULE_NAME,
            action = "exit_pip_session",
            target_hwnd = target_hwnd.as_i64(),
            activate_target,
            "Destroyed PiP session and restored source window state"
        );
        Ok(true)
    }
}

impl Drop for PipManager {
    fn drop(&mut self) {
        for (_, mut session) in self.sessions.drain() {
            session.teardown_windows();
        }
    }
}

pub(super) fn activate_restored_target_window(target_hwnd: HwndId) -> bool {
    if !is_valid_window(target_hwnd) {
        return false;
    }

    let raw_target = hwnd_from_id(target_hwnd);
    unsafe {
        if is_window_minimized(target_hwnd) {
            let _ = ShowWindow(raw_target, SW_RESTORE);
        }

        let fg_hwnd = GetForegroundWindow();
        let current_tid = GetCurrentThreadId();
        let fg_tid = if !fg_hwnd.0.is_null() {
            GetWindowThreadProcessId(fg_hwnd, None)
        } else {
            0
        };
        let target_tid = GetWindowThreadProcessId(raw_target, None);

        let attached_fg = if fg_tid != 0 && fg_tid != current_tid {
            AttachThreadInput(current_tid, fg_tid, true).as_bool()
        } else {
            false
        };
        let attached_target =
            if target_tid != 0 && target_tid != current_tid && target_tid != fg_tid {
                AttachThreadInput(current_tid, target_tid, true).as_bool()
            } else {
                false
            };

        let _ = SetWindowPos(raw_target, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = BringWindowToTop(raw_target);
        let activated = SetForegroundWindow(raw_target).as_bool();

        if attached_target {
            let _ = AttachThreadInput(current_tid, target_tid, false);
        }
        if attached_fg {
            let _ = AttachThreadInput(current_tid, fg_tid, false);
        }

        activated
    }
}

