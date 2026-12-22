//! Real Windows desktop end-to-end test harness for LumaPane.
//!
//! Provides controlled Win32 target window harnesses and verification utilities
//! isolated under `.tmp/e2e/` with guaranteed process and window cleanup.

/// Returns the crate semantic version compiled into this binary.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harness_links_core_and_win32() {
        assert_eq!(crate_version(), lumapane_core::crate_version());
        assert_eq!(crate_version(), lumapane_win32::crate_version());
    }
}
