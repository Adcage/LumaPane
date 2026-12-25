use std::collections::HashMap;

use lumapane_core::{
    HwndId, KernelStats, RecoveryLedger, RecoveryLedgerStore,
    WindowShaderEffects,
};

use crate::error::Win32Result;

use super::{ManagedWindowEntry, WindowStateRegistry};

impl WindowStateRegistry {
    /// Creates a disk-backed registry synchronized with `recovery_ledger.json`.
    pub fn new(ledger_store: RecoveryLedgerStore) -> Win32Result<Self> {
        let ledger = ledger_store.load_or_empty()?;
        Ok(Self {
            entries: HashMap::new(),
            ledger,
            ledger_store: Some(ledger_store),
        })
    }

    /// Creates an in-memory registry without disk persistence for isolated unit testing.
    #[must_use]
    pub fn with_in_memory_ledger() -> Self {
        Self {
            entries: HashMap::new(),
            ledger: RecoveryLedger::default(),
            ledger_store: None,
        }
    }

    /// Looks up the active managed entry for `hwnd`.
    #[must_use]
    pub fn entry(&self, hwnd: HwndId) -> Option<&ManagedWindowEntry> {
        self.entries.get(&hwnd)
    }

    /// Iterates over all currently managed window entries.
    pub fn entries(&self) -> impl Iterator<Item = &ManagedWindowEntry> {
        self.entries.values()
    }

    /// Returns the number of currently managed external windows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no external windows are currently managed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns an immutable reference to the in-memory recovery ledger snapshot.
    #[must_use]
    pub fn ledger(&self) -> &RecoveryLedger {
        &self.ledger
    }

    /// Aggregates live window counters for [`KernelStats`].
    #[must_use]
    pub fn stats(&self) -> KernelStats {
        let mut stats = KernelStats {
            managed_window_count: self.entries.len(),
            ..Default::default()
        };

        for entry in self.entries.values() {
            if entry.topmost_enabled {
                stats.topmost_window_count += 1;
            }
            if entry.opacity_enabled {
                stats.opaque_modified_count += 1;
            }
            if entry.click_through {
                stats.click_through_count += 1;
            }
            if entry.pip_hidden_active {
                stats.pip_window_count += 1;
            }
            if entry.manual_anchor {
                stats.anchor_count += 1;
            }
            if entry.shader_effects.is_any_active() || entry.acrylic_mode {
                stats.filter_overlay_count += 1;
            }
            if entry.spotlight_enabled {
                stats.spotlight_count += 1;
            }
        }

        if stats.spotlight_count > 0 {
            stats.spotlight_active = true;
        }

        stats
    }

    /// Returns the active [`WindowShaderEffects`] state for `hwnd`.
    #[must_use]
    pub fn shader_effects(&self, hwnd: HwndId) -> WindowShaderEffects {
        self.entries
            .get(&hwnd)
            .map_or_else(WindowShaderEffects::default, |e| e.shader_effects)
    }

    /// Returns whether True Acrylic mode is active on `hwnd`.
    #[must_use]
    pub fn is_acrylic_mode(&self, hwnd: HwndId) -> bool {
        self.entries.get(&hwnd).is_some_and(|e| e.acrylic_mode)
    }

    /// Returns whether per-window Focus Spotlight mode is active on `hwnd`.
    #[must_use]
    pub fn is_spotlight_enabled(&self, hwnd: HwndId) -> bool {
        self.entries.get(&hwnd).is_some_and(|e| e.spotlight_enabled)
    }

    /// Returns whether a manual desktop anchor is attached to `hwnd`.
    #[must_use]
    pub fn is_manual_anchor(&self, hwnd: HwndId) -> bool {
        self.entries.get(&hwnd).is_some_and(|e| e.manual_anchor)
    }

}
