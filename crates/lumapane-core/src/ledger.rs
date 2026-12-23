//! Pure geometry types and crash-safe window state recovery ledger persistence.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::CoreResult;
use crate::store::{atomic_write_json, DataPaths};

/// Current schema version for `recovery_ledger.json`.
pub const LEDGER_SCHEMA_VERSION: u32 = 1;

/// Screen-space integer rectangle using standard Win32 half-open `[left, right) x [top, bottom)` semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RectI32 {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectI32 {
    /// Constructs a new screen-space rectangle.
    #[must_use]
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Returns the non-negative width of the rectangle.
    #[must_use]
    pub const fn width(&self) -> i32 {
        let diff = self.right.saturating_sub(self.left);
        if diff > 0 {
            diff
        } else {
            0
        }
    }

    /// Returns the non-negative height of the rectangle.
    #[must_use]
    pub const fn height(&self) -> i32 {
        let diff = self.bottom.saturating_sub(self.top);
        if diff > 0 {
            diff
        } else {
            0
        }
    }

    /// Returns the non-negative area in pixels using 64-bit arithmetic to avoid overflow.
    #[must_use]
    pub fn area(&self) -> i64 {
        i64::from(self.width()) * i64::from(self.height())
    }

    /// Returns `true` if `(x, y)` lies within `[left, right) x [top, bottom)`.
    #[must_use]
    pub const fn contains_point(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    /// Computes the overlapping rectangle with `other`, returning `None` when empty or touching only at an edge.
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Option<Self> {
        let left = self.left.max(other.left);
        let top = self.top.max(other.top);
        let right = self.right.min(other.right);
        let bottom = self.bottom.min(other.bottom);

        if left < right && top < bottom {
            Some(Self {
                left,
                top,
                right,
                bottom,
            })
        } else {
            None
        }
    }
}

/// Immutable baseline snapshot captured before LumaPane first modifies an external window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OriginalWindowSnapshot {
    pub hwnd: i64,
    pub pid: u32,
    pub exe_name: String,
    pub had_topmost: bool,
    pub had_layered: bool,
    pub had_transparent: bool,
    #[serde(default)]
    pub had_toolwindow: Option<bool>,
    #[serde(default)]
    pub had_appwindow: Option<bool>,
    pub initial_alpha: u8,
    #[serde(default)]
    pub saved_rect: Option<RectI32>,
    #[serde(default)]
    pub taskbar_removed: bool,
}

/// Crash-recovery ledger tracking original properties of all externally modified windows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RecoveryLedger {
    pub schema_version: u32,
    pub updated_at_epoch_ms: u64,
    pub entries: Vec<OriginalWindowSnapshot>,
}

impl Default for RecoveryLedger {
    fn default() -> Self {
        Self {
            schema_version: LEDGER_SCHEMA_VERSION,
            updated_at_epoch_ms: 0,
            entries: Vec::new(),
        }
    }
}

impl RecoveryLedger {
    /// Idempotently records a window's original baseline state on first modification.
    ///
    /// If an entry for `snapshot.hwnd` already exists, the original baseline fields are strictly
    /// preserved and this method returns `false`.
    pub fn record_first_touch(&mut self, snapshot: OriginalWindowSnapshot) -> bool {
        if self.entries.iter().any(|entry| entry.hwnd == snapshot.hwnd) {
            return false;
        }
        self.entries.push(snapshot);
        self.touch_timestamp();
        true
    }

    /// Replaces an existing snapshot for `snapshot.hwnd` (for example after HWND recycling)
    /// or inserts it when absent.
    pub fn replace_hwnd(&mut self, snapshot: OriginalWindowSnapshot) {
        if let Some(existing) = self.entries.iter_mut().find(|entry| entry.hwnd == snapshot.hwnd) {
            *existing = snapshot;
        } else {
            self.entries.push(snapshot);
        }
        self.touch_timestamp();
    }

    /// Records the pre-PiP screen rectangle (if unset) and upgrades `taskbar_removed` when requested.
    pub fn record_pip_placement_if_unset(
        &mut self,
        hwnd: i64,
        rect: RectI32,
        taskbar_removed: bool,
    ) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.hwnd == hwnd) else {
            return false;
        };

        let mut changed = false;
        if entry.saved_rect.is_none() {
            entry.saved_rect = Some(rect);
            changed = true;
        }
        if taskbar_removed && !entry.taskbar_removed {
            entry.taskbar_removed = true;
            changed = true;
        }

        if changed {
            self.touch_timestamp();
        }
        changed
    }

    /// Sets exact PiP placement and taskbar removal flags for `hwnd` (used for WAL rollback or reconciliation).
    pub fn set_pip_placement(
        &mut self,
        hwnd: i64,
        saved_rect: Option<RectI32>,
        taskbar_removed: bool,
    ) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.hwnd == hwnd) else {
            return false;
        };

        if entry.saved_rect == saved_rect && entry.taskbar_removed == taskbar_removed {
            return false;
        }

        entry.saved_rect = saved_rect;
        entry.taskbar_removed = taskbar_removed;
        self.touch_timestamp();
        true
    }

    /// Clears saved PiP placement and taskbar removal flags for `hwnd` once restored.
    pub fn clear_pip_placement(&mut self, hwnd: i64) -> bool {
        self.set_pip_placement(hwnd, None, false)
    }

    /// Replaces the full entry list (for example retaining only unrecovered live entries) and refreshes the timestamp.
    pub fn replace_entries(&mut self, entries: Vec<OriginalWindowSnapshot>) {
        self.entries = entries;
        self.touch_timestamp();
    }

    /// Removes and returns the snapshot entry for `hwnd`, if present.
    pub fn remove_hwnd(&mut self, hwnd: i64) -> Option<OriginalWindowSnapshot> {
        let idx = self.entries.iter().position(|entry| entry.hwnd == hwnd)?;
        let removed = self.entries.remove(idx);
        self.touch_timestamp();
        Some(removed)
    }

    /// Looks up the stored original snapshot for `hwnd`.
    #[must_use]
    pub fn get_hwnd(&self, hwnd: i64) -> Option<&OriginalWindowSnapshot> {
        self.entries.iter().find(|entry| entry.hwnd == hwnd)
    }

    /// Removes all entries from the ledger and refreshes the timestamp.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.touch_timestamp();
    }

    /// Returns `true` if no window entries are tracked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the number of tracked window entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    fn touch_timestamp(&mut self) {
        self.updated_at_epoch_ms = current_epoch_ms();
    }
}

/// Atomic disk store for `recovery_ledger.json` with corrupt-file backup recovery.
#[derive(Debug, Clone)]
pub struct RecoveryLedgerStore {
    ledger_path: PathBuf,
}

impl RecoveryLedgerStore {
    /// Creates a ledger store targeting the given file path.
    #[must_use]
    pub fn new(ledger_path: impl Into<PathBuf>) -> Self {
        Self {
            ledger_path: ledger_path.into(),
        }
    }

    /// Creates a ledger store from resolved [`DataPaths`].
    #[must_use]
    pub fn from_data_paths(paths: &DataPaths) -> Self {
        Self::new(paths.ledger_file.clone())
    }

    /// Returns the managed ledger file path.
    #[must_use]
    pub fn ledger_path(&self) -> &Path {
        &self.ledger_path
    }

    /// Atomically persists `ledger` to disk.
    pub fn save(&self, ledger: &RecoveryLedger) -> CoreResult<()> {
        atomic_write_json(&self.ledger_path, ledger)
    }

    /// Loads `recovery_ledger.json`, returning an empty ledger when missing or corrupt.
    ///
    /// Corrupt files are preserved via rename to `recovery_ledger.corrupt.<epoch_ms>.json`.
    pub fn load_or_empty(&self) -> CoreResult<RecoveryLedger> {
        if !self.ledger_path.exists() {
            return Ok(RecoveryLedger::default());
        }

        let raw = fs::read_to_string(&self.ledger_path)?;
        match serde_json::from_str::<RecoveryLedger>(&raw) {
            Ok(mut ledger) => {
                if ledger.schema_version == 0 {
                    ledger.schema_version = LEDGER_SCHEMA_VERSION;
                }
                Ok(ledger)
            }
            Err(_) => {
                let backup_path = next_corrupt_ledger_backup_path(&self.ledger_path);
                fs::rename(&self.ledger_path, &backup_path)?;
                Ok(RecoveryLedger::default())
            }
        }
    }

    /// Atomically resets the on-disk ledger to an empty entry list.
    pub fn clear_on_disk(&self) -> CoreResult<()> {
        let mut empty = RecoveryLedger::default();
        empty.clear();
        self.save(&empty)
    }
}

fn current_epoch_ms() -> u64 {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    u64::try_from(millis).unwrap_or(u64::MAX)
}

fn next_corrupt_ledger_backup_path(ledger_path: &Path) -> PathBuf {
    let parent = ledger_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let epoch_ms = current_epoch_ms();

    let primary = parent.join(format!("recovery_ledger.corrupt.{epoch_ms}.json"));
    if !primary.exists() {
        return primary;
    }

    for suffix in 1_u32..=1000 {
        let candidate = parent.join(format!("recovery_ledger.corrupt.{epoch_ms}.{suffix}.json"));
        if !candidate.exists() {
            return candidate;
        }
    }
    primary
}
