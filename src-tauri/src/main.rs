//! Binary entry point delegating immediately to [`lumapane_lib::run`].
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    lumapane_lib::run();
}
