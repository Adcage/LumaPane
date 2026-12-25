
use lumapane_core::{HwndId, RectI32};
use lumapane_win32::{
    scale_dip_to_px, scale_dip_to_px_f32,
    Win32Result,
};
use tracing::trace;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey;
use windows::Win32::UI::WindowsAndMessaging::HWND_TOPMOST;

use crate::d2d::{D2dContext, PixelSize};
use crate::layered_hwnd::LayeredSurfaceWindow;


use super::geometry::*;
use super::render::{draw_crop_overlay_frame, is_crop_overlay_above_target};
use super::types::*;

pub(super) struct ActiveCropSession {
    pub(super) window: LayeredSurfaceWindow,
    pub(super) target_hwnd: HwndId,
    pub(super) dpi: u32,
    pub(super) visible_bounds: RectI32,
    pub(super) candidates: Vec<RectI32>,
    pub(super) snap_x_edges: Vec<i32>,
    pub(super) snap_y_edges: Vec<i32>,
    pub(super) temporarily_revealed_pip_source: bool,
    pub(super) phase: CropInteractionPhase,
    pub(super) hovered_block: Option<RectI32>,
    pub(super) selection: Option<RectI32>,
    pub(super) action_bar: Option<ActionBarLayout>,
    pub(super) hovered_handle: Option<CropHandle>,
    pub(super) hovered_button: Option<CropActionButton>,
    pub(super) gesture: Option<ActivePointerGesture>,
    pub(super) registered_enter_hotkey: bool,
    pub(super) registered_esc_hotkey: bool,
    pub(super) return_was_down: bool,
    pub(super) escape_was_down: bool,
    pub(super) last_render_key: Option<CropRenderCacheKey>,
}

impl Drop for ActiveCropSession {
    fn drop(&mut self) {
        if self.registered_enter_hotkey {
            unsafe {
                let _ = UnregisterHotKey(self.window.hwnd(), CROP_HOTKEY_ID_CONFIRM);
            }
            self.registered_enter_hotkey = false;
        }
        if self.registered_esc_hotkey {
            unsafe {
                let _ = UnregisterHotKey(self.window.hwnd(), CROP_HOTKEY_ID_CANCEL);
            }
            self.registered_esc_hotkey = false;
        }
    }
}

impl ActiveCropSession {
    pub(super) fn build_snap_edges(visible_bounds: RectI32, candidates: &[RectI32]) -> (Vec<i32>, Vec<i32>) {
        let mut xs = Vec::with_capacity(candidates.len() * 2 + 2);
        let mut ys = Vec::with_capacity(candidates.len() * 2 + 2);
        xs.push(visible_bounds.left);
        xs.push(visible_bounds.right);
        ys.push(visible_bounds.top);
        ys.push(visible_bounds.bottom);
        for c in candidates {
            xs.push(c.left);
            xs.push(c.right);
            ys.push(c.top);
            ys.push(c.bottom);
        }
        xs.sort_unstable();
        xs.dedup();
        ys.sort_unstable();
        ys.dedup();
        (xs, ys)
    }

    pub(super) fn current_selection_screen_rect(&self) -> Option<RectI32> {
        match self.phase {
            CropInteractionPhase::HoverSnap => self.hovered_block,
            CropInteractionPhase::FreehandDrag | CropInteractionPhase::FineTune => self.selection,
        }
    }

    pub(super) fn min_selection_px(&self) -> i32 {
        scale_dip_to_px(CROP_MIN_BLOCK_SIZE_DIP, self.dpi).max(1)
    }

    pub(super) fn drag_threshold_px(&self) -> i32 {
        scale_dip_to_px(CROP_DRAG_THRESHOLD_DIP, self.dpi).max(2)
    }

    pub(super) fn snap_threshold_px(&self) -> i32 {
        scale_dip_to_px(CROP_EDGE_SNAP_THRESHOLD_DIP, self.dpi).max(1)
    }

    pub(super) fn handle_hit_radius_px(&self) -> i32 {
        scale_dip_to_px(CROP_HANDLE_HIT_RADIUS_DIP, self.dpi).max(6)
    }

    pub(super) fn recompute_layout(&mut self) {
        if self.phase == CropInteractionPhase::FineTune {
            if let Some(sel) = self.selection {
                self.action_bar = Some(compute_action_bar_layout(
                    sel,
                    self.visible_bounds,
                    self.dpi,
                ));
                return;
            }
        }
        self.action_bar = None;
    }

    pub(super) fn hit_test_action_button(&self, screen_pt: (i32, i32)) -> Option<CropActionButton> {
        let layout = self.action_bar.as_ref()?;
        CropActionButton::ALL.into_iter().find(|&btn| {
            layout.button_screen_rects[btn.index()].contains_point(screen_pt.0, screen_pt.1)
        })
    }

    pub(super) fn hit_test_handle(&self, screen_pt: (i32, i32)) -> Option<CropHandle> {
        if self.phase != CropInteractionPhase::FineTune {
            return None;
        }
        let sel = self.selection?;
        let radius = i64::from(self.handle_hit_radius_px());
        let max_d2 = radius * radius;
        let mut best: Option<(CropHandle, i64)> = None;

        for handle in CropHandle::ALL {
            let (hx, hy) = handle.center_on_rect(sel);
            let dx = i64::from(screen_pt.0) - i64::from(hx);
            let dy = i64::from(screen_pt.1) - i64::from(hy);
            let d2 = dx * dx + dy * dy;
            if d2 <= max_d2 {
                match best {
                    Some((_, prev_d2)) if d2 >= prev_d2 => {}
                    _ => best = Some((handle, d2)),
                }
            }
        }

        best.map(|(h, _)| h)
    }

    pub(super) fn compute_freehand_rect(&self, anchor_pt: (i32, i32), live_pt: (i32, i32)) -> RectI32 {
        let bounds = self.visible_bounds;
        let snap_px = self.snap_threshold_px();
        let eff_min_w = self.min_selection_px().min(bounds.width().max(1));
        let eff_min_h = self.min_selection_px().min(bounds.height().max(1));

        let ax = snap_coordinate_in_range(
            anchor_pt.0,
            bounds.left,
            bounds.right,
            &self.snap_x_edges,
            snap_px,
        );
        let ay = snap_coordinate_in_range(
            anchor_pt.1,
            bounds.top,
            bounds.bottom,
            &self.snap_y_edges,
            snap_px,
        );
        let lx = snap_coordinate_in_range(
            live_pt.0,
            bounds.left,
            bounds.right,
            &self.snap_x_edges,
            snap_px,
        );
        let ly = snap_coordinate_in_range(
            live_pt.1,
            bounds.top,
            bounds.bottom,
            &self.snap_y_edges,
            snap_px,
        );

        let mut left = ax.min(lx);
        let mut right = ax.max(lx);
        if right.saturating_sub(left) < eff_min_w {
            if live_pt.0 >= anchor_pt.0 {
                right = left.saturating_add(eff_min_w).min(bounds.right);
                left = right.saturating_sub(eff_min_w).max(bounds.left);
            } else {
                left = right.saturating_sub(eff_min_w).max(bounds.left);
                right = left.saturating_add(eff_min_w).min(bounds.right);
            }
        }

        let mut top = ay.min(ly);
        let mut bottom = ay.max(ly);
        if bottom.saturating_sub(top) < eff_min_h {
            if live_pt.1 >= anchor_pt.1 {
                bottom = top.saturating_add(eff_min_h).min(bounds.bottom);
                top = bottom.saturating_sub(eff_min_h).max(bounds.top);
            } else {
                top = bottom.saturating_sub(eff_min_h).max(bounds.top);
                bottom = top.saturating_add(eff_min_h).min(bounds.bottom);
            }
        }

        RectI32::new(left, top, right, bottom)
    }

    pub(super) fn compute_panned_rect(
        &self,
        initial: RectI32,
        down_pt: (i32, i32),
        live_pt: (i32, i32),
    ) -> RectI32 {
        let bounds = self.visible_bounds;
        let w = initial.width().clamp(1, bounds.width().max(1));
        let h = initial.height().clamp(1, bounds.height().max(1));
        let dx = live_pt.0.saturating_sub(down_pt.0);
        let dy = live_pt.1.saturating_sub(down_pt.1);

        let max_left = bounds.right.saturating_sub(w).max(bounds.left);
        let max_top = bounds.bottom.saturating_sub(h).max(bounds.top);

        let raw_left = initial.left.saturating_add(dx).clamp(bounds.left, max_left);
        let raw_top = initial.top.saturating_add(dy).clamp(bounds.top, max_top);

        RectI32::new(
            raw_left,
            raw_top,
            raw_left.saturating_add(w),
            raw_top.saturating_add(h),
        )
    }

    pub(super) fn update_hover_targets(&mut self, screen_pt: (i32, i32)) {
        if self.phase == CropInteractionPhase::HoverSnap && self.gesture.is_none() {
            self.hovered_block = find_smallest_enclosing_block(screen_pt, &self.candidates);
        }

        if self.phase == CropInteractionPhase::FineTune {
            self.hovered_button = self.hit_test_action_button(screen_pt);
            self.hovered_handle = if self.hovered_button.is_some() {
                None
            } else {
                self.hit_test_handle(screen_pt)
            };
        } else {
            self.hovered_button = None;
            self.hovered_handle = None;
        }
    }

    pub(super) fn on_pointer_move(&mut self, screen_pt: (i32, i32)) {
        match self.gesture {
            Some(ActivePointerGesture::HoverPress { down_pt, .. }) => {
                let thresh = self.drag_threshold_px();
                if (screen_pt.0 - down_pt.0).abs() >= thresh
                    || (screen_pt.1 - down_pt.1).abs() >= thresh
                {
                    self.phase = CropInteractionPhase::FreehandDrag;
                    self.hovered_block = None;
                    self.gesture = Some(ActivePointerGesture::Freehand { anchor_pt: down_pt });
                    self.selection = Some(self.compute_freehand_rect(down_pt, screen_pt));
                    self.recompute_layout();
                }
            }
            Some(ActivePointerGesture::OutsideFineTunePress { down_pt }) => {
                let thresh = self.drag_threshold_px();
                if (screen_pt.0 - down_pt.0).abs() >= thresh
                    || (screen_pt.1 - down_pt.1).abs() >= thresh
                {
                    self.phase = CropInteractionPhase::FreehandDrag;
                    self.gesture = Some(ActivePointerGesture::Freehand { anchor_pt: down_pt });
                    self.selection = Some(self.compute_freehand_rect(down_pt, screen_pt));
                    self.recompute_layout();
                }
            }
            Some(ActivePointerGesture::Freehand { anchor_pt }) => {
                self.selection = Some(self.compute_freehand_rect(anchor_pt, screen_pt));
            }
            Some(ActivePointerGesture::ResizeHandle {
                handle,
                initial_rect,
            }) => {
                let resized = apply_eight_handle_resize(
                    initial_rect,
                    handle,
                    screen_pt.0,
                    screen_pt.1,
                    self.visible_bounds,
                    self.min_selection_px(),
                    &self.snap_x_edges,
                    &self.snap_y_edges,
                    self.snap_threshold_px(),
                );
                self.selection = Some(resized);
                self.recompute_layout();
                self.hovered_handle = Some(handle);
            }
            Some(ActivePointerGesture::InteriorPan {
                down_pt,
                initial_rect,
            }) => {
                let panned = self.compute_panned_rect(initial_rect, down_pt, screen_pt);
                self.selection = Some(panned);
                self.recompute_layout();
            }
            Some(ActivePointerGesture::ActionButtonPress { .. }) => {
                self.hovered_button = self.hit_test_action_button(screen_pt);
            }
            None => {
                self.update_hover_targets(screen_pt);
            }
        }
    }

    pub(super) fn on_left_down(&mut self, screen_pt: (i32, i32)) {
        match self.phase {
            CropInteractionPhase::HoverSnap => {
                let snapped = find_smallest_enclosing_block(screen_pt, &self.candidates)
                    .or(self.hovered_block);
                self.hovered_block = snapped;
                self.gesture = Some(ActivePointerGesture::HoverPress {
                    down_pt: screen_pt,
                    snapped_block: snapped,
                });
            }
            CropInteractionPhase::FreehandDrag => {
                self.gesture = Some(ActivePointerGesture::Freehand {
                    anchor_pt: screen_pt,
                });
                self.selection = Some(self.compute_freehand_rect(screen_pt, screen_pt));
            }
            CropInteractionPhase::FineTune => {
                if let Some(btn) = self.hit_test_action_button(screen_pt) {
                    self.hovered_button = Some(btn);
                    self.gesture = Some(ActivePointerGesture::ActionButtonPress { button: btn });
                    return;
                }

                if let Some(handle) = self.hit_test_handle(screen_pt) {
                    if let Some(sel) = self.selection {
                        self.hovered_handle = Some(handle);
                        self.gesture = Some(ActivePointerGesture::ResizeHandle {
                            handle,
                            initial_rect: sel,
                        });
                        return;
                    }
                }

                if let Some(sel) = self.selection {
                    if sel.contains_point(screen_pt.0, screen_pt.1) {
                        self.gesture = Some(ActivePointerGesture::InteriorPan {
                            down_pt: screen_pt,
                            initial_rect: sel,
                        });
                        return;
                    }
                }

                self.gesture =
                    Some(ActivePointerGesture::OutsideFineTunePress { down_pt: screen_pt });
            }
        }
    }

    pub(super) fn on_left_up(&mut self, screen_pt: (i32, i32)) -> Option<PendingGestureCommand> {
        let gesture = self.gesture.take()?;

        match gesture {
            ActivePointerGesture::HoverPress {
                down_pt,
                snapped_block,
            } => {
                let thresh = self.drag_threshold_px();
                if (screen_pt.0 - down_pt.0).abs() >= thresh
                    || (screen_pt.1 - down_pt.1).abs() >= thresh
                {
                    self.phase = CropInteractionPhase::FineTune;
                    self.selection = Some(self.compute_freehand_rect(down_pt, screen_pt));
                    self.hovered_block = None;
                    self.recompute_layout();
                } else if let Some(block) =
                    find_smallest_enclosing_block(screen_pt, &self.candidates).or(snapped_block)
                {
                    self.phase = CropInteractionPhase::FineTune;
                    self.selection = Some(block);
                    self.hovered_block = None;
                    self.recompute_layout();
                }
                self.update_hover_targets(screen_pt);
                None
            }
            ActivePointerGesture::Freehand { anchor_pt } => {
                self.phase = CropInteractionPhase::FineTune;
                self.selection = Some(self.compute_freehand_rect(anchor_pt, screen_pt));
                self.recompute_layout();
                self.update_hover_targets(screen_pt);
                None
            }
            ActivePointerGesture::ResizeHandle {
                handle,
                initial_rect,
            } => {
                let resized = apply_eight_handle_resize(
                    initial_rect,
                    handle,
                    screen_pt.0,
                    screen_pt.1,
                    self.visible_bounds,
                    self.min_selection_px(),
                    &self.snap_x_edges,
                    &self.snap_y_edges,
                    self.snap_threshold_px(),
                );
                self.selection = Some(resized);
                self.recompute_layout();
                self.update_hover_targets(screen_pt);
                None
            }
            ActivePointerGesture::InteriorPan {
                down_pt,
                initial_rect,
            } => {
                let panned = self.compute_panned_rect(initial_rect, down_pt, screen_pt);
                self.selection = Some(panned);
                self.recompute_layout();
                self.update_hover_targets(screen_pt);
                None
            }
            ActivePointerGesture::OutsideFineTunePress { .. } => {
                self.update_hover_targets(screen_pt);
                None
            }
            ActivePointerGesture::ActionButtonPress { button } => {
                let hit = self.hit_test_action_button(screen_pt);
                self.update_hover_targets(screen_pt);
                if hit == Some(button) {
                    match button {
                        CropActionButton::Confirm => Some(PendingGestureCommand::Confirm),
                        CropActionButton::ResetFull => Some(PendingGestureCommand::ResetFull),
                        CropActionButton::Cancel => Some(PendingGestureCommand::Cancel),
                    }
                } else {
                    None
                }
            }
        }
    }

    pub(super) fn pressed_action_button(&self) -> Option<CropActionButton> {
        match self.gesture {
            Some(ActivePointerGesture::ActionButtonPress { button }) => Some(button),
            _ => None,
        }
    }

    pub(super) fn render_key(&self) -> CropRenderCacheKey {
        CropRenderCacheKey {
            visible_bounds: self.visible_bounds,
            phase: self.phase,
            selection: self.current_selection_screen_rect(),
            hovered_handle: self.hovered_handle,
            hovered_button: self.hovered_button,
            pressed_button: self.pressed_action_button(),
        }
    }

    pub(super) fn render_if_needed(&mut self, d2d: &mut D2dContext, raise_topmost: bool) -> Win32Result<()> {
        let next_key = self.render_key();
        let origin = (self.visible_bounds.left, self.visible_bounds.top);
        if !raise_topmost && self.last_render_key == Some(next_key) {
            if !is_crop_overlay_above_target(self.window.hwnd_id(), self.target_hwnd) {
                self.window
                    .move_without_redraw(origin.0, origin.1, Some(HWND_TOPMOST), true)?;
            }
            return Ok(());
        }

        let width = self.visible_bounds.width().max(1) as u32;
        let height = self.visible_bounds.height().max(1) as u32;
        let size = PixelSize::new_clamped(width, height);
        let dpi = self.dpi;
        let phase = self.phase;
        let selection_opt = next_key.selection;
        let action_bar_opt = self.action_bar;
        let hovered_handle = self.hovered_handle;
        let hovered_button = self.hovered_button;
        let pressed_button = next_key.pressed_button;
        let insert_after = Some(HWND_TOPMOST);

        let badge_font_px = scale_dip_to_px_f32(12.0, dpi).max(10.0);
        let badge_fmt = d2d.create_text_format(UI_FONT_FAMILY, badge_font_px, true)?;
        let _ = unsafe { badge_fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) };
        let _ = unsafe { badge_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) };

        self.window.render_and_commit(
            d2d,
            origin.0,
            origin.1,
            size,
            255,
            insert_after,
            true,
            |rt, _dw, surface_sz| {
                draw_crop_overlay_frame(
                    rt,
                    &badge_fmt,
                    surface_sz,
                    origin,
                    dpi,
                    phase,
                    selection_opt,
                    action_bar_opt,
                    hovered_handle,
                    hovered_button,
                    pressed_button,
                )
            },
        )?;

        self.last_render_key = Some(next_key);
        trace!(
            module = MODULE_NAME,
            action = "render_crop_overlay",
            target_hwnd = self.target_hwnd.as_i64(),
            phase = ?self.phase,
            "Rendered CropSelectorOverlay Direct2D frame"
        );
        Ok(())
    }
}
