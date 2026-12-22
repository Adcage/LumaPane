//! LumaPane Tauri v2 host library.
//!
//! Coordinates the native Rust core crates and manages the on-demand settings
//! WebView2 window lifecycle without keeping any WebView2 resident at startup.

pub mod logging;

/// Starts the LumaPane host application runtime.
///
/// # Panics
///
/// Panics if the Tauri application builder fails to initialize its runtime.
pub fn run() {
    let _core_ver = lumapane_core::crate_version();
    let _win32_ver = lumapane_win32::crate_version();
    let _overlay_ver = lumapane_overlay::crate_version();

    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running LumaPane application");
}

#[cfg(test)]
mod tests {
    #[test]
    fn host_links_all_workspace_crates() {
        assert_eq!(lumapane_core::crate_version(), "0.1.0");
        assert_eq!(lumapane_win32::crate_version(), "0.1.0");
        assert_eq!(lumapane_overlay::crate_version(), "0.1.0");
    }
}
