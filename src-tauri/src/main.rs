// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Hold single-instance mutex for process lifetime (matches Inno Setup AppMutex).
    #[cfg(windows)]
    let _instance_guard = match titan_lib::window_win::acquire_single_instance() {
        Some(g) => g,
        None => return,
    };

    titan_lib::run()
}
