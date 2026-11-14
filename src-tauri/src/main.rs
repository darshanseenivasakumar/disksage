// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // The weekly scheduled task starts the program with this flag: clean
    // SAFE-tier junk without opening a window, then exit.
    if std::env::args().any(|argument| argument == "--auto-clean") {
        std::process::exit(disksage_lib::auto_clean());
    }
    disksage_lib::run()
}
