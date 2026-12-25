
use lumapane_core::{
    HwndId, OriginalWindowSnapshot,
};
use tracing::{debug, info, warn};

use crate::error::Win32Result;
use crate::window::WindowProcessInfo;

use super::MODULE_NAME;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReconcileOutcome {
    Recovered,
    DiscardedStale,
    RetainForRetry,
}

pub(super) fn reconcile_snapshot_with<FValid, FProc, FPid, FRestore>(
    snap: &OriginalWindowSnapshot,
    mut is_valid_fn: FValid,
    mut proc_info_fn: FProc,
    mut pid_fn: FPid,
    mut restore_fn: FRestore,
) -> ReconcileOutcome
where
    FValid: FnMut(HwndId) -> bool,
    FProc: FnMut(HwndId) -> Option<WindowProcessInfo>,
    FPid: FnMut(HwndId) -> Option<u32>,
    FRestore: FnMut(HwndId, &OriginalWindowSnapshot) -> Win32Result<()>,
{
    let hwnd = HwndId::from_i64(snap.hwnd);
    if !is_valid_fn(hwnd) {
        debug!(
            module = MODULE_NAME,
            action = "reconcile_skip_dead_hwnd",
            hwnd = snap.hwnd,
            "Skipped stale HWND from crash ledger (window no longer exists)"
        );
        return ReconcileOutcome::DiscardedStale;
    }

    let Some(live) = proc_info_fn(hwnd) else {
        if !is_valid_fn(hwnd) {
            return ReconcileOutcome::DiscardedStale;
        }
        if let Some(live_pid) = pid_fn(hwnd) {
            if live_pid != snap.pid {
                info!(
                    module = MODULE_NAME,
                    action = "reconcile_skip_recycled_pid",
                    hwnd = snap.hwnd,
                    expected_pid = snap.pid,
                    actual_pid = live_pid,
                    "Skipped recycled HWND whose owning PID changed while process image was unreadable"
                );
                return ReconcileOutcome::DiscardedStale;
            }
        }
        warn!(
            module = MODULE_NAME,
            action = "reconcile_retain_unresolvable_proc",
            hwnd = snap.hwnd,
            expected_pid = snap.pid,
            exe_name = %snap.exe_name,
            "Retaining live HWND in recovery ledger because process metadata could not be resolved"
        );
        return ReconcileOutcome::RetainForRetry;
    };

    if live.pid != snap.pid || !live.exe_name.eq_ignore_ascii_case(&snap.exe_name) {
        info!(
            module = MODULE_NAME,
            action = "reconcile_skip_recycled_hwnd",
            hwnd = snap.hwnd,
            expected_pid = snap.pid,
            actual_pid = live.pid,
            expected_exe = %snap.exe_name,
            actual_exe = %live.exe_name,
            "Skipped recycled HWND whose owning PID or executable changed"
        );
        return ReconcileOutcome::DiscardedStale;
    }

    match restore_fn(hwnd, snap) {
        Ok(()) => {
            info!(
                module = MODULE_NAME,
                action = "reconcile_recovered_window",
                hwnd = snap.hwnd,
                pid = snap.pid,
                exe_name = %snap.exe_name,
                "Recovered external window from pre-crash ledger snapshot"
            );
            ReconcileOutcome::Recovered
        }
        Err(err) => {
            if !is_valid_window_checked(hwnd, &mut is_valid_fn) {
                debug!(
                    module = MODULE_NAME,
                    action = "reconcile_discard_died_during_restore",
                    hwnd = snap.hwnd,
                    error = %err,
                    "Window closed while attempting crash-ledger recovery; discarding entry"
                );
                return ReconcileOutcome::DiscardedStale;
            }
            warn!(
                module = MODULE_NAME,
                action = "reconcile_retain_restore_failed",
                hwnd = snap.hwnd,
                pid = snap.pid,
                exe_name = %snap.exe_name,
                error = %err,
                "Retaining live window in recovery ledger after restore failure"
            );
            ReconcileOutcome::RetainForRetry
        }
    }
}

pub(super) fn is_valid_window_checked<FValid: FnMut(HwndId) -> bool>(
    hwnd: HwndId,
    is_valid_fn: &mut FValid,
) -> bool {
    is_valid_fn(hwnd)
}

