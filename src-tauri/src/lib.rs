//! DiskSage backend: scan, classify, and safely clean.

pub mod classifier;
pub mod cleaner;
mod commands;
pub mod dupes;
pub mod paths;
pub mod scanner;
pub mod session;

use std::sync::atomic::AtomicBool;

/// The weekly scheduled clean (`disksage.exe --auto-clean`): scans the
/// configured target, sends SAFE-tier junk to the Recycle Bin and writes a
/// cleanup log. No window. Honors the dry-run setting. Returns an exit code.
pub fn auto_clean() -> i32 {
    let settings = paths::Settings::load();
    let (rules, _) = classifier::CompiledRules::load(&paths::rules_path());
    let never = AtomicBool::new(false);

    let Some(scan) = scanner::run_scan(&settings.auto_clean_target, &never, &|_| {}) else {
        return 1;
    };
    let session = session::Session::new(scan, &rules, &settings.exclusions, paths::now_ms(), None);
    let plan = cleaner::engine::build_plan(
        "scheduled-safe-junk",
        session.safe_candidates(&[]),
        &settings.exclusions,
    );
    let mut report = cleaner::engine::execute(
        &plan,
        cleaner::engine::Mode::Recycle,
        settings.dry_run,
        &cleaner::engine::SystemRemover,
        &never,
        &|_, _, _| {},
    );
    match cleaner::log::write_report(&mut report) {
        Ok(_) => 0,
        Err(_) => 2,
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(commands::AppState::default())
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::list_drives,
            commands::reveal,
            commands::start_scan,
            commands::cancel_scan,
            commands::load_cached_scan,
            commands::get_overview,
            commands::get_children,
            commands::get_scan_issues,
            commands::query_files,
            commands::explain,
            commands::get_settings,
            commands::save_settings,
            commands::add_exclusion,
            commands::reload_rules,
            commands::open_rules_file,
            commands::plan_safe_cleanup,
            commands::preview_cleanup,
            commands::execute_cleanup,
            commands::cancel_cleanup,
            commands::list_cleanups,
            commands::undo_last_cleanup,
            commands::recycle_bin_info,
            commands::empty_recycle_bin,
            commands::find_duplicates,
            commands::cancel_duplicates,
            commands::restart_as_admin,
            commands::dism_analyze,
            commands::dism_cleanup,
            commands::windows_old_info,
            commands::open_disk_cleanup,
            commands::get_schedule,
            commands::set_schedule,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
