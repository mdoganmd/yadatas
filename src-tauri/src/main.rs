// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Yardımcı kipi Tauri'yi, WebView2'yi ve tek kopya eklentisini hiç başlatmaz.
    if std::env::args_os().nth(1).is_some_and(|a| a == "--office-helper") {
        std::process::exit(app_lib::office_helper_main());
    }
    app_lib::mark_start();
    app_lib::run()
}
