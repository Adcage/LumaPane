//! Safety-critical Win32 external window state registry and crash-ledger reconciliation.
//!
//! All mutations to external process windows (`WS_EX_TOPMOST`, `WS_EX_LAYERED`,
//! `WS_EX_TRANSPARENT`, `WS_EX_TOOLWINDOW`, `SetLayeredWindowAttributes`, and PiP
//! keep-alive positioning) must flow exclusively through [`WindowStateRegistry`] so
//! baseline properties are idempotently backed up to `recovery_ledger.json`.

use std::collections::HashMap;

use lumapane_core::{
    HwndId, OriginalWindowSnapshot, RecoveryLedger, RecoveryLedgerStore, RectI32,
    WindowShaderEffects, ACRYLIC_OPACITY_MAX_PERCENT, ACRYLIC_OPACITY_MIN_PERCENT,
    OPACITY_MAX_PERCENT, OPACITY_MIN_PERCENT,
};
use serde::{Deserialize, Serialize};
use tracing::{debug, info, trace, warn};
use windows::core::Error as WinError;
use windows::Win32::Foundation::{
    GetLastError, SetLastError, COLORREF, ERROR_ACCESS_DENIED, HWND, S_FALSE, S_OK, WIN32_ERROR,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{ITaskbarList, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::{
    GetLayeredWindowAttributes, GetWindowLongPtrW,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_NOTOPMOST,
    HWND_TOPMOST, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, SET_WINDOW_POS_FLAGS,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_APPWINDOW,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};

use crate::dpi::{get_virtual_screen_bounds, hwnd_from_id};
use crate::error::{Win32Error, Win32Result};
use crate::window::{
    get_window_pid, get_window_process_info, get_window_rect_raw, is_valid_window,
    is_window_maximized, WindowProcessInfo,
};

const MODULE_NAME: &str = "win32::registry";

#[path = "registry/attach.rs"]
mod attach;
#[path = "registry/queries.rs"]
mod queries;
#[path = "registry/reconcile.rs"]
mod reconcile;
#[path = "registry/types.rs"]
mod types;

pub use types::{alpha_to_percent, percent_to_alpha, ManagedWindowEntry};

use attach::ThreadInputAttachGuard;
use reconcile::{reconcile_snapshot_with, ReconcileOutcome};
use types::{FULL_OPAQUE_ALPHA, MIN_EFFECTIVE_ALPHA, PIP_CORNER_VISIBLE_PX, UIPI_ACCESS_DENIED_HINT};

/// Immutable baseline Win32 extended styles captured prior to LumaPane's first mutation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OriginalWindowStyle {
    pub had_topmost: bool,
    pub had_layered: bool,
    pub had_transparent: bool,
    pub had_toolwindow: bool,
    pub had_appwindow: bool,
    pub initial_alpha: u8,
}

impl OriginalWindowStyle {
    /// Captures the live extended style bits and layered alpha of `hwnd`.
    #[must_use]
    pub fn capture(hwnd: HwndId) -> Self {
        let ex_style = get_window_ex_style(hwnd);
        let had_topmost = (ex_style & WS_EX_TOPMOST.0) != 0;
        let had_layered = (ex_style & WS_EX_LAYERED.0) != 0;
        let had_transparent = (ex_style & WS_EX_TRANSPARENT.0) != 0;
        let had_toolwindow = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
        let had_appwindow = (ex_style & WS_EX_APPWINDOW.0) != 0;
        let initial_alpha = if had_layered {
            query_layered_window_alpha(hwnd).unwrap_or(FULL_OPAQUE_ALPHA)
        } else {
            FULL_OPAQUE_ALPHA
        };

        Self {
            had_topmost,
            had_layered,
            had_transparent,
            had_toolwindow,
            had_appwindow,
            initial_alpha,
        }
    }
}


struct ComApartmentGuard {
    should_uninit: bool,
}

impl ComApartmentGuard {
    fn acquire_sta() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            should_uninit: hr == S_OK || hr == S_FALSE,
        }
    }
}

impl Drop for ComApartmentGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Best-effort COM `ITaskbarList` helper that adds or removes a window's taskbar button.
pub fn set_taskbar_tab_visible(hwnd: HwndId, visible: bool) -> bool {
    if !is_valid_window(hwnd) {
        return false;
    }

    let _com_guard = ComApartmentGuard::acquire_sta();
    let taskbar: ITaskbarList =
        match unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) } {
            Ok(instance) => instance,
            Err(err) => {
                debug!(
                    module = MODULE_NAME,
                    action = "taskbar_com_create",
                    hwnd = hwnd.as_i64(),
                    visible,
                    error = %err,
                    "ITaskbarList unavailable in current shell environment"
                );
                return false;
            }
        };

    if let Err(err) = unsafe { taskbar.HrInit() } {
        debug!(
            module = MODULE_NAME,
            action = "taskbar_hr_init",
            hwnd = hwnd.as_i64(),
            visible,
            error = %err,
            "ITaskbarList::HrInit failed"
        );
        return false;
    }

    let raw = hwnd_from_id(hwnd);
    let op_res = if visible {
        unsafe { taskbar.AddTab(raw) }
    } else {
        unsafe { taskbar.DeleteTab(raw) }
    };

    match op_res {
        Ok(()) => true,
        Err(err) => {
            debug!(
                module = MODULE_NAME,
                action = "taskbar_tab_toggle",
                hwnd = hwnd.as_i64(),
                visible,
                error = %err,
                "ITaskbarList tab visibility update failed"
            );
            false
        }
    }
}

/// Authoritative state machine managing all external Win32 window style modifications.
#[derive(Debug)]

pub struct WindowStateRegistry {
    pub(super) entries: HashMap<HwndId, ManagedWindowEntry>,
    pub(super) ledger: RecoveryLedger,
    pub(super) ledger_store: Option<RecoveryLedgerStore>,
}


impl WindowStateRegistry {
    /// Enables or disables Always-on-Top on `hwnd`, honoring `pause_when_maximized`.
    ///
    /// Returns whether the window is effectively topmost after the operation (used by
    /// the overlay subsystem to show or hide the highlight border).
    pub fn set_topmost(
        &mut self,
        hwnd: HwndId,
        enabled: bool,
        pause_when_maximized: bool,
    ) -> Win32Result<bool> {
        if !is_valid_window(hwnd) {
            return Err(Win32Error::InvalidWindow(hwnd));
        }

        if !enabled && !self.entries.contains_key(&hwnd) {
            return Ok(false);
        }

        if enabled {
            self.ensure_managed_entry(hwnd)?;
            let should_pause = pause_when_maximized && is_window_maximized(hwnd);
            if let Err(err) = set_window_topmost_zorder(hwnd, !should_pause) {
                let _ = self.prune_if_at_baseline(hwnd);
                return Err(err);
            }

            if let Some(entry) = self.entries.get_mut(&hwnd) {
                entry.topmost_enabled = true;
                entry.topmost_paused_by_maximize = should_pause;
            }

            let effective = !should_pause;
            info!(
                module = MODULE_NAME,
                action = "set_topmost",
                hwnd = hwnd.as_i64(),
                enabled = true,
                paused_by_maximize = should_pause,
                effective_topmost = effective,
                "Updated window topmost state"
            );
            Ok(effective)
        } else {
            let restore_topmost = self
                .entries
                .get(&hwnd)
                .is_some_and(|entry| entry.original.had_topmost);
            set_window_topmost_zorder(hwnd, restore_topmost)?;

            if let Some(entry) = self.entries.get_mut(&hwnd) {
                entry.topmost_enabled = false;
                entry.topmost_paused_by_maximize = false;
            }

            info!(
                module = MODULE_NAME,
                action = "set_topmost",
                hwnd = hwnd.as_i64(),
                enabled = false,
                restored_native_topmost = restore_topmost,
                "Disabled LumaPane window topmost override"
            );
            self.prune_if_at_baseline(hwnd)?;
            Ok(false)
        }
    }

    /// Toggles Always-on-Top for `hwnd` and returns whether it is now effectively topmost.
    pub fn toggle_topmost(
        &mut self,
        hwnd: HwndId,
        pause_when_maximized: bool,
    ) -> Win32Result<bool> {
        let currently_enabled = self
            .entries
            .get(&hwnd)
            .is_some_and(|entry| entry.topmost_enabled);
        self.set_topmost(hwnd, !currently_enabled, pause_when_maximized)
    }

    /// Queries `IsZoomed(hwnd)` and pauses or resumes `WS_EX_TOPMOST` when needed.
    ///
    /// Returns `Some(false)` when paused (hide border), `Some(true)` when resumed (show border),
    /// or `None` when no Z-order transition occurred.
    pub fn on_window_maximize_check(
        &mut self,
        hwnd: HwndId,
        pause_when_maximized: bool,
    ) -> Win32Result<Option<bool>> {
        if !self.entries.contains_key(&hwnd) {
            return Ok(None);
        }
        if !is_valid_window(hwnd) {
            return Err(Win32Error::InvalidWindow(hwnd));
        }

        let maximized = is_window_maximized(hwnd);
        self.apply_maximized_state(hwnd, maximized, pause_when_maximized)
    }

    /// Applies a known maximization state to a managed window's topmost auto-pause state machine.
    pub fn apply_maximized_state(
        &mut self,
        hwnd: HwndId,
        is_maximized: bool,
        pause_when_maximized: bool,
    ) -> Win32Result<Option<bool>> {
        let Some((topmost_enabled, paused)) = self
            .entries
            .get(&hwnd)
            .map(|e| (e.topmost_enabled, e.topmost_paused_by_maximize))
        else {
            return Ok(None);
        };

        if !is_valid_window(hwnd) {
            return Err(Win32Error::InvalidWindow(hwnd));
        }

        if !topmost_enabled {
            return Ok(None);
        }

        if pause_when_maximized && is_maximized && !paused {
            set_window_topmost_zorder(hwnd, false)?;
            if let Some(entry) = self.entries.get_mut(&hwnd) {
                entry.topmost_paused_by_maximize = true;
            }
            debug!(
                module = MODULE_NAME,
                action = "pause_topmost_on_maximize",
                hwnd = hwnd.as_i64(),
                "Temporarily paused topmost while window is maximized"
            );
            return Ok(Some(false));
        }

        if (!pause_when_maximized || !is_maximized) && paused {
            set_window_topmost_zorder(hwnd, true)?;
            if let Some(entry) = self.entries.get_mut(&hwnd) {
                entry.topmost_paused_by_maximize = false;
            }
            debug!(
                module = MODULE_NAME,
                action = "resume_topmost_after_maximize",
                hwnd = hwnd.as_i64(),
                "Resumed topmost after window exited maximized pause"
            );
            return Ok(Some(true));
        }

        Ok(None)
    }

    /// Disables Always-on-Top on all currently topmost managed windows and returns affected handles.
    pub fn untop_all_windows(&mut self) -> Vec<HwndId> {
        let candidates: Vec<HwndId> = self
            .entries
            .values()
            .filter(|entry| entry.topmost_enabled)
            .map(|entry| entry.hwnd)
            .collect();

        let mut affected = Vec::with_capacity(candidates.len());
        for hwnd in candidates {
            if !is_valid_window(hwnd) {
                self.on_window_destroyed(hwnd);
                affected.push(hwnd);
                continue;
            }

            match self.set_topmost(hwnd, false, false) {
                Ok(_) => affected.push(hwnd),
                Err(err) => {
                    warn!(
                        module = MODULE_NAME,
                        action = "untop_all_windows",
                        hwnd = hwnd.as_i64(),
                        error = %err,
                        "Failed to clear topmost during batch untop"
                    );
                }
            }
        }

        affected
    }

    /// Sets LumaPane's opacity override alpha (`26..=255`, where `255` disables the override).
    pub fn set_opacity_alpha(&mut self, hwnd: HwndId, alpha: u8) -> Win32Result<()> {
        if !is_valid_window(hwnd) {
            return Err(Win32Error::InvalidWindow(hwnd));
        }

        let clamped = alpha.max(MIN_EFFECTIVE_ALPHA);
        if clamped == FULL_OPAQUE_ALPHA && !self.entries.contains_key(&hwnd) {
            return Ok(());
        }

        if clamped < FULL_OPAQUE_ALPHA {
            self.ensure_managed_entry(hwnd)?;
            let hover_restored = self
                .entries
                .get(&hwnd)
                .is_some_and(|entry| entry.hover_restored);

            let prev_ex = get_window_ex_style(hwnd);
            let mut ex_changed = false;
            let res = (|| -> Win32Result<()> {
                if (prev_ex & WS_EX_LAYERED.0) == 0 {
                    set_window_ex_style(hwnd, prev_ex | WS_EX_LAYERED.0)?;
                    ex_changed = true;
                }
                if !hover_restored {
                    set_layered_alpha(hwnd, clamped)?;
                }
                Ok(())
            })();

            if let Err(err) = res {
                if ex_changed {
                    let _ = set_window_ex_style(hwnd, prev_ex);
                }
                let _ = self.prune_if_at_baseline(hwnd);
                return Err(err);
            }

            if let Some(entry) = self.entries.get_mut(&hwnd) {
                entry.opacity_enabled = true;
                entry.acrylic_host_alpha_applied = false;
                entry.target_alpha = clamped;
                if !entry.hover_restored {
                    entry.current_alpha = clamped;
                }
            }

            debug!(
                module = MODULE_NAME,
                action = "set_opacity_alpha",
                hwnd = hwnd.as_i64(),
                target_alpha = clamped,
                "Applied LumaPane window opacity"
            );
            Ok(())
        } else {
            let (click_through, original) = match self.entries.get(&hwnd) {
                Some(entry) => (entry.click_through, entry.original),
                None => return Ok(()),
            };

            reconcile_layered_style_on_opacity_off(hwnd, click_through, original)?;

            if let Some(entry) = self.entries.get_mut(&hwnd) {
                entry.opacity_enabled = false;
                entry.acrylic_host_alpha_applied = false;
                entry.target_alpha = FULL_OPAQUE_ALPHA;
                entry.current_alpha = FULL_OPAQUE_ALPHA;
                entry.hover_restored = false;
            }

            debug!(
                module = MODULE_NAME,
                action = "disable_opacity_override",
                hwnd = hwnd.as_i64(),
                preserved_layered = click_through || original.had_layered,
                "Cleared LumaPane window opacity override"
            );
            self.prune_if_at_baseline(hwnd)?;
            Ok(())
        }
    }

    /// Adjusts a window's opacity percentage by `delta_percent` (clamped to `3%..=100%`).
    ///
    /// Returns the resulting effective opacity percentage.
    pub fn adjust_opacity_percent(
        &mut self,
        hwnd: HwndId,
        delta_percent: i16,
    ) -> Win32Result<u8> {
        let current_percent = self.entries.get(&hwnd).map_or(OPACITY_MAX_PERCENT, |entry| {
            if entry.opacity_enabled {
                alpha_to_percent(entry.target_alpha)
            } else {
                OPACITY_MAX_PERCENT
            }
        });
        let next_percent = (i16::from(current_percent) + delta_percent)
            .clamp(i16::from(OPACITY_MIN_PERCENT), i16::from(OPACITY_MAX_PERCENT))
            as u8;
        let next_alpha = if next_percent >= OPACITY_MAX_PERCENT {
            FULL_OPAQUE_ALPHA
        } else {
            percent_to_alpha(next_percent)
        };
        self.set_opacity_alpha(hwnd, next_alpha)?;
        Ok(next_percent)
    }

    /// Toggles window opacity between `percent_to_alpha(default_percent)` and `255`.
    ///
    /// Returns `true` when opacity override is active after toggling, or `false` when reset to `255`.
    pub fn toggle_opacity_preset(
        &mut self,
        hwnd: HwndId,
        default_percent: u8,
    ) -> Win32Result<bool> {
        let currently_enabled = self
            .entries
            .get(&hwnd)
            .is_some_and(|entry| entry.opacity_enabled);
        if currently_enabled {
            self.set_opacity_alpha(hwnd, FULL_OPAQUE_ALPHA)?;
            Ok(false)
        } else {
            let target = percent_to_alpha(default_percent);
            self.set_opacity_alpha(hwnd, target)?;
            Ok(target < FULL_OPAQUE_ALPHA)
        }
    }

    /// Updates interpolated alpha on 16ms hover-fade ticks without touching disk `recovery_ledger.json`.
    pub fn apply_hover_interpolated_alpha(
        &mut self,
        hwnd: HwndId,
        alpha: u8,
        hover_restored: bool,
    ) -> Win32Result<()> {
        if !is_valid_window(hwnd) {
            return Err(Win32Error::InvalidWindow(hwnd));
        }

        let is_opacity_active = self
            .entries
            .get(&hwnd)
            .is_some_and(|entry| entry.opacity_enabled);
        if !is_opacity_active {
            return Ok(());
        }

        let clamped = alpha.max(MIN_EFFECTIVE_ALPHA);
        let prev_ex = get_window_ex_style(hwnd);
        let mut ex_changed = false;
        if (prev_ex & WS_EX_LAYERED.0) == 0 {
            set_window_ex_style(hwnd, prev_ex | WS_EX_LAYERED.0)?;
            ex_changed = true;
        }
        if let Err(err) = set_layered_alpha(hwnd, clamped) {
            if ex_changed {
                let _ = set_window_ex_style(hwnd, prev_ex);
            }
            return Err(err);
        }

        if let Some(entry) = self.entries.get_mut(&hwnd) {
            entry.current_alpha = clamped;
            entry.hover_restored = hover_restored;
        }

        trace!(
            module = MODULE_NAME,
            action = "hover_alpha_tick",
            hwnd = hwnd.as_i64(),
            current_alpha = clamped,
            hover_restored
        );
        Ok(())
    }

    /// Enables or disables mouse click-through (`WS_EX_LAYERED | WS_EX_TRANSPARENT`) on `hwnd`.
    pub fn set_click_through(&mut self, hwnd: HwndId, enabled: bool) -> Win32Result<bool> {
        if !is_valid_window(hwnd) {
            return Err(Win32Error::InvalidWindow(hwnd));
        }

        if !enabled && !self.entries.contains_key(&hwnd) {
            return Ok(false);
        }

        if enabled {
            self.ensure_managed_entry(hwnd)?;
            let effective_alpha = self.entries.get(&hwnd).map_or(FULL_OPAQUE_ALPHA, |entry| {
                if entry.opacity_enabled || entry.acrylic_host_alpha_applied {
                    entry.current_alpha
                } else {
                    entry.original.initial_alpha
                }
            });

            let prev_ex = get_window_ex_style(hwnd);
            let next_ex = prev_ex | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;
            let mut ex_changed = false;
            let res = (|| -> Win32Result<()> {
                if next_ex != prev_ex {
                    set_window_ex_style(hwnd, next_ex)?;
                    ex_changed = true;
                }
                set_layered_alpha(hwnd, effective_alpha)?;
                Ok(())
            })();

            if let Err(err) = res {
                if ex_changed {
                    let _ = set_window_ex_style(hwnd, prev_ex);
                }
                let _ = self.prune_if_at_baseline(hwnd);
                return Err(err);
            }

            if let Some(entry) = self.entries.get_mut(&hwnd) {
                entry.click_through = true;
            }

            info!(
                module = MODULE_NAME,
                action = "set_click_through",
                hwnd = hwnd.as_i64(),
                enabled = true,
                effective_alpha,
                "Enabled window click-through"
            );
            Ok(true)
        } else {
            let (opacity_enabled, acrylic_host_alpha_applied, current_alpha, original) =
                match self.entries.get(&hwnd) {
                    Some(entry) => (
                        entry.opacity_enabled,
                        entry.acrylic_host_alpha_applied,
                        entry.current_alpha,
                        entry.original,
                    ),
                    None => return Ok(false),
                };

            let prev_ex = get_window_ex_style(hwnd);
            let mut ex_style = prev_ex;
            if original.had_transparent {
                ex_style |= WS_EX_TRANSPARENT.0;
            } else {
                ex_style &= !WS_EX_TRANSPARENT.0;
            }

            let mut ex_changed = false;
            let reconcile_res = (|| -> Win32Result<()> {
                if opacity_enabled || acrylic_host_alpha_applied {
                    ex_style |= WS_EX_LAYERED.0;
                    if ex_style != prev_ex {
                        set_window_ex_style(hwnd, ex_style)?;
                        ex_changed = true;
                    }
                    set_layered_alpha(hwnd, current_alpha)?;
                } else if original.had_layered {
                    ex_style |= WS_EX_LAYERED.0;
                    if ex_style != prev_ex {
                        set_window_ex_style(hwnd, ex_style)?;
                        ex_changed = true;
                    }
                    set_layered_alpha(hwnd, original.initial_alpha)?;
                } else {
                    if (prev_ex & WS_EX_LAYERED.0) != 0 {
                        let _ = set_layered_alpha(hwnd, FULL_OPAQUE_ALPHA);
                    }
                    ex_style &= !WS_EX_LAYERED.0;
                    if ex_style != prev_ex {
                        set_window_ex_style(hwnd, ex_style)?;
                        ex_changed = true;
                    }
                    flush_nonclient_frame(hwnd)?;
                }
                Ok(())
            })();

            if let Err(err) = reconcile_res {
                if ex_changed {
                    let _ = set_window_ex_style(hwnd, prev_ex);
                }
                return Err(err);
            }

            if let Some(entry) = self.entries.get_mut(&hwnd) {
                entry.click_through = false;
            }

            info!(
                module = MODULE_NAME,
                action = "set_click_through",
                hwnd = hwnd.as_i64(),
                enabled = false,
                "Disabled window click-through"
            );

            if !self.prune_if_at_baseline(hwnd)? {
                self.persist_ledger()?;
            }
            Ok(false)
        }
    }

    /// Toggles mouse click-through for `hwnd` and returns the new enabled state.
    pub fn toggle_click_through(&mut self, hwnd: HwndId) -> Win32Result<bool> {
        let currently_enabled = self
            .entries
            .get(&hwnd)
            .is_some_and(|entry| entry.click_through);
        self.set_click_through(hwnd, !currently_enabled)
    }

    /// Moves a PiP source window to a 2x2 virtual-desktop corner without calling `SW_HIDE`,
    /// removing its taskbar and `Alt+Tab` presence while keeping live DWM frame composition active.
    pub fn enter_pip_keepalive_hide(&mut self, hwnd: HwndId) -> Win32Result<RectI32> {
        if !is_valid_window(hwnd) {
            return Err(Win32Error::InvalidWindow(hwnd));
        }

        self.ensure_managed_entry(hwnd)?;

        let existing_saved = self.entries.get(&hwnd).and_then(|entry| entry.saved_rect);
        let raw_rect = match existing_saved {
            Some(saved) => saved,
            None => match get_window_rect_raw(hwnd) {
                Ok(rect) => rect,
                Err(err) => {
                    let _ = self.prune_if_at_baseline(hwnd);
                    return Err(err);
                }
            },
        };

        let already_removed = self
            .entries
            .get(&hwnd)
            .is_some_and(|entry| entry.taskbar_removed);
        let prev_ledger_pip = self
            .ledger
            .get_hwnd(hwnd.as_i64())
            .map(|snap| (snap.saved_rect, snap.taskbar_removed));

        // Write-Ahead Ledger (WAL): persist intended PiP placement and taskbar removal
        // BEFORE mutating external taskbar state, GWL_EXSTYLE, or window coordinates.
        self.ledger
            .record_pip_placement_if_unset(hwnd.as_i64(), raw_rect, true);
        if let Err(err) = self.persist_ledger() {
            if let Some((prev_rect, prev_taskbar)) = prev_ledger_pip {
                self.ledger
                    .set_pip_placement(hwnd.as_i64(), prev_rect, prev_taskbar);
            }
            let _ = self.prune_if_at_baseline(hwnd);
            return Err(err);
        }

        let removed_now = if already_removed {
            false
        } else {
            set_taskbar_tab_visible(hwnd, false)
        };
        let taskbar_removed = already_removed || removed_now;

        let current_ex = get_window_ex_style(hwnd);
        let hidden_ex = (current_ex | WS_EX_TOOLWINDOW.0) & !WS_EX_APPWINDOW.0;
        let mut ex_style_mutated = false;

        let apply_res = (|| -> Win32Result<(i32, i32)> {
            if hidden_ex != current_ex {
                set_window_ex_style(hwnd, hidden_ex)?;
                ex_style_mutated = true;
            }

            let vscreen = get_virtual_screen_bounds();
            let corner_x = vscreen.right.saturating_sub(PIP_CORNER_VISIBLE_PX);
            let corner_y = vscreen.bottom.saturating_sub(PIP_CORNER_VISIBLE_PX);
            set_window_pos_checked(
                hwnd,
                HWND::default(),
                corner_x,
                corner_y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
            Ok((corner_x, corner_y))
        })();

        let (corner_x, corner_y) = match apply_res {
            Ok(coords) => coords,
            Err(err) => {
                if ex_style_mutated {
                    let _ = set_window_ex_style(hwnd, current_ex);
                }
                if !already_removed && removed_now {
                    let _ = set_taskbar_tab_visible(hwnd, true);
                }
                if let Some((prev_rect, prev_taskbar)) = prev_ledger_pip {
                    self.ledger
                        .set_pip_placement(hwnd.as_i64(), prev_rect, prev_taskbar);
                }
                if let Ok(false) = self.prune_if_at_baseline(hwnd) {
                    let _ = self.persist_ledger();
                }
                return Err(err);
            }
        };

        if !taskbar_removed
            && self
                .ledger
                .set_pip_placement(hwnd.as_i64(), Some(raw_rect), false)
        {
            let _ = self.persist_ledger();
        }

        if let Some(entry) = self.entries.get_mut(&hwnd) {
            entry.pip_hidden_active = true;
            entry.saved_rect = Some(raw_rect);
            entry.taskbar_removed = taskbar_removed;
        }

        info!(
            module = MODULE_NAME,
            action = "enter_pip_keepalive_hide",
            hwnd = hwnd.as_i64(),
            corner_x,
            corner_y,
            taskbar_removed,
            "Moved PiP source window to keep-alive virtual screen corner"
        );
        Ok(raw_rect)
    }

    /// Restores a PiP-hidden window back to its pre-PiP screen rectangle, `Alt+Tab` style, and taskbar slot.
    pub fn exit_pip_restore(&mut self, hwnd: HwndId) -> Win32Result<()> {
        if !is_valid_window(hwnd) {
            return Err(Win32Error::InvalidWindow(hwnd));
        }

        let Some((original, saved_rect, taskbar_removed, pip_active)) =
            self.entries.get(&hwnd).map(|entry| {
                (
                    entry.original,
                    entry.saved_rect,
                    entry.taskbar_removed,
                    entry.pip_hidden_active,
                )
            })
        else {
            return Ok(());
        };

        if !pip_active && saved_rect.is_none() && !taskbar_removed {
            return Ok(());
        }

        let mut ex_style = get_window_ex_style(hwnd);
        if original.had_toolwindow {
            ex_style |= WS_EX_TOOLWINDOW.0;
        } else {
            ex_style &= !WS_EX_TOOLWINDOW.0;
        }
        if original.had_appwindow {
            ex_style |= WS_EX_APPWINDOW.0;
        } else {
            ex_style &= !WS_EX_APPWINDOW.0;
        }
        set_window_ex_style(hwnd, ex_style)?;

        if let Some(rect) = saved_rect {
            set_window_pos_checked(
                hwnd,
                HWND::default(),
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )?;
        } else {
            flush_nonclient_frame(hwnd)?;
        }

        if taskbar_removed {
            let _ = set_taskbar_tab_visible(hwnd, true);
        }

        if let Some(entry) = self.entries.get_mut(&hwnd) {
            entry.pip_hidden_active = false;
            entry.saved_rect = None;
            entry.taskbar_removed = false;
        }

        self.ledger.clear_pip_placement(hwnd.as_i64());
        if !self.prune_if_at_baseline(hwnd)? {
            self.persist_ledger()?;
        }

        info!(
            module = MODULE_NAME,
            action = "exit_pip_restore",
            hwnd = hwnd.as_i64(),
            "Restored PiP source window placement and shell visibility"
        );
        Ok(())
    }

    /// Updates the Layer 1 [`WindowShaderEffects`] combination for `hwnd`.
    ///
    /// When any shader effect is active, mutually exclusive Acrylic mode is cleared and any
    /// Acrylic-owned host alpha is restored to the baseline snapshot if no custom opacity override
    /// is active.
    pub fn set_shader_effects(
        &mut self,
        hwnd: HwndId,
        effects: WindowShaderEffects,
    ) -> Win32Result<WindowShaderEffects> {
        if !is_valid_window(hwnd) {
            return Err(Win32Error::InvalidWindow(hwnd));
        }

        if !effects.is_any_active() && !self.entries.contains_key(&hwnd) {
            return Ok(WindowShaderEffects::default());
        }

        self.ensure_managed_entry(hwnd)?;

        if effects.is_any_active() {
            let should_restore_acrylic_alpha = self.entries.get(&hwnd).and_then(|entry| {
                (entry.acrylic_host_alpha_applied && !entry.opacity_enabled).then_some((
                    entry.click_through,
                    entry.original,
                ))
            });

            if let Some((click_through, original)) = should_restore_acrylic_alpha {
                if let Err(err) =
                    reconcile_layered_style_on_opacity_off(hwnd, click_through, original)
                {
                    let _ = self.prune_if_at_baseline(hwnd);
                    return Err(err);
                }
            }

            if let Some(entry) = self.entries.get_mut(&hwnd) {
                entry.acrylic_mode = false;
                if entry.acrylic_host_alpha_applied {
                    entry.acrylic_host_alpha_applied = false;
                    if !entry.opacity_enabled {
                        entry.target_alpha = FULL_OPAQUE_ALPHA;
                        entry.current_alpha = FULL_OPAQUE_ALPHA;
                        entry.hover_restored = false;
                    }
                }
            }
        }

        if let Some(entry) = self.entries.get_mut(&hwnd) {
            entry.shader_effects = effects;
        }
        self.prune_if_at_baseline(hwnd)?;
        Ok(effects)
    }


    /// Enables or disables mutually exclusive dual-layer True Acrylic translucency on `hwnd`.
    ///
    /// When enabled, `shader_effects` is cleared and, unless custom `opacity_enabled` is active,
    /// `hwnd` receives a uniform layered alpha corresponding to `acrylic_opacity_percent` (`35..=95`)
    /// without marking `opacity_enabled = true`.
    pub fn set_acrylic_mode(
        &mut self,
        hwnd: HwndId,
        enabled: bool,
        acrylic_opacity_percent: u8,
    ) -> Win32Result<bool> {
        if !is_valid_window(hwnd) {
            return Err(Win32Error::InvalidWindow(hwnd));
        }

        if !enabled && !self.entries.contains_key(&hwnd) {
            return Ok(false);
        }

        if enabled {
            self.ensure_managed_entry(hwnd)?;
            let custom_opacity_active = self
                .entries
                .get(&hwnd)
                .is_some_and(|entry| entry.opacity_enabled);

            if !custom_opacity_active {
                let acrylic_alpha = percent_to_alpha(
                    acrylic_opacity_percent
                        .clamp(ACRYLIC_OPACITY_MIN_PERCENT, ACRYLIC_OPACITY_MAX_PERCENT),
                );
                if let Err(err) = apply_layered_host_alpha(hwnd, acrylic_alpha) {
                    let _ = self.prune_if_at_baseline(hwnd);
                    return Err(err);
                }

                if let Some(entry) = self.entries.get_mut(&hwnd) {
                    entry.shader_effects = WindowShaderEffects::default();
                    entry.acrylic_mode = true;
                    entry.acrylic_host_alpha_applied = true;
                    entry.target_alpha = acrylic_alpha;
                    entry.current_alpha = acrylic_alpha;
                    entry.hover_restored = false;
                }
            } else if let Some(entry) = self.entries.get_mut(&hwnd) {
                entry.shader_effects = WindowShaderEffects::default();
                entry.acrylic_mode = true;
            }

            Ok(true)
        } else {
            let Some((acrylic_host_alpha_applied, opacity_enabled, click_through, original)) =
                self.entries.get(&hwnd).map(|entry| {
                    (
                        entry.acrylic_host_alpha_applied,
                        entry.opacity_enabled,
                        entry.click_through,
                        entry.original,
                    )
                })
            else {
                return Ok(false);
            };

            if acrylic_host_alpha_applied && !opacity_enabled {
                reconcile_layered_style_on_opacity_off(hwnd, click_through, original)?;
            }

            if let Some(entry) = self.entries.get_mut(&hwnd) {
                entry.acrylic_mode = false;
                entry.acrylic_host_alpha_applied = false;
                if !entry.opacity_enabled {
                    entry.target_alpha = FULL_OPAQUE_ALPHA;
                    entry.current_alpha = FULL_OPAQUE_ALPHA;
                    entry.hover_restored = false;
                }
            }

            self.prune_if_at_baseline(hwnd)?;
            Ok(false)
        }
    }

    /// Updates live host window alpha when Acrylic opacity changes in Settings or the Hover Toolbar,
    /// only if `acrylic_mode && acrylic_host_alpha_applied && !opacity_enabled`.
    pub fn update_acrylic_opacity_if_applied(
        &mut self,
        hwnd: HwndId,
        acrylic_opacity_percent: u8,
    ) -> Win32Result<()> {
        if !is_valid_window(hwnd) {
            return Err(Win32Error::InvalidWindow(hwnd));
        }

        let should_update = self.entries.get(&hwnd).is_some_and(|entry| {
            entry.acrylic_mode && entry.acrylic_host_alpha_applied && !entry.opacity_enabled
        });
        if !should_update {
            return Ok(());
        }

        let acrylic_alpha = percent_to_alpha(
            acrylic_opacity_percent.clamp(ACRYLIC_OPACITY_MIN_PERCENT, ACRYLIC_OPACITY_MAX_PERCENT),
        );
        apply_layered_host_alpha(hwnd, acrylic_alpha)?;

        if let Some(entry) = self.entries.get_mut(&hwnd) {
            entry.target_alpha = acrylic_alpha;
            entry.current_alpha = acrylic_alpha;
            entry.hover_restored = false;
        }
        Ok(())
    }



    /// Enables or disables per-window Focus Spotlight mask tracking for `hwnd`.
    pub fn set_spotlight_enabled(&mut self, hwnd: HwndId, enabled: bool) -> Win32Result<bool> {
        if !is_valid_window(hwnd) {
            return Err(Win32Error::InvalidWindow(hwnd));
        }
        if !enabled && !self.entries.contains_key(&hwnd) {
            return Ok(false);
        }

        self.ensure_managed_entry(hwnd)?;
        if let Some(entry) = self.entries.get_mut(&hwnd) {
            entry.spotlight_enabled = enabled;
        }
        self.prune_if_at_baseline(hwnd)?;
        Ok(enabled)
    }



    /// Updates the manual desktop-anchor attachment flag for `hwnd`.
    pub fn set_manual_anchor(&mut self, hwnd: HwndId, enabled: bool) -> Win32Result<bool> {
        if !is_valid_window(hwnd) {
            return Err(Win32Error::InvalidWindow(hwnd));
        }
        if !enabled && !self.entries.contains_key(&hwnd) {
            return Ok(false);
        }

        self.ensure_managed_entry(hwnd)?;
        if let Some(entry) = self.entries.get_mut(&hwnd) {
            entry.manual_anchor = enabled;
        }
        self.prune_if_at_baseline(hwnd)?;
        Ok(enabled)
    }



    /// Purges a destroyed `hwnd` from memory and `recovery_ledger.json` without calling Win32 APIs.
    pub fn on_window_destroyed(&mut self, hwnd: HwndId) -> bool {
        let removed_entry = self.entries.remove(&hwnd).is_some();
        let removed_ledger = self.ledger.remove_hwnd(hwnd.as_i64()).is_some();

        if removed_ledger {
            if let Err(err) = self.persist_ledger() {
                warn!(
                    module = MODULE_NAME,
                    action = "on_window_destroyed",
                    hwnd = hwnd.as_i64(),
                    error = %err,
                    "Failed to persist recovery ledger after window destruction"
                );
            }
        }

        if removed_entry || removed_ledger {
            debug!(
                module = MODULE_NAME,
                action = "on_window_destroyed",
                hwnd = hwnd.as_i64(),
                "Purged destroyed window from state registry and ledger"
            );
        }

        removed_entry || removed_ledger
    }

    /// Restores a single managed live external window completely back to its baseline snapshot.
    pub fn restore_window(&mut self, hwnd: HwndId) -> Win32Result<bool> {
        let Some(entry) = self.entries.get(&hwnd).cloned() else {
            return Ok(false);
        };

        if !is_valid_window(hwnd) {
            self.on_window_destroyed(hwnd);
            return Ok(false);
        }

        restore_live_window_from_entry(&entry)?;

        self.entries.remove(&hwnd);
        self.ledger.remove_hwnd(hwnd.as_i64());
        self.persist_ledger()?;

        info!(
            module = MODULE_NAME,
            action = "restore_window",
            hwnd = hwnd.as_i64(),
            exe_name = %entry.exe_name,
            "Restored external window to original baseline state"
        );
        Ok(true)
    }

    /// Restores all managed live external windows back to baseline, also attempting recovery of
    /// any previously retained crash-ledger entries. Entries that fail to restore while still live
    /// are preserved in `recovery_ledger.json` rather than cleared.
    pub fn restore_all_windows(&mut self) -> usize {
        let active_hwnds: Vec<HwndId> = self.entries.keys().copied().collect();
        let mut restored_count = 0_usize;
        let mut failed_active_count = 0_usize;

        for hwnd in active_hwnds {
            let Some(entry) = self.entries.get(&hwnd).cloned() else {
                continue;
            };

            if !is_valid_window(hwnd) {
                self.entries.remove(&hwnd);
                self.ledger.remove_hwnd(hwnd.as_i64());
                continue;
            }

            match restore_live_window_from_entry(&entry) {
                Ok(()) => {
                    restored_count += 1;
                    self.entries.remove(&hwnd);
                    self.ledger.remove_hwnd(hwnd.as_i64());
                }
                Err(err) => {
                    if !is_valid_window(hwnd) {
                        self.entries.remove(&hwnd);
                        self.ledger.remove_hwnd(hwnd.as_i64());
                    } else {
                        failed_active_count += 1;
                        warn!(
                            module = MODULE_NAME,
                            action = "restore_all_windows",
                            hwnd = entry.hwnd.as_i64(),
                            exe_name = %entry.exe_name,
                            error = %err,
                            "Retaining live external window in registry and recovery ledger after restore failure"
                        );
                    }
                }
            }
        }

        let orphan_snapshots: Vec<OriginalWindowSnapshot> = self
            .ledger
            .entries
            .iter()
            .filter(|snap| !self.entries.contains_key(&HwndId::from_i64(snap.hwnd)))
            .cloned()
            .collect();

        for snap in orphan_snapshots {
            match reconcile_snapshot_with(
                &snap,
                is_valid_window,
                get_window_process_info,
                get_window_pid,
                restore_live_window_from_snapshot,
            ) {
                ReconcileOutcome::Recovered => {
                    restored_count += 1;
                    self.ledger.remove_hwnd(snap.hwnd);
                }
                ReconcileOutcome::DiscardedStale => {
                    self.ledger.remove_hwnd(snap.hwnd);
                }
                ReconcileOutcome::RetainForRetry => {}
            }
        }

        if let Some(store) = &self.ledger_store {
            let sync_res = if self.ledger.is_empty() {
                store.clear_on_disk()
            } else {
                store.save(&self.ledger)
            };
            if let Err(err) = sync_res {
                warn!(
                    module = MODULE_NAME,
                    action = "sync_ledger_on_restore_all",
                    retained_ledger_count = self.ledger.len(),
                    error = %err,
                    "Failed to synchronize recovery_ledger.json on disk after restore_all_windows"
                );
            }
        }

        info!(
            module = MODULE_NAME,
            action = "restore_all_windows",
            restored_count,
            failed_active_count,
            retained_ledger_count = self.ledger.len(),
            "Completed bulk restoration of managed external windows"
        );
        restored_count
    }

    fn ensure_managed_entry(&mut self, hwnd: HwndId) -> Win32Result<()> {
        if self.entries.contains_key(&hwnd) {
            return Ok(());
        }

        if !is_valid_window(hwnd) {
            return Err(Win32Error::InvalidWindow(hwnd));
        }

        let Some(proc_info) = get_window_process_info(hwnd) else {
            if !is_valid_window(hwnd) {
                return Err(Win32Error::InvalidWindow(hwnd));
            }
            return Err(Win32Error::AccessDenied {
                action: "OpenProcess",
                detail: UIPI_ACCESS_DENIED_HINT.to_string(),
            });
        };

        let live_original = OriginalWindowStyle::capture(hwnd);
        let (original, inherited_saved_rect, inherited_taskbar_removed) =
            if let Some(existing_snap) = self.ledger.get_hwnd(hwnd.as_i64()).cloned() {
                if existing_snap.pid == proc_info.pid
                    && existing_snap.exe_name.eq_ignore_ascii_case(&proc_info.exe_name)
                {
                    let inherited_original = OriginalWindowStyle {
                        had_topmost: existing_snap.had_topmost,
                        had_layered: existing_snap.had_layered,
                        had_transparent: existing_snap.had_transparent,
                        had_toolwindow: existing_snap
                            .had_toolwindow
                            .unwrap_or(live_original.had_toolwindow),
                        had_appwindow: existing_snap
                            .had_appwindow
                            .unwrap_or(live_original.had_appwindow),
                        initial_alpha: existing_snap.initial_alpha,
                    };
                    (
                        inherited_original,
                        existing_snap.saved_rect,
                        existing_snap.taskbar_removed,
                    )
                } else {
                    let replacement = OriginalWindowSnapshot {
                        hwnd: hwnd.as_i64(),
                        pid: proc_info.pid,
                        exe_name: proc_info.exe_name.clone(),
                        had_topmost: live_original.had_topmost,
                        had_layered: live_original.had_layered,
                        had_transparent: live_original.had_transparent,
                        had_toolwindow: Some(live_original.had_toolwindow),
                        had_appwindow: Some(live_original.had_appwindow),
                        initial_alpha: live_original.initial_alpha,
                        saved_rect: None,
                        taskbar_removed: false,
                    };
                    self.ledger.replace_hwnd(replacement);
                    if let Err(err) = self.persist_ledger() {
                        self.ledger.replace_hwnd(existing_snap);
                        return Err(err);
                    }
                    (live_original, None, false)
                }
            } else {
                let snapshot = OriginalWindowSnapshot {
                    hwnd: hwnd.as_i64(),
                    pid: proc_info.pid,
                    exe_name: proc_info.exe_name.clone(),
                    had_topmost: live_original.had_topmost,
                    had_layered: live_original.had_layered,
                    had_transparent: live_original.had_transparent,
                    had_toolwindow: Some(live_original.had_toolwindow),
                    had_appwindow: Some(live_original.had_appwindow),
                    initial_alpha: live_original.initial_alpha,
                    saved_rect: None,
                    taskbar_removed: false,
                };
                if self.ledger.record_first_touch(snapshot) {
                    if let Err(err) = self.persist_ledger() {
                        self.ledger.remove_hwnd(hwnd.as_i64());
                        return Err(err);
                    }
                }
                (live_original, None, false)
            };

        let entry = ManagedWindowEntry {
            hwnd,
            pid: proc_info.pid,
            exe_name: proc_info.exe_name,
            original,
            topmost_enabled: false,
            topmost_paused_by_maximize: false,
            opacity_enabled: false,
            target_alpha: FULL_OPAQUE_ALPHA,
            current_alpha: FULL_OPAQUE_ALPHA,
            hover_restored: false,
            click_through: false,
            pip_hidden_active: false,
            saved_rect: inherited_saved_rect,
            taskbar_removed: inherited_taskbar_removed,
            shader_effects: WindowShaderEffects::default(),
            acrylic_mode: false,
            acrylic_host_alpha_applied: false,
            spotlight_enabled: false,
            manual_anchor: false,
        };

        debug!(
            module = MODULE_NAME,
            action = "capture_first_touch_baseline",
            hwnd = hwnd.as_i64(),
            pid = entry.pid,
            exe_name = %entry.exe_name,
            had_topmost = original.had_topmost,
            had_layered = original.had_layered,
            had_transparent = original.had_transparent,
            had_toolwindow = original.had_toolwindow,
            had_appwindow = original.had_appwindow,
            initial_alpha = original.initial_alpha,
            "Captured immutable first-touch baseline for external window"
        );

        self.entries.insert(hwnd, entry);
        Ok(())
    }

    fn prune_if_at_baseline(&mut self, hwnd: HwndId) -> Win32Result<bool> {
        let should_prune = self
            .entries
            .get(&hwnd)
            .is_some_and(ManagedWindowEntry::is_at_baseline);
        if !should_prune {
            return Ok(false);
        }

        self.entries.remove(&hwnd);
        if self.ledger.remove_hwnd(hwnd.as_i64()).is_some() {
            self.persist_ledger()?;
        }

        debug!(
            module = MODULE_NAME,
            action = "prune_baseline_entry",
            hwnd = hwnd.as_i64(),
            "Pruned baseline external window from registry and recovery ledger"
        );
        Ok(true)
    }

    fn persist_ledger(&self) -> Win32Result<()> {
        if let Some(store) = &self.ledger_store {
            store.save(&self.ledger)?;
        }
        Ok(())
    }
}

/// Reconciles `recovery_ledger.json` on startup, restoring only live windows whose
/// `(hwnd, pid, exe_name)` triple strictly matches the recorded pre-crash snapshot.
///
/// Entries for live windows that could not be resolved (e.g. elevated UIPI boundary) or
/// failed to restore are preserved on disk for retry rather than silently discarded.
pub fn reconcile_crash_ledger_on_startup(ledger_store: &RecoveryLedgerStore) -> Win32Result<usize> {
    reconcile_crash_ledger_with(
        ledger_store,
        is_valid_window,
        get_window_process_info,
        get_window_pid,
        restore_live_window_from_snapshot,
    )
}

fn reconcile_crash_ledger_with<FValid, FProc, FPid, FRestore>(
    ledger_store: &RecoveryLedgerStore,
    mut is_valid_fn: FValid,
    mut proc_info_fn: FProc,
    mut pid_fn: FPid,
    mut restore_fn: FRestore,
) -> Win32Result<usize>
where
    FValid: FnMut(HwndId) -> bool,
    FProc: FnMut(HwndId) -> Option<WindowProcessInfo>,
    FPid: FnMut(HwndId) -> Option<u32>,
    FRestore: FnMut(HwndId, &OriginalWindowSnapshot) -> Win32Result<()>,
{
    let ledger = ledger_store.load_or_empty()?;
    if ledger.is_empty() {
        return Ok(0);
    }

    let mut recovered_count = 0_usize;
    let mut retained_entries = Vec::new();
    for snap in &ledger.entries {
        match reconcile_snapshot_with(
            snap,
            &mut is_valid_fn,
            &mut proc_info_fn,
            &mut pid_fn,
            &mut restore_fn,
        ) {
            ReconcileOutcome::Recovered => recovered_count += 1,
            ReconcileOutcome::DiscardedStale => {}
            ReconcileOutcome::RetainForRetry => retained_entries.push(snap.clone()),
        }
    }

    if retained_entries.is_empty() {
        ledger_store.clear_on_disk()?;
    } else {
        let retained_count = retained_entries.len();
        let mut next_ledger = RecoveryLedger::default();
        next_ledger.replace_entries(retained_entries);
        ledger_store.save(&next_ledger)?;
        warn!(
            module = MODULE_NAME,
            action = "reconcile_retained_unresolved_entries",
            recovered_count,
            retained_count,
            "Preserved unresolved live window snapshots in recovery_ledger.json for future retry"
        );
    }

    Ok(recovered_count)
}

fn restore_live_window_from_entry(entry: &ManagedWindowEntry) -> Win32Result<()> {
    let hwnd = entry.hwnd;
    let original = entry.original;

    let current_ex = get_window_ex_style(hwnd);
    let mut next_ex = current_ex;

    if original.had_transparent {
        next_ex |= WS_EX_TRANSPARENT.0;
    } else {
        next_ex &= !WS_EX_TRANSPARENT.0;
    }

    if original.had_toolwindow {
        next_ex |= WS_EX_TOOLWINDOW.0;
    } else {
        next_ex &= !WS_EX_TOOLWINDOW.0;
    }

    if original.had_appwindow {
        next_ex |= WS_EX_APPWINDOW.0;
    } else {
        next_ex &= !WS_EX_APPWINDOW.0;
    }

    if original.had_layered {
        next_ex |= WS_EX_LAYERED.0;
        if next_ex != current_ex {
            set_window_ex_style(hwnd, next_ex)?;
        }
        set_layered_alpha(hwnd, original.initial_alpha)?;
    } else {
        if (current_ex & WS_EX_LAYERED.0) != 0 {
            let _ = set_layered_alpha(hwnd, FULL_OPAQUE_ALPHA);
        }
        next_ex &= !WS_EX_LAYERED.0;
        if next_ex != current_ex {
            set_window_ex_style(hwnd, next_ex)?;
        }
    }

    apply_restored_zorder_and_placement(hwnd, original.had_topmost, entry.saved_rect)?;

    if entry.taskbar_removed {
        let _ = set_taskbar_tab_visible(hwnd, true);
    }

    Ok(())
}

fn restore_live_window_from_snapshot(
    hwnd: HwndId,
    snap: &OriginalWindowSnapshot,
) -> Win32Result<()> {
    let current_ex = get_window_ex_style(hwnd);
    let mut next_ex = current_ex;

    if snap.had_transparent {
        next_ex |= WS_EX_TRANSPARENT.0;
    } else {
        next_ex &= !WS_EX_TRANSPARENT.0;
    }

    match snap.had_toolwindow {
        Some(true) => next_ex |= WS_EX_TOOLWINDOW.0,
        Some(false) => next_ex &= !WS_EX_TOOLWINDOW.0,
        None => {
            if snap.saved_rect.is_some() || snap.taskbar_removed {
                next_ex &= !WS_EX_TOOLWINDOW.0;
            }
        }
    }

    if let Some(had_appwindow) = snap.had_appwindow {
        if had_appwindow {
            next_ex |= WS_EX_APPWINDOW.0;
        } else {
            next_ex &= !WS_EX_APPWINDOW.0;
        }
    }

    if snap.had_layered {
        next_ex |= WS_EX_LAYERED.0;
        if next_ex != current_ex {
            set_window_ex_style(hwnd, next_ex)?;
        }
        set_layered_alpha(hwnd, snap.initial_alpha)?;
    } else {
        if (current_ex & WS_EX_LAYERED.0) != 0 {
            let _ = set_layered_alpha(hwnd, FULL_OPAQUE_ALPHA);
        }
        next_ex &= !WS_EX_LAYERED.0;
        if next_ex != current_ex {
            set_window_ex_style(hwnd, next_ex)?;
        }
    }

    apply_restored_zorder_and_placement(hwnd, snap.had_topmost, snap.saved_rect)?;

    if snap.taskbar_removed {
        let _ = set_taskbar_tab_visible(hwnd, true);
    }

    Ok(())
}

fn apply_restored_zorder_and_placement(
    hwnd: HwndId,
    had_topmost: bool,
    saved_rect: Option<RectI32>,
) -> Win32Result<()> {
    let z_insert_after = if had_topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };

    if let Some(rect) = saved_rect {
        set_window_pos_checked(
            hwnd,
            z_insert_after,
            rect.left,
            rect.top,
            rect.width(),
            rect.height(),
            SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )?;
    } else {
        set_window_pos_checked(
            hwnd,
            z_insert_after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )?;
    }

    ensure_topmost_flag_matches(hwnd, had_topmost)?;
    Ok(())
}

fn apply_layered_host_alpha(hwnd: HwndId, alpha: u8) -> Win32Result<()> {
    let prev_ex = get_window_ex_style(hwnd);
    let mut ex_changed = false;
    let res = (|| -> Win32Result<()> {
        if (prev_ex & WS_EX_LAYERED.0) == 0 {
            set_window_ex_style(hwnd, prev_ex | WS_EX_LAYERED.0)?;
            ex_changed = true;
        }
        set_layered_alpha(hwnd, alpha)?;
        Ok(())
    })();

    if let Err(err) = res {
        if ex_changed {
            let _ = set_window_ex_style(hwnd, prev_ex);
        }
        return Err(err);
    }
    Ok(())
}

fn reconcile_layered_style_on_opacity_off(
    hwnd: HwndId,
    click_through: bool,
    original: OriginalWindowStyle,
) -> Win32Result<()> {
    let prev_ex = get_window_ex_style(hwnd);
    let mut ex_changed = false;
    let res = (|| -> Win32Result<()> {
        if click_through {
            let next_ex = prev_ex | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;
            if next_ex != prev_ex {
                set_window_ex_style(hwnd, next_ex)?;
                ex_changed = true;
            }
            set_layered_alpha(hwnd, original.initial_alpha)?;
        } else if original.had_layered {
            let next_ex = prev_ex | WS_EX_LAYERED.0;
            if next_ex != prev_ex {
                set_window_ex_style(hwnd, next_ex)?;
                ex_changed = true;
            }
            set_layered_alpha(hwnd, original.initial_alpha)?;
        } else {
            if (prev_ex & WS_EX_LAYERED.0) != 0 {
                let _ = set_layered_alpha(hwnd, FULL_OPAQUE_ALPHA);
            }
            let next_ex = prev_ex & !WS_EX_LAYERED.0;
            if next_ex != prev_ex {
                set_window_ex_style(hwnd, next_ex)?;
                ex_changed = true;
            }
            flush_nonclient_frame(hwnd)?;
        }
        Ok(())
    })();

    if let Err(err) = res {
        if ex_changed {
            let _ = set_window_ex_style(hwnd, prev_ex);
        }
        return Err(err);
    }
    Ok(())
}

fn flush_nonclient_frame(hwnd: HwndId) -> Win32Result<()> {
    set_window_pos_checked(
        hwnd,
        HWND::default(),
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
    )
}


fn set_window_topmost_zorder(hwnd: HwndId, topmost: bool) -> Win32Result<()> {
    let insert_after = if topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;

    set_window_pos_checked(hwnd, insert_after, 0, 0, 0, 0, flags)?;
    ensure_topmost_flag_matches(hwnd, topmost)
}

fn ensure_topmost_flag_matches(hwnd: HwndId, expected_topmost: bool) -> Win32Result<()> {
    if ((get_window_ex_style(hwnd) & WS_EX_TOPMOST.0) != 0) == expected_topmost {
        return Ok(());
    }

    let insert_after = if expected_topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;

    for attempt in 0..5_u8 {
        {
            let _attach_guard = ThreadInputAttachGuard::try_attach_for_window(hwnd);
            set_window_pos_checked(hwnd, insert_after, 0, 0, 0, 0, flags)?;
        }
        if ((get_window_ex_style(hwnd) & WS_EX_TOPMOST.0) != 0) == expected_topmost {
            return Ok(());
        }
        if attempt < 4 {
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
    }

    Ok(())
}

fn set_window_pos_checked(
    hwnd: HwndId,
    insert_after: HWND,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    flags: SET_WINDOW_POS_FLAGS,
) -> Win32Result<()> {
    unsafe { SetWindowPos(hwnd_from_id(hwnd), insert_after, x, y, cx, cy, flags) }
        .map_err(|source| map_win32_mutation_error("SetWindowPos", source))
}

fn set_layered_alpha(hwnd: HwndId, alpha: u8) -> Win32Result<()> {
    unsafe { SetLayeredWindowAttributes(hwnd_from_id(hwnd), COLORREF(0), alpha, LWA_ALPHA) }
        .map_err(|source| map_win32_mutation_error("SetLayeredWindowAttributes", source))
}

fn get_window_ex_style(hwnd: HwndId) -> u32 {
    (unsafe { GetWindowLongPtrW(hwnd_from_id(hwnd), GWL_EXSTYLE) }) as u32
}

fn set_window_ex_style(hwnd: HwndId, new_ex_style: u32) -> Win32Result<()> {
    let raw = hwnd_from_id(hwnd);
    unsafe {
        SetLastError(WIN32_ERROR(0));
        let prev = SetWindowLongPtrW(raw, GWL_EXSTYLE, new_ex_style as isize);
        if prev == 0 {
            let last_err = GetLastError();
            if last_err != WIN32_ERROR(0) {
                return Err(map_win32_mutation_error(
                    "SetWindowLongPtrW",
                    WinError::from_hresult(last_err.to_hresult()),
                ));
            }
        }
    }
    Ok(())
}

fn query_layered_window_alpha(hwnd: HwndId) -> Option<u8> {
    let mut cr_key = COLORREF(0);
    let mut alpha: u8 = FULL_OPAQUE_ALPHA;
    let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
    let res = unsafe {
        GetLayeredWindowAttributes(
            hwnd_from_id(hwnd),
            Some(&mut cr_key),
            Some(&mut alpha),
            Some(&mut flags),
        )
    };
    if res.is_ok() && (flags.0 & LWA_ALPHA.0) != 0 {
        Some(alpha)
    } else {
        None
    }
}

fn map_win32_mutation_error(action: &'static str, source: WinError) -> Win32Error {
    if source.code() == ERROR_ACCESS_DENIED.to_hresult() {
        Win32Error::AccessDenied {
            action,
            detail: UIPI_ACCESS_DENIED_HINT.to_string(),
        }
    } else {
        Win32Error::WinApi {
            context: action,
            source,
        }
    }
}


#[cfg(test)]
#[path = "registry/tests.rs"]
mod tests;
