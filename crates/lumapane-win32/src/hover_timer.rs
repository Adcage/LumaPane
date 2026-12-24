//! On-demand timer-driven hover opacity animator with zero global input hooks.
//!
//! Queries cursor coordinates only while `restoreOnMouseHover` is enabled and at least one
//! managed window has a semi-transparent target alpha (`< 255`). Frame interpolation ticks
//! (`16ms`) are scheduled strictly during active cubic ease-out transitions so idle CPU stays `0.00%`.

use std::collections::HashMap;

use lumapane_core::HwndId;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GetCursorPos, WindowFromPoint, GA_ROOT};

use crate::dpi::id_from_hwnd;
use crate::registry::WindowStateRegistry;
use crate::window::{
    get_extended_frame_bounds, is_window_cloaked, is_window_minimized, is_window_visible,
};

/// Low-frequency cursor polling interval (`40ms` / 25 Hz) active only when semi-transparent windows exist.
pub const HOVER_POLL_INTERVAL_MS: u32 = 40;

/// High-frequency interpolation frame interval (`16ms` / ~60 FPS) active only during fade transitions.
pub const HOVER_ANIM_INTERVAL_MS: u32 = 16;

const FULL_OPAQUE_ALPHA: u8 = 255;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HoverAnimTrack {
    start_alpha: u8,
    end_alpha: u8,
    target_hovered: bool,
    start_ms: u64,
    duration_ms: u32,
}

/// State machine driving smooth hover-to-opaque fade transitions across managed semi-transparent windows.
#[derive(Debug, Default)]
pub struct HoverOpacityAnimator {
    tracks: HashMap<HwndId, HoverAnimTrack>,
}

impl HoverOpacityAnimator {
    /// Creates an empty hover opacity animator with no active fade tracks.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` only when `restore_on_hover_enabled` is `true` and at least one managed
    /// non-click-through window currently has `opacity_enabled && target_alpha < 255` (or still
    /// needs a one-shot restore back from `hover_restored`).
    ///
    /// When this returns `false`, the kernel message loop stops the `40ms` timer completely.
    #[must_use]
    pub fn needs_polling_timer(
        registry: &WindowStateRegistry,
        restore_on_hover_enabled: bool,
    ) -> bool {
        restore_on_hover_enabled
            && registry.entries().any(|entry| {
                entry.opacity_enabled
                    && entry.target_alpha < FULL_OPAQUE_ALPHA
                    && (!entry.click_through || entry.hover_restored)
            })
    }

    /// Returns `true` while at least one window is mid-transition so the `16ms` frame timer stays active.
    #[must_use]
    pub fn has_active_animations(&self) -> bool {
        !self.tracks.is_empty()
    }

    /// Reads the current physical screen cursor coordinates via `GetCursorPos`.
    #[must_use]
    pub fn get_cursor_screen_pos() -> Option<(i32, i32)> {
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt) }.ok().map(|()| (pt.x, pt.y))
    }

    /// Samples the live cursor position and evaluates hover transitions against `registry`.
    pub fn poll(&mut self, now_ms: u64, fade_duration_ms: u32, registry: &mut WindowStateRegistry) {
        self.poll_with_suppression(now_ms, fade_duration_ms, None, registry);
    }

    /// Samples the live cursor position and evaluates hover transitions against `registry`,
    /// suppressing hover-to-opaque on `suppressed_hwnd` (e.g. while an opacity slider preview is open).
    pub fn poll_with_suppression(
        &mut self,
        now_ms: u64,
        fade_duration_ms: u32,
        suppressed_hwnd: Option<HwndId>,
        registry: &mut WindowStateRegistry,
    ) {
        if let Some(cursor) = Self::get_cursor_screen_pos() {
            self.poll_with_cursor_and_suppression(
                cursor,
                now_ms,
                fade_duration_ms,
                suppressed_hwnd,
                registry,
            );
        }
    }

    /// Evaluates hover enter/leave transitions for an explicit screen-space cursor position.
    pub fn poll_with_cursor(
        &mut self,
        cursor: (i32, i32),
        now_ms: u64,
        fade_duration_ms: u32,
        registry: &mut WindowStateRegistry,
    ) {
        self.poll_with_cursor_and_suppression(cursor, now_ms, fade_duration_ms, None, registry);
    }

    /// Evaluates hover enter/leave transitions for an explicit screen-space cursor position,
    /// exempting click-through ghost windows, occluded/cloaked windows, and `suppressed_hwnd`.
    pub fn poll_with_cursor_and_suppression(
        &mut self,
        cursor: (i32, i32),
        now_ms: u64,
        fade_duration_ms: u32,
        suppressed_hwnd: Option<HwndId>,
        registry: &mut WindowStateRegistry,
    ) {
        self.tracks.retain(|&hwnd, _| {
            registry.entry(hwnd).is_some_and(|entry| {
                entry.opacity_enabled
                    && entry.target_alpha < FULL_OPAQUE_ALPHA
                    && !entry.click_through
                    && Some(hwnd) != suppressed_hwnd
            })
        });

        let candidates: Vec<(HwndId, u8, u8, bool, bool)> = registry
            .entries()
            .filter(|entry| entry.opacity_enabled && entry.target_alpha < FULL_OPAQUE_ALPHA)
            .map(|entry| {
                (
                    entry.hwnd,
                    entry.target_alpha,
                    entry.current_alpha,
                    entry.hover_restored,
                    entry.click_through,
                )
            })
            .collect();

        for (hwnd, target_alpha, current_alpha, hover_restored, click_through) in candidates {
            if click_through || Some(hwnd) == suppressed_hwnd {
                self.tracks.remove(&hwnd);
                if hover_restored || current_alpha != target_alpha {
                    let _ = registry.apply_hover_interpolated_alpha(hwnd, target_alpha, false);
                }
                continue;
            }

            let is_hovered = is_cursor_directly_over_window(hwnd, cursor);
            let desired_alpha = if is_hovered {
                FULL_OPAQUE_ALPHA
            } else {
                target_alpha
            };

            if fade_duration_ms == 0 {
                self.tracks.remove(&hwnd);
                if current_alpha != desired_alpha || hover_restored != is_hovered {
                    let _ =
                        registry.apply_hover_interpolated_alpha(hwnd, desired_alpha, is_hovered);
                }
                continue;
            }

            let active_track_matches = self.tracks.get(&hwnd).is_some_and(|track| {
                track.target_hovered == is_hovered && track.end_alpha == desired_alpha
            });

            if !active_track_matches
                && (hover_restored != is_hovered || current_alpha != desired_alpha)
            {
                self.tracks.insert(
                    hwnd,
                    HoverAnimTrack {
                        start_alpha: current_alpha,
                        end_alpha: desired_alpha,
                        target_hovered: is_hovered,
                        start_ms: now_ms,
                        duration_ms: fade_duration_ms,
                    },
                );
            }
        }

        if !self.tracks.is_empty() {
            self.tick_animations(now_ms, registry);
        }
    }

    /// Advances active fade tracks using cubic ease-out interpolation without writing disk ledger snapshots.
    pub fn tick_animations(&mut self, now_ms: u64, registry: &mut WindowStateRegistry) {
        self.tracks.retain(|&hwnd, track| {
            let still_eligible = registry.entry(hwnd).is_some_and(|entry| {
                entry.opacity_enabled
                    && entry.target_alpha < FULL_OPAQUE_ALPHA
                    && !entry.click_through
            });
            if !still_eligible {
                return false;
            }

            let t = if track.duration_ms == 0 {
                1.0_f32
            } else {
                (now_ms.saturating_sub(track.start_ms) as f32 / track.duration_ms as f32)
                    .clamp(0.0, 1.0)
            };
            let eased = 1.0 - (1.0 - t).powi(3);
            let start = f32::from(track.start_alpha);
            let end = f32::from(track.end_alpha);
            let alpha = (start + (end - start) * eased).round().clamp(0.0, 255.0) as u8;

            if registry
                .apply_hover_interpolated_alpha(hwnd, alpha, track.target_hovered)
                .is_err()
            {
                return false;
            }

            t < 1.0
        });
    }

    /// Cancels all active fade tracks and snaps any hover-restored semi-transparent windows
    /// back to their configured `target_alpha`.
    pub fn reset_all_hover_restores(&mut self, registry: &mut WindowStateRegistry) {
        self.tracks.clear();

        let pending_resets: Vec<(HwndId, u8)> = registry
            .entries()
            .filter(|entry| {
                entry.hover_restored
                    || (entry.opacity_enabled && entry.current_alpha != entry.target_alpha)
            })
            .map(|entry| (entry.hwnd, entry.target_alpha))
            .collect();

        for (hwnd, target_alpha) in pending_resets {
            let _ = registry.apply_hover_interpolated_alpha(hwnd, target_alpha, false);
        }
    }
}

/// Returns `true` only when `hwnd` is visible, unminimized, uncloaked, contains `cursor`, and
/// is actually the top-most hit window under `cursor` (not occluded by another window).
#[must_use]
pub fn is_cursor_directly_over_window(hwnd: HwndId, cursor: (i32, i32)) -> bool {
    if !is_window_visible(hwnd) || is_window_minimized(hwnd) || is_window_cloaked(hwnd) {
        return false;
    }

    let Ok(rect) = get_extended_frame_bounds(hwnd) else {
        return false;
    };
    if !rect.contains_point(cursor.0, cursor.1) {
        return false;
    }

    let hit = unsafe { WindowFromPoint(POINT { x: cursor.0, y: cursor.1 }) };
    if hit.0.is_null() {
        return false;
    }

    let root = unsafe { GetAncestor(hit, GA_ROOT) };
    let resolved = if root.0.is_null() { hit } else { root };
    id_from_hwnd(resolved) == hwnd
}
