//! Native Direct2D and Direct3D11/DirectComposition overlay subsystem for LumaPane.
//!
//! Manages non-activating desktop overlays (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`)
//! including pinned borders, floating toolbars, anchors, and visual filter surfaces.

/// Returns the crate semantic version compiled into this binary.
#[must_use]
pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Returns the linked `lumapane-win32` crate version.
#[must_use]
pub fn win32_version() -> &'static str {
    lumapane_win32::crate_version()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_match_workspace() {
        assert_eq!(crate_version(), win32_version());
        assert_eq!(crate_version(), lumapane_core::crate_version());
    }
}
