use lumapane_core::{
    AppConfig, CompiledAppRules, HwndId, RectI32, ToolbarButtonId, ToolbarTriggerMode,
    WindowAction,
};
use lumapane_win32::{
    get_caption_minimize_rect, get_dpi_for_hwnd, get_extended_frame_bounds,
    get_monitor_bounds_for_hwnd, get_virtual_screen_bounds, get_window_class_name,
    get_window_process_info, get_window_rect_raw, hwnd_from_id, id_from_hwnd,
    is_shell_or_system_blacklisted_class, is_valid_window, is_window_cloaked,
    is_window_minimized, is_window_visible,
    scale_dip_to_px, Win32Result,
    WindowStateRegistry,
};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetLayeredWindowAttributes, GetTopWindow, GetWindow,
    GetWindowLongPtrW, WindowFromPoint, GA_ROOT, GWL_EXSTYLE, GWL_STYLE, GW_HWNDNEXT,
    GW_HWNDPREV, GW_OWNER, LWA_ALPHA, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
    WS_THICKFRAME,
};


use super::types::*;

/// Computes the screen-space trigger hotzone rectangle for `hwnd` under `mode`.
pub fn compute_trigger_hotzone(hwnd: HwndId, mode: ToolbarTriggerMode) -> Win32Result<RectI32> {
    match mode {
        ToolbarTriggerMode::TopEdgeClick => {
            let bounds = get_extended_frame_bounds(hwnd)?;
            let raw = get_window_rect_raw(hwnd).unwrap_or(bounds);
            let dpi = get_dpi_for_hwnd(hwnd);
            let caption_min_left = get_caption_minimize_rect(hwnd).ok().map(|r| r.left);
            Ok(compute_top_edge_hotzone(bounds, raw.top, caption_min_left, dpi))
        }
        ToolbarTriggerMode::CenterArrow => {
            let bounds = get_extended_frame_bounds(hwnd)?;
            let raw = get_window_rect_raw(hwnd).unwrap_or(bounds);
            let dpi = get_dpi_for_hwnd(hwnd);
            let caption_min_left = get_caption_minimize_rect(hwnd).ok().map(|r| r.left);
            let safe_top_edge = compute_top_edge_hotzone(bounds, raw.top, caption_min_left, dpi);
            let mut zone = compute_center_arrow_hotzone(bounds, dpi);
            zone.top = zone.top.min(raw.top);
            zone.left = zone.left.max(safe_top_edge.left);
            zone.right = zone.right.min(safe_top_edge.right).max(zone.left);
            Ok(zone)
        }
        ToolbarTriggerMode::MinimizeButton => get_caption_minimize_rect(hwnd),
    }
}

/// Pure DPI-aware geometry calculation for the `TopEdgeClick` full top-edge trigger hotzone,
/// including upward tolerance for the Win32/DWM top resize border while avoiding caption buttons.
#[must_use]
pub fn compute_top_edge_hotzone(
    bounds: RectI32,
    raw_top: i32,
    caption_minimize_left: Option<i32>,
    dpi: u32,
) -> RectI32 {
    let outer_pad = scale_dip_to_px(TOP_EDGE_OUTER_RESIZE_DIP, dpi).max(6);
    let inner_h = scale_dip_to_px(TOP_EDGE_INNER_HEIGHT_DIP, dpi).max(1);
    let corner_guard = scale_dip_to_px(TOP_EDGE_CORNER_GUARD_DIP, dpi).max(0);
    let min_span = scale_dip_to_px(TOP_EDGE_MIN_SPAN_WIDTH_DIP, dpi).max(16);

    let left = if bounds.width() > corner_guard.saturating_mul(3) {
        bounds.left.saturating_add(corner_guard)
    } else {
        bounds.left
    };
    let default_right = if bounds.width() > corner_guard.saturating_mul(3) {
        bounds.right.saturating_sub(corner_guard)
    } else {
        bounds.right
    };

    let right = match caption_minimize_left {
        Some(min_left)
            if min_left > left.saturating_add(min_span) && min_left <= bounds.right =>
        {
            min_left.min(default_right)
        }
        _ => default_right,
    };

    let top = bounds.top.saturating_sub(outer_pad).min(raw_top);
    let bottom = bounds.top.saturating_add(inner_h).min(bounds.bottom);

    RectI32::new(left, top, right.max(left), bottom.max(top))
}

/// Pure DPI-aware geometry calculation for the `CenterArrow` adaptive central top-edge band,
/// scaling proportionally with window width (~40% centered band, with a DPI-scaled minimum half-width)
/// and including upward outer tolerance for the Win32/DWM top resize border.
#[must_use]
pub fn compute_center_arrow_hotzone(bounds: RectI32, dpi: u32) -> RectI32 {
    let width = bounds.width().max(0);
    let center_x = bounds.left.saturating_add(width / 2);
    let proportional_half =
        width.saturating_mul(TRIGGER_CENTER_HALF_WIDTH_NUMERATOR) / TRIGGER_CENTER_HALF_WIDTH_DENOMINATOR;
    let min_half = scale_dip_to_px(TRIGGER_CENTER_MIN_HALF_WIDTH_DIP, dpi).max(1);
    let half_w = proportional_half.max(min_half);
    let outer_pad = scale_dip_to_px(TOP_EDGE_OUTER_RESIZE_DIP, dpi).max(6);
    let inner_h = scale_dip_to_px(TOP_EDGE_INNER_HEIGHT_DIP, dpi).max(1);

    let left = center_x.saturating_sub(half_w).max(bounds.left);
    let right = center_x.saturating_add(half_w).min(bounds.right);
    let top = bounds.top.saturating_sub(outer_pad);
    let bottom = bounds.top.saturating_add(inner_h).min(bounds.bottom);

    RectI32::new(left, top, right.max(left), bottom.max(top))
}


pub(super) const fn button_to_window_action(button: ToolbarButtonId) -> WindowAction {
    match button {
        ToolbarButtonId::Pip => WindowAction::TogglePip,
        ToolbarButtonId::Dark => WindowAction::ToggleDark,
        ToolbarButtonId::Topmost => WindowAction::ToggleTopmost,
        ToolbarButtonId::Anchor => WindowAction::ToggleAnchor,
        ToolbarButtonId::Spotlight => WindowAction::ToggleSpotlight,
        ToolbarButtonId::Opacity => WindowAction::ToggleOpacityPreset,
    }
}

pub(super) fn collect_visible_buttons(config: &AppConfig) -> Vec<ToolbarButtonId> {
    let mut visible = Vec::with_capacity(6);
    for item in &config.hover_toolbar.buttons {
        if item.visible && !visible.contains(&item.id) {
            visible.push(item.id);
        }
    }
    visible
}

pub(super) fn is_eligible_toolbar_target(hwnd: HwndId) -> bool {
    if !is_valid_window(hwnd)
        || !is_window_visible(hwnd)
        || is_window_minimized(hwnd)
        || is_window_cloaked(hwnd)
    {
        return false;
    }

    let class_name = get_window_class_name(hwnd);
    if class_name.is_empty() || is_shell_or_system_blacklisted_class(&class_name) {
        return false;
    }

    get_extended_frame_bounds(hwnd).is_ok_and(|bounds| bounds.width() > 0 && bounds.height() > 0)
}

pub(super) fn is_unfocused_cursor_target_allowed(
    hwnd: HwndId,
    excluded_pid: Option<u32>,
    compiled_rules: Option<&CompiledAppRules>,
    registry: &WindowStateRegistry,
) -> bool {
    if !is_eligible_toolbar_target(hwnd) {
        return false;
    }
    if registry.entry(hwnd).is_some() {
        return true;
    }
    if let Some(proc_info) = get_window_process_info(hwnd) {
        if excluded_pid.is_some_and(|pid| proc_info.pid == pid) {
            return false;
        }
        if let Some(rules) = compiled_rules {
            if !rules.is_process_allowed(&proc_info.exe_name) {
                return false;
            }
        }
    }
    true
}

pub(super) fn probe_top_level_window_at_cursor(cursor_screen: (i32, i32)) -> Option<HwndId> {
    let hit = unsafe {
        WindowFromPoint(POINT {
            x: cursor_screen.0,
            y: cursor_screen.1,
        })
    };
    if hit.0.is_null() {
        return None;
    }
    let root = unsafe { GetAncestor(hit, GA_ROOT) };
    let resolved = if root.0.is_null() { hit } else { root };
    let id = id_from_hwnd(resolved);
    if id.raw() == 0 {
        None
    } else {
        Some(id)
    }
}

pub(super) fn is_overlay_above_target(overlay_hwnd: HwndId, target_hwnd: HwndId) -> bool {
    let target_raw = hwnd_from_id(target_hwnd);
    let overlay_raw = hwnd_from_id(overlay_hwnd);
    if target_raw.0.is_null() || overlay_raw.0.is_null() {
        return true;
    }
    let target_ex = unsafe { GetWindowLongPtrW(target_raw, GWL_EXSTYLE) } as u32;
    if (target_ex & WS_EX_TOPMOST.0) == 0 {
        return true;
    }
    let mut cur = target_raw;
    for _ in 0..64 {
        cur = match unsafe { GetWindow(cur, GW_HWNDPREV) } {
            Ok(prev) if !prev.0.is_null() => prev,
            _ => return false,
        };
        if cur == overlay_raw {
            return true;
        }
    }
    false
}

pub(super) fn is_toolbar_window_style_eligible(hwnd: HwndId, registry: &WindowStateRegistry) -> bool {
    if !is_eligible_toolbar_target(hwnd) {
        return false;
    }
    if registry.entry(hwnd).is_some() {
        return true;
    }

    let raw = hwnd_from_id(hwnd);
    let ex_style = unsafe { GetWindowLongPtrW(raw, GWL_EXSTYLE) } as u32;
    let has_app_window = (ex_style & WS_EX_APPWINDOW.0) != 0;
    let has_tool_window = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
    if has_tool_window && !has_app_window {
        return false;
    }
    let owner = unsafe { GetWindow(raw, GW_OWNER) }.unwrap_or_default();
    if !owner.0.is_null() && !has_app_window {
        return false;
    }

    // Ignore borderless floating mini-windows or pinned stickers (e.g. screenshot pins omitting
    // WS_EX_TOOLWINDOW) when they lack standard chrome and are topmost or compact.
    let style = unsafe { GetWindowLongPtrW(raw, GWL_STYLE) } as u32;
    let has_standard_chrome = has_app_window
        || (style & (WS_CAPTION.0 | WS_THICKFRAME.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0)) != 0;
    if !has_standard_chrome {
        if (ex_style & WS_EX_TOPMOST.0) != 0 {
            return false;
        }
        if let Ok(bounds) = get_extended_frame_bounds(hwnd) {
            let dpi = get_dpi_for_hwnd(hwnd);
            let min_w = scale_dip_to_px(MIN_BORDERLESS_TOOLBAR_WIDTH_DIP, dpi);
            let min_h = scale_dip_to_px(MIN_BORDERLESS_TOOLBAR_HEIGHT_DIP, dpi);
            if bounds.width() < min_w || bounds.height() < min_h {
                return false;
            }
        }
    }

    true
}

pub(super) fn is_hwnd_strictly_below_in_z_order(upper: HWND, candidate_below: HWND) -> bool {
    if upper.0.is_null() || candidate_below.0.is_null() || upper == candidate_below {
        return false;
    }
    let mut cur = upper;
    for _ in 0..MAX_Z_ORDER_PROBE_STEPS {
        cur = match unsafe { GetWindow(cur, GW_HWNDNEXT) } {
            Ok(next) if !next.0.is_null() => next,
            _ => return false,
        };
        if cur == candidate_below {
            return true;
        }
    }
    false
}

/// Returns `true` when `raw`/`hwnd` is a visible, non-shell, non-LumaPane, non-click-through
/// window whose opaque body physically covers `cursor_screen` (including tool/floating windows).
pub(super) fn does_window_occlude_cursor_at(
    raw: HWND,
    hwnd: HwndId,
    cursor_screen: (i32, i32),
    wfp_root: Option<HwndId>,
    registry: &WindowStateRegistry,
) -> bool {
    if !is_eligible_toolbar_target(hwnd) {
        return false;
    }

    let ex_style = unsafe { GetWindowLongPtrW(raw, GWL_EXSTYLE) } as u32;
    let is_win32_transparent = (ex_style & WS_EX_TRANSPARENT.0) != 0;
    let is_layered = (ex_style & WS_EX_LAYERED.0) != 0;
    let is_click_through = is_win32_transparent
        || registry.entry(hwnd).is_some_and(|entry| entry.click_through);
    if is_click_through {
        return false;
    }

    if !get_extended_frame_bounds(hwnd)
        .is_ok_and(|bounds| bounds.contains_point(cursor_screen.0, cursor_screen.1))
    {
        return false;
    }

    if is_layered {
        let mut layered_alpha = 255u8;
        let mut layered_flags = windows::Win32::UI::WindowsAndMessaging::LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        if unsafe {
            GetLayeredWindowAttributes(raw, None, Some(&mut layered_alpha), Some(&mut layered_flags))
        }
        .is_ok()
            && (layered_flags & LWA_ALPHA).0 != 0
            && layered_alpha == 0
        {
            return false;
        }

        // Only treat a layered window as pass-through if WindowFromPoint actually penetrated it
        // to hit a window strictly below it in Z-order (ignoring higher Z-band system/overlay windows).
        if let Some(wfp) = wfp_root {
            if wfp != hwnd && is_hwnd_strictly_below_in_z_order(raw, hwnd_from_id(wfp)) {
                return false;
            }
        }
    }

    true
}

pub(super) fn is_target_occluded_at_cursor(
    target_hwnd: HwndId,
    cursor_screen: (i32, i32),
    registry: &WindowStateRegistry,
) -> bool {
    let target_raw = hwnd_from_id(target_hwnd);
    if target_raw.0.is_null() {
        return false;
    }

    let wfp_root = probe_top_level_window_at_cursor(cursor_screen);
    let Ok(mut cur) = (unsafe { GetTopWindow(HWND::default()) }) else {
        return false;
    };

    for _ in 0..MAX_Z_ORDER_PROBE_STEPS {
        if cur.0.is_null() || cur == target_raw {
            return false;
        }
        let hwnd = id_from_hwnd(cur);
        if does_window_occlude_cursor_at(cur, hwnd, cursor_screen, wfp_root, registry) {
            return true;
        }

        cur = match unsafe { GetWindow(cur, GW_HWNDNEXT) } {
            Ok(next) if !next.0.is_null() => next,
            _ => break,
        };
    }

    false
}

pub(super) fn probe_unoccluded_top_edge_window_at_cursor(
    cursor_screen: (i32, i32),
    mode: ToolbarTriggerMode,
    excluded_pid: Option<u32>,
    compiled_rules: Option<&CompiledAppRules>,
    registry: &WindowStateRegistry,
) -> Option<HwndId> {
    let (cx, cy) = cursor_screen;
    let wfp_root = probe_top_level_window_at_cursor(cursor_screen);
    let mut cur = unsafe { GetTopWindow(HWND::default()) }.ok()?;

    for _ in 0..MAX_Z_ORDER_PROBE_STEPS {
        if cur.0.is_null() {
            break;
        }
        let hwnd = id_from_hwnd(cur);
        if is_toolbar_window_style_eligible(hwnd, registry)
            && is_unfocused_cursor_target_allowed(hwnd, excluded_pid, compiled_rules, registry)
        {
            if let Ok(zone) = compute_trigger_hotzone(hwnd, mode) {
                if zone.contains_point(cx, cy) {
                    return Some(hwnd);
                }
            }
        }

        // Stop walking if any opaque non-click-through window (including third-party topmost
        // stickers or tool windows) physically occludes the cursor so windows underneath cannot
        // trigger through it.
        if does_window_occlude_cursor_at(cur, hwnd, cursor_screen, wfp_root, registry) {
            break;
        }

        cur = match unsafe { GetWindow(cur, GW_HWNDNEXT) } {
            Ok(next) if !next.0.is_null() => next,
            _ => break,
        };
    }

    None
}

#[allow(clippy::too_many_arguments)]
pub(super) fn collect_candidate_targets(
    cursor_screen: (i32, i32),
    mode: ToolbarTriggerMode,
    active_target: Option<HwndId>,
    cue_target: Option<HwndId>,
    foreground_hwnd: Option<HwndId>,
    excluded_pid: Option<u32>,
    compiled_rules: Option<&CompiledAppRules>,
    registry: &WindowStateRegistry,
) -> Vec<HwndId> {
    let mut candidates = Vec::new();

    // Prioritize the top-most unoccluded window whose trigger hotzone (including the top resize
    // border) contains the cursor, skipping LumaPane's own overlays such as TopmostBorder.
    if let Some(z_hwnd) = probe_unoccluded_top_edge_window_at_cursor(
        cursor_screen,
        mode,
        excluded_pid,
        compiled_rules,
        registry,
    ) {
        candidates.push(z_hwnd);
    }

    for tracked in [active_target, cue_target].into_iter().flatten() {
        if !candidates.contains(&tracked) && is_eligible_toolbar_target(tracked) {
            candidates.push(tracked);
        }
    }

    if let Some(fg) = foreground_hwnd {
        if !candidates.contains(&fg)
            && is_toolbar_window_style_eligible(fg, registry)
            && is_unfocused_cursor_target_allowed(fg, excluded_pid, compiled_rules, registry)
        {
            candidates.push(fg);
        }
    }

    // Include click-through managed windows so ghost windows can always reveal the rescue toolbar.
    let mut ghost_entries: Vec<(bool, HwndId)> = registry
        .entries()
        .filter(|entry| entry.click_through && is_eligible_toolbar_target(entry.hwnd))
        .map(|entry| (entry.is_effectively_topmost(), entry.hwnd))
        .collect();
    ghost_entries.sort_by_key(|(is_topmost, hwnd)| (!*is_topmost, hwnd.raw()));

    for (_, hwnd) in ghost_entries {
        if !candidates.contains(&hwnd) {
            candidates.push(hwnd);
        }
    }

    // Also probe the top-most visible eligible window directly under the cursor so hovering
    // an unfocused window reveals the toolbar without stealing foreground focus.
    if let Some(cursor_hwnd) = probe_top_level_window_at_cursor(cursor_screen) {
        if !candidates.contains(&cursor_hwnd)
            && is_toolbar_window_style_eligible(cursor_hwnd, registry)
            && is_unfocused_cursor_target_allowed(
                cursor_hwnd,
                excluded_pid,
                compiled_rules,
                registry,
            )
        {
            candidates.push(cursor_hwnd);
        }
    }

    candidates
}

pub(super) fn query_work_rect_for_target(hwnd: HwndId) -> RectI32 {
    get_monitor_bounds_for_hwnd(hwnd)
        .map(|m| m.work_rect)
        .unwrap_or_else(|_| get_virtual_screen_bounds())
}

pub(super) const fn expand_rect(rect: RectI32, pad: i32) -> RectI32 {
    RectI32::new(
        rect.left.saturating_sub(pad),
        rect.top.saturating_sub(pad),
        rect.right.saturating_add(pad),
        rect.bottom.saturating_add(pad),
    )
}

pub(super) fn clamp_position_to_work_area(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    work_rect: RectI32,
) -> (i32, i32) {
    if work_rect.width() <= 0 || work_rect.height() <= 0 {
        return (x, y);
    }
    let max_x = work_rect.right.saturating_sub(width).max(work_rect.left);
    let max_y = work_rect.bottom.saturating_sub(height).max(work_rect.top);
    (
        x.clamp(work_rect.left, max_x),
        y.clamp(work_rect.top, max_y),
    )
}

