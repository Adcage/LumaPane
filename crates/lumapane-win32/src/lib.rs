//! Native Windows Win32 kernel and system integration layer for LumaPane.
//!
//! Owns the dedicated Win32 message pump, `SetWinEventHook` subscription, DWM
//! window inspection, authoritative `WindowStateRegistry`, and crash recovery
//! ledger without depending on Tauri or WebView2.

/// Returns the crate semantic version compiled into this binary.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Returns the linked `lumapane-core` crate version.
#[must_use]
pub fn core_version() -> &'static str {
    lumapane_core::crate_version()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_match_workspace() {
        assert_eq!(crate_version(), core_version());
    }
}
