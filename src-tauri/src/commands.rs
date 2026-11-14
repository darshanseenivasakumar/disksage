//! Tauri commands: the only functions the web UI can call.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

use crate::classifier::{Category, CompiledRules};
use crate::cleaner::engine::{self, Candidate, Mode, Plan, Report, SystemRemover};
use crate::cleaner::log::{self, RecycleBinInfo, ReportSummary, UndoReport};
use crate::cleaner::{admin, guard};
use crate::dupes::{self, DupeGroup};
use crate::paths::{self, Settings};
use crate::scanner::walk::DeniedEntry;
use crate::scanner::winfs::{self, DriveInfo};
use crate::scanner::{self, cache, ScanEvent, ScanSummary};
use crate::session::{Explanation, FileQuery, NodeRow, Overview, QueryResult, Session};

pub struct Inner {
    session: Mutex<Option<Arc<Session>>>,
    rules: RwLock<Arc<CompiledRules>>,
    rules_error: Mutex<Option<String>>,
    settings: Mutex<Settings>,
    plans: Mutex<HashMap<String, Arc<Plan>>>,
    scan_running: AtomicBool,
    scan_cancel: AtomicBool,
    clean_cancel: AtomicBool,
    dupes_cancel: AtomicBool,
}

#[derive(Clone)]
pub struct AppState(Arc<Inner>);

impl Default for AppState {
    fn default() -> Self {
        let (rules, rules_error) = CompiledRules::load(&paths::rules_path());
        Self(Arc::new(Inner {
            session: Mutex::new(None),
            rules: RwLock::new(Arc::new(rules)),
            rules_error: Mutex::new(rules_error),
            settings: Mutex::new(Settings::load()),
            plans: Mutex::new(HashMap::new()),
            scan_running: AtomicBool::new(false),
            scan_cancel: AtomicBool::new(false),
            clean_cancel: AtomicBool::new(false),
            dupes_cancel: AtomicBool::new(false),
        }))
    }
}

impl Inner {
    fn session(&self) -> Result<Arc<Session>, String> {
        self.session
            .lock()
            .map_err(|_| "scan state is unavailable".to_string())?
            .clone()
            .ok_or_else(|| "Scan a drive or folder first.".to_string())
    }

    fn rules(&self) -> Arc<CompiledRules> {
        self.rules
            .read()
            .map(|rules| Arc::clone(&rules))
            .unwrap_or_else(|poisoned| Arc::clone(&poisoned.into_inner()))
    }

    fn settings(&self) -> Settings {
        self.settings.lock().map(|settings| settings.clone()).unwrap_or_default()
    }

    fn reclassify(&self) {
        if let Ok(session) = self.session() {
            session.reclassify(&self.rules(), &self.settings().exclusions, paths::now_ms());
        }
    }

    fn remember(&self, plan: Plan) -> Plan {
        if let Ok(mut plans) = self.plans.lock() {
            // Only the most recent previews stay valid.
            if plans.len() >= 8 {
                plans.clear();
            }
            plans.insert(plan.id.clone(), Arc::new(plan.clone()));
        }
        plan
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| format!("Background task failed: {error}"))
}

// ---------------------------------------------------------------- general

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    version: String,
    elevated: bool,
    data_dir: String,
    rules_path: String,
    logs_dir: String,
    rules_error: Option<String>,
    has_scan: bool,
    /// Developer aid: page to open first, from the DISKSAGE_PAGE variable.
    start_page: Option<String>,
}

#[tauri::command]
pub fn app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        elevated: admin::is_elevated(),
        data_dir: paths::data_dir().to_string_lossy().into_owned(),
        rules_path: paths::rules_path().to_string_lossy().into_owned(),
        logs_dir: paths::logs_dir().to_string_lossy().into_owned(),
        rules_error: state.0.rules_error.lock().ok().and_then(|error| error.clone()),
        has_scan: state.0.session().is_ok(),
        start_page: std::env::var("DISKSAGE_PAGE").ok(),
    }
}

#[tauri::command]
pub fn list_drives() -> Vec<DriveInfo> {
    winfs::list_drives()
}

#[tauri::command]
pub fn reveal(path: String) -> Result<(), String> {
    admin::reveal_in_explorer(&path)
}

// ------------------------------------------------------------------- scan

/// Scans `path`, streaming progress over `on_event`. Resolves when the scan
/// has finished (and been classified), failed, or been cancelled.
#[tauri::command]
pub async fn start_scan(
    path: String,
    on_event: Channel<ScanEvent>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let inner = Arc::clone(&state.0);
    if inner.scan_running.swap(true, Ordering::SeqCst) {
        return Err("A scan is already running".to_string());
    }
    inner.scan_cancel.store(false, Ordering::SeqCst);

    let worker = Arc::clone(&inner);
    let joined = blocking(move || {
        let finished = scanner::run_scan(&path, &worker.scan_cancel, &|event| {
            // The window may have closed mid-scan; nothing to do about it.
            let _ = on_event.send(event);
        });
        if let Some(finished) = finished {
            let session = Arc::new(Session::new(
                finished,
                &worker.rules(),
                &worker.settings().exclusions,
                paths::now_ms(),
                None,
            ));
            if let Ok(mut slot) = worker.session.lock() {
                *slot = Some(Arc::clone(&session));
            }
            // Save the snapshot in the background; the UI does not wait for it.
            std::thread::spawn(move || {
                let _ = cache::save(
                    &paths::cache_path(),
                    &session.tree,
                    &session.summary,
                    &session.denied,
                    &session.skipped_links,
                );
            });
        }
    })
    .await;
    inner.scan_running.store(false, Ordering::SeqCst);
    joined
}

#[tauri::command]
pub fn cancel_scan(state: State<'_, AppState>) {
    state.0.scan_cancel.store(true, Ordering::SeqCst);
}

/// Loads the last scan from the SQLite cache, if there is one.
#[tauri::command]
pub async fn load_cached_scan(state: State<'_, AppState>) -> Result<Option<ScanSummary>, String> {
    let inner = Arc::clone(&state.0);
    if let Ok(session) = inner.session() {
        return Ok(Some(session.summary.clone()));
    }
    blocking(move || {
        let (scan, saved_ms) = cache::load(&paths::cache_path())?;
        let session = Arc::new(Session::new(
            scan,
            &inner.rules(),
            &inner.settings().exclusions,
            paths::now_ms(),
            Some(saved_ms),
        ));
        let summary = session.summary.clone();
        let mut slot = inner.session.lock().ok()?;
        if slot.is_none() {
            *slot = Some(session);
        }
        Some(summary)
    })
    .await
}

#[tauri::command]
pub fn get_overview(state: State<'_, AppState>) -> Result<Overview, String> {
    Ok(state.0.session()?.overview())
}

#[tauri::command]
pub fn get_children(id: u32, state: State<'_, AppState>) -> Result<Vec<NodeRow>, String> {
    state
        .0
        .session()?
        .child_rows(id)
        .ok_or_else(|| format!("Unknown node {id}"))
}

/// Folders the scan could not read, and links it refused to follow.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanIssues {
    denied: Vec<DeniedEntry>,
    skipped_links: Vec<String>,
}

#[tauri::command]
pub fn get_scan_issues(state: State<'_, AppState>) -> Result<ScanIssues, String> {
    let session = state.0.session()?;
    Ok(ScanIssues {
        denied: session.denied.clone(),
        skipped_links: session.skipped_links.clone(),
    })
}

#[tauri::command]
pub async fn query_files(query: FileQuery, state: State<'_, AppState>) -> Result<QueryResult, String> {
    let session = state.0.session()?;
    blocking(move || session.query(&query, paths::now_ms())).await
}

#[tauri::command]
pub async fn explain(id: u32, state: State<'_, AppState>) -> Result<Explanation, String> {
    let session = state.0.session()?;
    blocking(move || session.explain(id))
        .await?
        .ok_or_else(|| "This row is a summary, not a real file or folder.".to_string())
}

// --------------------------------------------------------------- settings

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.0.settings()
}

#[tauri::command]
pub async fn save_settings(settings: Settings, state: State<'_, AppState>) -> Result<Settings, String> {
    let inner = Arc::clone(&state.0);
    blocking(move || {
        settings.save()?;
        let exclusions_changed = inner.settings().exclusions != settings.exclusions;
        if let Ok(mut slot) = inner.settings.lock() {
            *slot = settings.clone();
        }
        if exclusions_changed {
            inner.reclassify();
        }
        Ok(settings)
    })
    .await?
}

/// "Exclude forever": the path is never offered for cleanup again.
#[tauri::command]
pub async fn add_exclusion(path: String, state: State<'_, AppState>) -> Result<Settings, String> {
    let normalized = guard::normalize(&path).map_err(|refusal| refusal.to_string())?;
    let mut settings = state.0.settings();
    if !settings.exclusions.iter().any(|existing| existing.eq_ignore_ascii_case(&normalized)) {
        settings.exclusions.push(normalized);
    }
    save_settings(settings, state).await
}

/// Re-reads rules.json and re-classifies the current scan. Returns the
/// parse error if the file is broken (built-in rules are used then).
#[tauri::command]
pub async fn reload_rules(state: State<'_, AppState>) -> Result<Option<String>, String> {
    let inner = Arc::clone(&state.0);
    blocking(move || {
        let (rules, error) = CompiledRules::load(&paths::rules_path());
        if let Ok(mut slot) = inner.rules.write() {
            *slot = Arc::new(rules);
        }
        if let Ok(mut slot) = inner.rules_error.lock() {
            *slot = error.clone();
        }
        inner.reclassify();
        error
    })
    .await
}

#[tauri::command]
pub fn open_rules_file() -> Result<(), String> {
    let path = paths::rules_path();
    if !path.exists() {
        std::fs::write(&path, crate::classifier::rules::DEFAULT_RULES).map_err(|error| error.to_string())?;
    }
    std::process::Command::new("notepad.exe")
        .arg(&path)
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

// ---------------------------------------------------------------- cleanup

/// Preview for "Clean Safe Junk". Nothing is deleted here.
#[tauri::command]
pub async fn plan_safe_cleanup(
    categories: Vec<Category>,
    state: State<'_, AppState>,
) -> Result<Plan, String> {
    let inner = Arc::clone(&state.0);
    let session = inner.session()?;
    blocking(move || {
        let candidates = session.safe_candidates(&categories);
        let plan = engine::build_plan("safe-junk", candidates, &inner.settings().exclusions);
        inner.remember(plan)
    })
    .await
}

/// Preview for a manual delete: scan items by id, or plain paths (used by
/// the duplicate finder). Nothing is deleted here.
#[tauri::command]
pub async fn preview_cleanup(
    ids: Vec<u32>,
    paths: Vec<String>,
    source: String,
    state: State<'_, AppState>,
) -> Result<Plan, String> {
    let inner = Arc::clone(&state.0);
    let session = inner.session().ok();
    blocking(move || {
        let mut candidates: Vec<Candidate> = ids
            .iter()
            .filter_map(|&id| session.as_ref()?.candidate(id))
            .collect();
        for path in paths {
            let as_path = std::path::Path::new(&path);
            let is_dir = as_path.is_dir();
            let size = if is_dir {
                engine::folder_size(as_path)
            } else {
                std::fs::metadata(as_path).map(|metadata| metadata.len()).unwrap_or(0)
            };
            candidates.push(Candidate {
                path,
                size,
                files: 1,
                is_dir,
                category: source.clone(),
                reason: String::new(),
            });
        }
        let plan = engine::build_plan(&source, candidates, &inner.settings().exclusions);
        inner.remember(plan)
    })
    .await
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanProgress {
    done: u64,
    total: u64,
    current_path: String,
}

/// Executes a plan that was previewed first. There is no way to delete
/// through this API without a stored preview, and permanent deletes
/// additionally need the typed confirmation.
#[tauri::command]
pub async fn execute_cleanup(
    plan_id: String,
    mode: Mode,
    confirmation: String,
    on_event: Channel<CleanProgress>,
    state: State<'_, AppState>,
) -> Result<Report, String> {
    let inner = Arc::clone(&state.0);
    engine::authorize(mode, &confirmation)?;
    let plan = inner
        .plans
        .lock()
        .map_err(|_| "plan state is unavailable".to_string())?
        .remove(&plan_id)
        .ok_or("This preview has expired. Preview the cleanup again before confirming.")?;
    inner.clean_cancel.store(false, Ordering::SeqCst);

    blocking(move || {
        let dry_run = inner.settings().dry_run;
        let mut report = engine::execute(
            &plan,
            mode,
            dry_run,
            &SystemRemover,
            &inner.clean_cancel,
            &|done, total, current| {
                let _ = on_event.send(CleanProgress {
                    done,
                    total,
                    current_path: current.to_string(),
                });
            },
        );
        log::write_report(&mut report)?;
        Ok(report)
    })
    .await?
}

#[tauri::command]
pub fn cancel_cleanup(state: State<'_, AppState>) {
    state.0.clean_cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub async fn list_cleanups() -> Result<Vec<ReportSummary>, String> {
    blocking(log::summaries).await
}

#[tauri::command]
pub async fn undo_last_cleanup() -> Result<UndoReport, String> {
    blocking(log::undo_last).await?
}

#[tauri::command]
pub fn recycle_bin_info() -> RecycleBinInfo {
    log::recycle_bin_info()
}

#[tauri::command]
pub async fn empty_recycle_bin(
    confirmation: String,
    state: State<'_, AppState>,
) -> Result<RecycleBinInfo, String> {
    let dry_run = state.0.settings().dry_run;
    blocking(move || log::empty_recycle_bin(&confirmation, dry_run)).await?
}

// ------------------------------------------------------------- duplicates

#[tauri::command]
pub async fn find_duplicates(
    on_event: Channel<dupes::Progress>,
    state: State<'_, AppState>,
) -> Result<Vec<DupeGroup>, String> {
    let inner = Arc::clone(&state.0);
    let session = inner.session()?;
    inner.dupes_cancel.store(false, Ordering::SeqCst);
    blocking(move || {
        let min_size = inner.settings().min_duplicate_mb.max(1) * 1024 * 1024;
        let inputs = session.duplicate_inputs(min_size);
        dupes::find(inputs, &inner.dupes_cancel, &|progress| {
            let _ = on_event.send(progress);
        })
    })
    .await
}

#[tauri::command]
pub fn cancel_duplicates(state: State<'_, AppState>) {
    state.0.dupes_cancel.store(true, Ordering::SeqCst);
}

// ------------------------------------------------------------------ admin

#[tauri::command]
pub fn restart_as_admin(app: AppHandle) -> Result<(), String> {
    admin::restart_as_admin()?;
    app.exit(0);
    Ok(())
}

/// Reports how much DISM component cleanup could reclaim. Changes nothing.
#[tauri::command]
pub async fn dism_analyze(on_line: Channel<String>) -> Result<i32, String> {
    blocking(move || {
        admin::run_dism(&admin::DISM_ANALYZE, &|line| {
            let _ = on_line.send(line.to_string());
        })
    })
    .await?
}

/// `DISM /Online /Cleanup-Image /StartComponentCleanup`. WinSxS is never
/// touched by DiskSage directly; Windows' own servicing tool does the work.
#[tauri::command]
pub async fn dism_cleanup(on_line: Channel<String>, state: State<'_, AppState>) -> Result<i32, String> {
    if state.0.settings().dry_run {
        return Err("Dry-run mode is on: component cleanup was not started.".into());
    }
    blocking(move || {
        admin::run_dism(&admin::DISM_CLEANUP, &|line| {
            let _ = on_line.send(line.to_string());
        })
    })
    .await?
}

#[tauri::command]
pub fn windows_old_info() -> admin::WindowsOldInfo {
    admin::windows_old()
}

#[tauri::command]
pub fn open_disk_cleanup() -> Result<(), String> {
    admin::open_disk_cleanup()
}

#[tauri::command]
pub async fn get_schedule() -> Result<bool, String> {
    blocking(admin::schedule_enabled).await
}

#[tauri::command]
pub async fn set_schedule(enabled: bool) -> Result<bool, String> {
    blocking(move || admin::set_schedule(enabled).map(|()| admin::schedule_enabled())).await?
}
