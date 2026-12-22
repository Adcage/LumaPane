//! Pure, platform-independent domain models and logic for LumaPane.
//!
//! This crate intentionally has zero dependency on Win32, Tauri, Wry, or Tao so
//! configuration schemas, hotkey parsing, and application rule matching remain
//! fast and deterministically testable in memory.

/// Returns the crate semantic version compiled into this binary.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_version_is_non_empty() {
        assert!(!crate_version().is_empty());
        assert_eq!(crate_version(), "0.1.0");
    }
}
