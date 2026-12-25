
use lumapane_core::{
    AnchorDockPreference, AnchorMouseAction,
    HwndId, RectI32,
};
use lumapane_win32::{
    get_virtual_screen_bounds,
    hwnd_from_id, is_valid_window,
    is_window_minimized, scale_dip_to_px,
};
use tracing::debug;
use windows::Win32::Foundation::BOOL;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId,
    SetForegroundWindow, SetWindowPos, ShowWindow, HWND_TOP, SWP_NOMOVE, SWP_NOSIZE, SW_RESTORE,
};

use crate::d2d::PixelSize;


use super::types::*;

pub(super) fn dispatch_configured_mouse_action(
    action: AnchorMouseAction,
    target_hwnd: HwndId,
    entry: &mut AnchorEntry,
    gestures: &mut Vec<PendingAnchorGesture>,
) {
    match action {
        AnchorMouseAction::Minimize => {
            entry.menu_open = false;
            gestures.push(PendingAnchorGesture::Minimize(target_hwnd));
        }
        AnchorMouseAction::Close => {
            entry.menu_open = false;
            gestures.push(PendingAnchorGesture::Close(target_hwnd));
        }
        AnchorMouseAction::Menu => {
            entry.menu_open = !entry.menu_open;
            if !entry.menu_open {
                entry.hovered_menu_idx = None;
            }
        }
        AnchorMouseAction::None => {}
    }
}

pub(super) struct ThreadInputAttachGuard {
    pub(super) pairs: [(u32, u32, bool); 2],
}

impl ThreadInputAttachGuard {
    pub(super) fn attach_for_activation(current_tid: u32, fg_tid: u32, target_tid: u32) -> Self {
        let mut pairs = [(0, 0, false); 2];

        if fg_tid != 0 && fg_tid != current_tid {
            let attached = unsafe { AttachThreadInput(current_tid, fg_tid, BOOL(1)).as_bool() };
            pairs[0] = (current_tid, fg_tid, attached);
        }

        if target_tid != 0 && target_tid != current_tid && target_tid != fg_tid {
            let attached = unsafe { AttachThreadInput(target_tid, current_tid, BOOL(1)).as_bool() };
            pairs[1] = (target_tid, current_tid, attached);
        }

        Self { pairs }
    }
}

impl Drop for ThreadInputAttachGuard {
    fn drop(&mut self) {
        for &(id_attach, id_to, active) in self.pairs.iter().rev() {
            if active {
                unsafe {
                    let _ = AttachThreadInput(id_attach, id_to, BOOL(0));
                }
            }
        }
    }
}

/// Reliably restores (if minimized) and raises `target_hwnd` to the foreground without touching `GWL_EXSTYLE`.
pub(super) fn activate_target_window(target_hwnd: HwndId) -> bool {
    if !is_valid_window(target_hwnd) {
        return false;
    }

    let raw_target = hwnd_from_id(target_hwnd);
    if is_window_minimized(target_hwnd) {
        unsafe {
            let _ = ShowWindow(raw_target, SW_RESTORE);
        }
    }

    let current_tid = unsafe { GetCurrentThreadId() };
    let fg_hwnd = unsafe { GetForegroundWindow() };
    let fg_tid = if !fg_hwnd.0.is_null() {
        unsafe { GetWindowThreadProcessId(fg_hwnd, None) }
    } else {
        0
    };
    let target_tid = unsafe { GetWindowThreadProcessId(raw_target, None) };

    let _attach_guard =
        ThreadInputAttachGuard::attach_for_activation(current_tid, fg_tid, target_tid);

    unsafe {
        let _ = SetWindowPos(raw_target, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = BringWindowToTop(raw_target);
        let _ = SetForegroundWindow(raw_target);
    }

    debug!(
        module = MODULE_NAME,
        action = "activate_target_window",
        target_hwnd = target_hwnd.as_i64(),
        "Woke anchored target window to foreground"
    );
    true
}

pub(super) fn compute_anchor_surface_layout(
    dpi: u32,
    spec: AnchorVisualSpec,
    menu_open: bool,
) -> AnchorSurfaceLayout {
    let pad_px = scale_dip_to_px(ORB_OUTER_PAD_DIP, dpi).max(4);
    let orb_px = scale_dip_to_px(spec.orb_size_dip as f32, dpi).max(24);
    let orb_box = orb_px.saturating_add(pad_px.saturating_mul(2));

    let title_w = if spec.shows_title {
        scale_dip_to_px(TITLE_PILL_WIDTH_DIP, dpi).max(orb_box)
    } else {
        0
    };
    let menu_w = if menu_open {
        scale_dip_to_px(MENU_CARD_WIDTH_DIP, dpi).max(orb_box)
    } else {
        0
    };

    let surface_w = orb_box.max(title_w).max(menu_w).max(1);
    let orb_left = (surface_w - orb_box) / 2;
    let orb_client_rect = RectI32::new(orb_left, 0, orb_left + orb_box, orb_box);

    let orb_radius = (orb_px as f32) * 0.5;
    let orb_center_x = (orb_left + pad_px) as f32 + orb_radius;
    let orb_center_y = (pad_px as f32) + orb_radius;

    let mut cursor_y = orb_box;

    let title_pill_rect = if spec.shows_title {
        let gap = scale_dip_to_px(TITLE_PILL_GAP_DIP, dpi).max(2);
        let pill_h = scale_dip_to_px(TITLE_PILL_HEIGHT_DIP, dpi).max(14);
        let pill_left = (surface_w - title_w) / 2;
        let top = cursor_y.saturating_add(gap);
        let bottom = top.saturating_add(pill_h);
        cursor_y = bottom;
        Some(RectI32::new(pill_left, top, pill_left + title_w, bottom))
    } else {
        None
    };

    let (menu_card_rect, menu_item_rects) = if menu_open {
        let gap = scale_dip_to_px(MENU_CARD_GAP_DIP, dpi).max(2);
        let card_pad = scale_dip_to_px(MENU_CARD_PAD_DIP, dpi).max(2);
        let row_h = scale_dip_to_px(MENU_ROW_HEIGHT_DIP, dpi).max(16);
        let row_gap = scale_dip_to_px(MENU_ROW_GAP_DIP, dpi).max(1);
        let card_h = card_pad
            .saturating_mul(2)
            .saturating_add(row_h.saturating_mul(3))
            .saturating_add(row_gap.saturating_mul(2));
        let card_left = (surface_w - menu_w) / 2;
        let card_top = cursor_y.saturating_add(gap);
        let card_bottom = card_top.saturating_add(card_h);
        cursor_y = card_bottom;

        let item_left = card_left.saturating_add(card_pad);
        let item_right = (card_left + menu_w).saturating_sub(card_pad);
        let mut items = [RectI32::default(); 3];
        for (idx, slot) in items.iter_mut().enumerate() {
            let step = (idx as i32) * (row_h + row_gap);
            let item_top = card_top.saturating_add(card_pad).saturating_add(step);
            *slot = RectI32::new(
                item_left,
                item_top,
                item_right,
                item_top.saturating_add(row_h),
            );
        }
        (
            Some(RectI32::new(
                card_left,
                card_top,
                card_left + menu_w,
                card_bottom,
            )),
            Some(items),
        )
    } else {
        (None, None)
    };

    let surface_h = cursor_y.max(1);

    AnchorSurfaceLayout {
        size: PixelSize::new_clamped(surface_w as u32, surface_h as u32),
        orb_center_x,
        orb_center_y,
        orb_radius,
        orb_client_rect,
        title_pill_rect,
        menu_card_rect,
        menu_item_rects,
    }
}

pub(super) fn hit_test_menu_item(layout: &AnchorSurfaceLayout, x: i32, y: i32) -> Option<AnchorMenuOption> {
    let rects = layout.menu_item_rects?;
    AnchorMenuOption::ALL
        .into_iter()
        .find(|&option| rects[option.index()].contains_point(x, y))
}

pub(super) fn resolve_clamp_bounds_for_point(cx: i32, cy: i32, primary_work_rect: RectI32) -> RectI32 {
    if primary_work_rect.contains_point(cx, cy) {
        return primary_work_rect;
    }
    let virtual_bounds = get_virtual_screen_bounds();
    if virtual_bounds.width() > 0
        && virtual_bounds.height() > 0
        && virtual_bounds.contains_point(cx, cy)
    {
        virtual_bounds
    } else {
        primary_work_rect
    }
}

pub(super) fn clamp_rect_top_left(x: i32, y: i32, width: i32, height: i32, bounds: RectI32) -> (i32, i32) {
    if bounds.width() <= 0 || bounds.height() <= 0 {
        return (x, y);
    }
    let max_x = bounds.right.saturating_sub(width).max(bounds.left);
    let max_y = bounds.bottom.saturating_sub(height).max(bounds.top);
    (x.clamp(bounds.left, max_x), y.clamp(bounds.top, max_y))
}

pub(super) fn compute_docked_anchor_position(
    target_bounds: Option<RectI32>,
    work_rect: RectI32,
    dpi: u32,
    surface_w: i32,
    surface_h: i32,
    preference: AnchorDockPreference,
    placed_rects: &[RectI32],
) -> (i32, i32) {
    let margin_px = scale_dip_to_px(DOCK_EDGE_MARGIN_DIP, dpi);
    let gap_px = scale_dip_to_px(DOCK_STACK_GAP_DIP, dpi).max(1);

    let left_x = work_rect.left.saturating_add(margin_px);
    let right_x = work_rect
        .right
        .saturating_sub(surface_w)
        .saturating_sub(margin_px)
        .max(work_rect.left);

    let min_y = work_rect.top.saturating_add(margin_px);
    let max_y = work_rect
        .bottom
        .saturating_sub(surface_h)
        .saturating_sub(margin_px)
        .max(min_y);

    let ref_rect = target_bounds.unwrap_or(work_rect);
    let target_cx = ref_rect.left.saturating_add(ref_rect.width() / 2);
    let target_cy = ref_rect.top.saturating_add(ref_rect.height() / 2);
    let desired_y = target_cy.saturating_sub(surface_h / 2).clamp(min_y, max_y);

    match preference {
        AnchorDockPreference::Left => {
            let y = resolve_non_overlapping_y(
                left_x,
                desired_y,
                surface_w,
                surface_h,
                min_y,
                max_y,
                gap_px,
                placed_rects,
            );
            (left_x, y)
        }
        AnchorDockPreference::Right => {
            let y = resolve_non_overlapping_y(
                right_x,
                desired_y,
                surface_w,
                surface_h,
                min_y,
                max_y,
                gap_px,
                placed_rects,
            );
            (right_x, y)
        }
        AnchorDockPreference::MinMovement => {
            let left_y = resolve_non_overlapping_y(
                left_x,
                desired_y,
                surface_w,
                surface_h,
                min_y,
                max_y,
                gap_px,
                placed_rects,
            );
            let right_y = resolve_non_overlapping_y(
                right_x,
                desired_y,
                surface_w,
                surface_h,
                min_y,
                max_y,
                gap_px,
                placed_rects,
            );

            let left_cx = i64::from(left_x.saturating_add(surface_w / 2));
            let left_cy = i64::from(left_y.saturating_add(surface_h / 2));
            let right_cx = i64::from(right_x.saturating_add(surface_w / 2));
            let right_cy = i64::from(right_y.saturating_add(surface_h / 2));
            let tcx = i64::from(target_cx);
            let tcy = i64::from(target_cy);

            let dist_left = (left_cx - tcx) * (left_cx - tcx) + (left_cy - tcy) * (left_cy - tcy);
            let dist_right =
                (right_cx - tcx) * (right_cx - tcx) + (right_cy - tcy) * (right_cy - tcy);

            if dist_left <= dist_right {
                (left_x, left_y)
            } else {
                (right_x, right_y)
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_non_overlapping_y(
    x: i32,
    desired_y: i32,
    surface_w: i32,
    surface_h: i32,
    min_y: i32,
    max_y: i32,
    gap_px: i32,
    placed_rects: &[RectI32],
) -> i32 {
    let conflicts = |cand_y: i32| -> bool {
        let padded_left = x.saturating_sub(gap_px);
        let padded_right = x.saturating_add(surface_w).saturating_add(gap_px);
        let padded_top = cand_y.saturating_sub(gap_px);
        let padded_bottom = cand_y.saturating_add(surface_h).saturating_add(gap_px);
        let padded = RectI32::new(padded_left, padded_top, padded_right, padded_bottom);
        placed_rects
            .iter()
            .any(|other| padded.intersect(other).is_some())
    };

    if !conflicts(desired_y) {
        return desired_y;
    }

    let mut candidate_ys: Vec<i32> = Vec::with_capacity(placed_rects.len() * 2 + 2);
    for other in placed_rects {
        let below = other.bottom.saturating_add(gap_px);
        if below >= min_y && below <= max_y {
            candidate_ys.push(below);
        }
        let above = other.top.saturating_sub(surface_h).saturating_sub(gap_px);
        if above >= min_y && above <= max_y {
            candidate_ys.push(above);
        }
    }
    candidate_ys.push(min_y);
    candidate_ys.push(max_y);

    candidate_ys.sort_by(|&a, &b| {
        let da = (i64::from(a) - i64::from(desired_y)).abs();
        let db = (i64::from(b) - i64::from(desired_y)).abs();
        da.cmp(&db).then_with(|| {
            // Prefer downward stacking on equal distance from desired_y.
            let a_down = a >= desired_y;
            let b_down = b >= desired_y;
            b_down.cmp(&a_down)
        })
    });

    for cand_y in candidate_ys {
        if !conflicts(cand_y) {
            return cand_y;
        }
    }

    desired_y.clamp(min_y, max_y)
}

