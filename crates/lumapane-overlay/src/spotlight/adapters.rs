use std::collections::HashSet;

use lumapane_core::HwndId;
use lumapane_win32::{
    is_valid_window, ToggleOrSet, Win32Error, Win32Result,
    WindowStateRegistry,
};



use super::pool::is_lumapane_overlay_window;
use super::spec::SPOTLIGHT_PULSE_DURATION_MS;

/// Per-window Focus Spotlight adapter managing per-`HWND` bindings via [`WindowStateRegistry`].
#[derive(Debug, Default)]
pub struct WindowSpotlightAdapter {
    bound_windows: HashSet<HwndId>,
}

impl WindowSpotlightAdapter {
    /// Creates an empty [`WindowSpotlightAdapter`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Toggles or explicitly sets per-window spotlight binding on `target_hwnd`.
    pub fn set_window_enabled(
        &mut self,
        target_hwnd: HwndId,
        mode: ToggleOrSet,
        registry: &mut WindowStateRegistry,
    ) -> Win32Result<bool> {
        if !is_valid_window(target_hwnd) {
            self.bound_windows.remove(&target_hwnd);
            return Err(Win32Error::InvalidWindow(target_hwnd));
        }

        let current = self.bound_windows.contains(&target_hwnd)
            || registry.is_spotlight_enabled(target_hwnd);
        let next = mode.resolve(current);
        registry.set_spotlight_enabled(target_hwnd, next)?;

        if next {
            self.bound_windows.insert(target_hwnd);
        } else {
            self.bound_windows.remove(&target_hwnd);
        }

        Ok(next)
    }

    /// Removes `target_hwnd` from the adapter and clears its registry flag if still valid.
    pub fn remove_window(&mut self, target_hwnd: HwndId, registry: &mut WindowStateRegistry) {
        self.bound_windows.remove(&target_hwnd);
        if is_valid_window(target_hwnd) && registry.is_spotlight_enabled(target_hwnd) {
            let _ = registry.set_spotlight_enabled(target_hwnd, false);
        }
    }

    /// Returns `true` when `target_hwnd` has an active per-window spotlight binding.
    #[must_use]
    pub fn is_window_enabled(&self, target_hwnd: HwndId) -> bool {
        self.bound_windows.contains(&target_hwnd)
    }

    /// Returns `true` when no windows are bound to per-window spotlight.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bound_windows.is_empty()
    }

    /// Returns all currently bound target window handles.
    #[must_use]
    pub fn active_windows(&self) -> Vec<HwndId> {
        self.bound_windows.iter().copied().collect()
    }

    /// Clears all bindings and resets `spotlight_enabled` on live windows in `registry`.
    pub fn shutdown_all(&mut self, registry: &mut WindowStateRegistry) {
        let hwnds: Vec<HwndId> = self.bound_windows.drain().collect();
        for hwnd in hwnds {
            if is_valid_window(hwnd) && registry.is_spotlight_enabled(hwnd) {
                let _ = registry.set_spotlight_enabled(hwnd, false);
            }
        }
    }
}

/// Global desktop Focus Spotlight & `AutoDimInactive` adapter.
#[derive(Debug, Default)]
pub struct DesktopSpotlightAdapter {
    pub(super) active: bool,
    pub(super) pulse_started_ms: Option<u64>,
    pub(super) last_cursor_screen: Option<(i32, i32)>,
    pub(super) fg_hwnd: Option<HwndId>,
    pub(super) fullscreen_paused: bool,
}

impl DesktopSpotlightAdapter {
    /// Creates a new inactive [`DesktopSpotlightAdapter`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Toggles global desktop spotlight active state and returns the new state.
    pub fn toggle_active(&mut self) -> bool {
        self.active = !self.active;
        self.active
    }

    /// Explicitly sets global desktop spotlight active state.
    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    /// Returns `true` when global desktop spotlight is toggled on.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Starts or restarts a `750ms` presentation pulse ring animation at `now_ms`.
    pub fn trigger_pulse(&mut self, now_ms: u64) {
        self.pulse_started_ms = Some(now_ms);
    }

    /// Updates tracked foreground window and fullscreen suspension state, skipping LumaPane's
    /// own `LumaPane.*` overlay windows.
    pub fn on_foreground_changed(
        &mut self,
        fg_hwnd: Option<HwndId>,
        fullscreen_active: bool,
    ) {
        self.fullscreen_paused = fullscreen_active;
        if let Some(hwnd) = fg_hwnd {
            if is_valid_window(hwnd) && !is_lumapane_overlay_window(hwnd) {
                self.fg_hwnd = Some(hwnd);
            } else {
                self.fg_hwnd = None;
            }
        } else {
            self.fg_hwnd = None;
        }
    }

    /// Computes active `0.0..=1.0` pulse animation progress or clears completed pulses.
    pub fn resolve_pulse_progress(&mut self, now_ms: u64) -> Option<f32> {
        let start = self.pulse_started_ms?;
        let elapsed = now_ms.saturating_sub(start);
        if elapsed >= SPOTLIGHT_PULSE_DURATION_MS {
            self.pulse_started_ms = None;
            None
        } else {
            Some((elapsed as f32 / SPOTLIGHT_PULSE_DURATION_MS as f32).clamp(0.0, 1.0))
        }
    }
}

