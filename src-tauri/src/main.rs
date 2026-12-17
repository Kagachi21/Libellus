// Hide the console window in release builds; keep it in debug for panics.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    libellus_lib::run();
}
