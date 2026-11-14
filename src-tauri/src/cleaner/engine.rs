//! Preview and execution of deletes. The only code in DiskSage that removes
//! anything, and every removal is preceded by [`guard::check_deletable`].

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use super::guard::{self, Refusal};
use super::locks;
use crate::scanner::winfs;

/// What the user must type before a permanent delete runs.
pub const PERMANENT_CONFIRMATION: &str = "DELETE";
const RECYCLE_BATCH: usize = 100;
const MAX_OWNER_LOOKUPS: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Recycle,
    Permanent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemStatus {
    Ready,
    Protected,
    Locked,
    Link,
    Missing,
    Excluded,
}

/// Something proposed for deletion, before any checks.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub path: String,
    pub size: u64,
    pub files: u64,
    pub is_dir: bool,
    pub category: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanItem {
    pub path: String,
    pub size: u64,
    pub files: u64,
    pub is_dir: bool,
    pub category: String,
    pub reason: String,
    pub status: ItemStatus,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub id: String,
    pub source: String,
    pub created_ms: i64,
    pub items: Vec<PlanItem>,
    /// Bytes and files of the items that are `Ready`.
    pub ready_bytes: u64,
    pub ready_files: u64,
    pub ready_count: u64,
    pub blocked_count: u64,
}

/// Checks every candidate against the live file system and the guard.
pub fn build_plan(source: &str, candidates: Vec<Candidate>, exclusions: &[String]) -> Plan {
    let exclusions: Vec<String> = exclusions
        .iter()
        .map(|path| path.trim_end_matches('\\').to_lowercase())
        .collect();
    let mut owner_lookups = 0usize;
    let mut items = Vec::with_capacity(candidates.len());

    for candidate in candidates {
        let lower = candidate.path.to_lowercase();
        let excluded = exclusions.iter().any(|root| {
            lower == *root || (lower.starts_with(root.as_str()) && lower[root.len()..].starts_with('\\'))
        });

        let (status, detail, path) = if excluded {
            (ItemStatus::Excluded, "You excluded this from cleanup.".to_string(), candidate.path)
        } else {
            match guard::check_deletable(&candidate.path) {
                Err(Refusal::Protected(why)) => (ItemStatus::Protected, why.to_string(), candidate.path),
                Err(Refusal::Invalid(why)) => (ItemStatus::Protected, why, candidate.path),
                Err(Refusal::Link(why)) | Err(Refusal::ThroughLink(why)) => {
                    (ItemStatus::Link, why, candidate.path)
                }
                Err(Refusal::Missing) => (ItemStatus::Missing, "Already gone.".to_string(), candidate.path),
                Ok(normalized) => {
                    if !candidate.is_dir && locks::is_locked(Path::new(&normalized)) {
                        let mut detail = "In use by a running program.".to_string();
                        if owner_lookups < MAX_OWNER_LOOKUPS {
                            owner_lookups += 1;
                            let owners = locks::lock_owners(Path::new(&normalized));
                            if !owners.is_empty() {
                                detail = format!("In use by {}.", owners.join(", "));
                            }
                        }
                        (ItemStatus::Locked, detail, normalized)
                    } else {
                        (ItemStatus::Ready, String::new(), normalized)
                    }
                }
            }
        };

        items.push(PlanItem {
            path,
            size: candidate.size,
            files: candidate.files,
            is_dir: candidate.is_dir,
            category: candidate.category,
            reason: candidate.reason,
            status,
            detail,
        });
    }

    let ready = || items.iter().filter(|item| item.status == ItemStatus::Ready);
    Plan {
        id: format!("plan-{}-{}", crate::paths::now_ms(), items.len()),
        source: source.to_string(),
        created_ms: crate::paths::now_ms(),
        ready_bytes: ready().map(|item| item.size).sum(),
        ready_files: ready().map(|item| item.files).sum(),
        ready_count: ready().count() as u64,
        blocked_count: (items.len() - ready().count()) as u64,
        items,
    }
}

/// The low-level operations that actually remove things. A trait so tests
/// can substitute a recorder and prove nothing was touched.
pub trait Remover: Sync {
    fn recycle(&self, paths: &[PathBuf]) -> Result<(), String>;
    fn remove_file(&self, path: &Path) -> Result<(), String>;
    /// Removes an empty directory, or a junction/symlink itself (never its target).
    fn remove_dir(&self, path: &Path) -> Result<(), String>;
}

/// The real thing. Each method re-runs the guard on its own, so even a bug
/// in the planning code above cannot reach a protected path.
pub struct SystemRemover;

fn guard_or_link(path: &Path) -> Result<(), String> {
    match guard::check_deletable(&path.to_string_lossy()) {
        Ok(_) => Ok(()),
        // Removing a link *itself* is allowed; going through one never is,
        // and callers only pass links they found by listing a real folder.
        Err(Refusal::Link(_)) if guard::protected_reason(&path.to_string_lossy()).is_none() => Ok(()),
        Err(refusal) => Err(refusal.to_string()),
    }
}

impl Remover for SystemRemover {
    fn recycle(&self, paths: &[PathBuf]) -> Result<(), String> {
        for path in paths {
            guard::check_deletable(&path.to_string_lossy()).map_err(|refusal| refusal.to_string())?;
        }
        trash::delete_all(paths).map_err(|error| error.to_string())
    }

    fn remove_file(&self, path: &Path) -> Result<(), String> {
        guard_or_link(path)?;
        std::fs::remove_file(path).map_err(|error| error.to_string())
    }

    fn remove_dir(&self, path: &Path) -> Result<(), String> {
        guard_or_link(path)?;
        std::fs::remove_dir(path).map_err(|error| error.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Deleted,
    /// Dry run: would have been deleted.
    WouldDelete,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub path: String,
    pub size: u64,
    pub outcome: Outcome,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub plan_id: String,
    pub source: String,
    pub mode: Mode,
    pub dry_run: bool,
    pub started_ms: i64,
    pub finished_ms: i64,
    pub freed_bytes: u64,
    pub deleted_count: u64,
    pub skipped_count: u64,
    pub failed_count: u64,
    pub cancelled: bool,
    #[serde(default)]
    pub undone: bool,
    #[serde(default)]
    pub log_path: String,
    pub entries: Vec<LogEntry>,
}

/// The confirmation gate, enforced in Rust rather than only in the UI.
pub fn authorize(mode: Mode, confirmation: &str) -> Result<(), String> {
    match mode {
        Mode::Recycle => Ok(()),
        Mode::Permanent if confirmation == PERMANENT_CONFIRMATION => Ok(()),
        Mode::Permanent => Err(format!(
            "Permanent delete needs the word {PERMANENT_CONFIRMATION} typed exactly."
        )),
    }
}

struct Run<'a> {
    remover: &'a dyn Remover,
    mode: Mode,
    dry_run: bool,
    entries: Vec<LogEntry>,
    freed: u64,
    /// Bytes removed so far inside the folder currently being deleted.
    partial: u64,
}

impl Run<'_> {
    fn log(&mut self, path: &str, size: u64, outcome: Outcome, detail: impl Into<String>) {
        if matches!(outcome, Outcome::Deleted | Outcome::WouldDelete) {
            self.freed += size;
        }
        self.entries.push(LogEntry {
            path: path.to_string(),
            size,
            outcome,
            detail: detail.into(),
        });
    }

    fn describe_failure(path: &Path, error: &str) -> String {
        if path.is_file() && locks::is_locked(path) {
            let owners = locks::lock_owners(path);
            if owners.is_empty() {
                "In use by a running program.".to_string()
            } else {
                format!("In use by {}.", owners.join(", "))
            }
        } else {
            error.to_string()
        }
    }

    /// Deletes one path, re-checking it first. When a folder cannot go as a
    /// whole (usually one locked file inside), its children are tried one by
    /// one so everything that *can* be freed is.
    fn delete(&mut self, path: &str, size: u64, depth: usize) {
        let normalized = match guard::check_deletable(path) {
            Ok(normalized) => normalized,
            Err(Refusal::Missing) => return self.log(path, 0, Outcome::Skipped, "Already gone."),
            Err(refusal) => return self.log(path, 0, Outcome::Skipped, refusal.to_string()),
        };
        if self.dry_run {
            return self.log(&normalized, size, Outcome::WouldDelete, "Dry run: nothing was deleted.");
        }
        let as_path = PathBuf::from(&normalized);
        let is_dir = as_path.is_dir();

        let attempt = match self.mode {
            Mode::Recycle => self.remover.recycle(std::slice::from_ref(&as_path)),
            Mode::Permanent if is_dir => return self.remove_tree(&normalized, size, depth),
            Mode::Permanent => self.remover.remove_file(&as_path),
        };
        match attempt {
            Ok(()) if !as_path.exists() => self.log(&normalized, size, Outcome::Deleted, ""),
            Ok(()) => self.log(&normalized, 0, Outcome::Failed, "Still present after the delete call."),
            Err(error) if is_dir && depth < 64 => self.descend(&normalized, depth, &error),
            Err(error) => {
                let detail = Self::describe_failure(&as_path, &error);
                self.log(&normalized, 0, Outcome::Failed, detail);
            }
        }
    }

    fn descend(&mut self, dir: &str, depth: usize, error: &str) {
        match winfs::read_dir(Path::new(dir)) {
            Ok(children) => {
                for child in children {
                    let child_path = format!("{dir}\\{}", child.name);
                    if child.is_dir() && !winfs::should_descend(child.attributes, child.reparse_tag) {
                        self.log(&child_path, 0, Outcome::Skipped, "Link: left in place.");
                    } else {
                        // Folder sizes are unknown here; their files are counted as they go.
                        let size = if child.is_dir() { 0 } else { child.allocated };
                        self.delete_child(&child_path, size, child.is_dir(), depth + 1);
                    }
                }
            }
            Err(_) => self.log(dir, 0, Outcome::Failed, error),
        }
    }

    fn delete_child(&mut self, path: &str, size: u64, is_dir: bool, depth: usize) {
        if is_dir && self.mode == Mode::Recycle {
            // Try the folder as a whole first; its size is the sum of its files.
            let total = folder_size(Path::new(path));
            self.delete(path, total, depth);
        } else {
            self.delete(path, size, depth);
        }
    }

    /// Permanent delete of a folder, bottom-up, never entering a link.
    fn remove_tree(&mut self, dir: &str, size: u64, depth: usize) {
        self.partial = 0;
        if self.remove_tree_inner(Path::new(dir), depth) {
            self.log(dir, size, Outcome::Deleted, "");
        } else {
            // Some of it went: count what was freed, and say it is not all.
            self.freed += self.partial;
            self.entries.push(LogEntry {
                path: dir.to_string(),
                size: self.partial,
                outcome: Outcome::Failed,
                detail: "Partly deleted: some items inside could not be removed.".to_string(),
            });
        }
    }

    fn remove_tree_inner(&mut self, dir: &Path, depth: usize) -> bool {
        let dir_text = dir.to_string_lossy().into_owned();
        if depth > 256 {
            self.log(&dir_text, 0, Outcome::Failed, "Folder nesting is too deep.");
            return false;
        }
        let children = match winfs::read_dir(dir) {
            Ok(children) => children,
            Err(error) => {
                self.log(&dir_text, 0, Outcome::Failed, error.to_string());
                return false;
            }
        };
        let mut clean = true;
        for child in children {
            let child_path = dir.join(&child.name);
            let child_text = child_path.to_string_lossy().into_owned();
            let result = if child.is_dir() {
                if winfs::should_descend(child.attributes, child.reparse_tag) {
                    if self.remove_tree_inner(&child_path, depth + 1) {
                        continue;
                    }
                    clean = false;
                    continue;
                }
                // A junction or symlink: remove the link, never its target.
                self.remover.remove_dir(&child_path)
            } else {
                self.remover.remove_file(&child_path)
            };
            if result.is_ok() && !child.is_dir() {
                self.partial += child.allocated;
            }
            if let Err(error) = result {
                clean = false;
                let detail = Self::describe_failure(&child_path, &error);
                self.log(&child_text, 0, Outcome::Failed, detail);
            }
        }
        if !clean {
            return false;
        }
        match self.remover.remove_dir(dir) {
            Ok(()) => true,
            Err(error) => {
                self.log(&dir_text, 0, Outcome::Failed, error);
                false
            }
        }
    }
}

/// Size on disk of everything in a folder, not following links.
pub fn folder_size(dir: &Path) -> u64 {
    let Ok(children) = winfs::read_dir(dir) else {
        return 0;
    };
    children
        .iter()
        .map(|child| {
            if !child.is_dir() {
                child.allocated
            } else if winfs::should_descend(child.attributes, child.reparse_tag) {
                folder_size(&dir.join(&child.name))
            } else {
                0
            }
        })
        .sum()
}

/// Executes a previewed plan. Only `Ready` items are touched, and each one
/// is checked against the guard again at the moment of deletion.
pub fn execute(
    plan: &Plan,
    mode: Mode,
    dry_run: bool,
    remover: &dyn Remover,
    cancel: &AtomicBool,
    progress: &(dyn Fn(u64, u64, &str) + Sync),
) -> Report {
    let started_ms = crate::paths::now_ms();
    let mut run = Run {
        remover,
        mode,
        dry_run,
        entries: Vec::new(),
        freed: 0,
        partial: 0,
    };
    let ready: Vec<&PlanItem> = plan
        .items
        .iter()
        .filter(|item| item.status == ItemStatus::Ready)
        .collect();
    let total = ready.len() as u64;
    let mut done = 0u64;
    let mut cancelled = false;

    for item in plan.items.iter().filter(|item| item.status != ItemStatus::Ready) {
        run.log(&item.path, 0, Outcome::Skipped, item.detail.clone());
    }

    for batch in ready.chunks(RECYCLE_BATCH) {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        progress(done, total, &batch[0].path);

        // Fast path: hand a whole batch to the Recycle Bin in one call.
        let mut handled = false;
        if mode == Mode::Recycle && !dry_run && batch.len() > 1 {
            let checked: Vec<PathBuf> = batch
                .iter()
                .filter_map(|item| guard::check_deletable(&item.path).ok())
                .map(PathBuf::from)
                .collect();
            if checked.len() == batch.len() && remover.recycle(&checked).is_ok() {
                handled = true;
                for (item, path) in batch.iter().zip(&checked) {
                    if path.exists() {
                        run.delete(&item.path, item.size, 0);
                    } else {
                        run.log(&path.to_string_lossy(), item.size, Outcome::Deleted, "");
                    }
                }
            }
        }
        if !handled {
            for item in batch {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                run.delete(&item.path, item.size, 0);
            }
        }
        done += batch.len() as u64;
    }
    progress(done, total, "");

    let count = |wanted: &[Outcome]| {
        run.entries
            .iter()
            .filter(|entry| wanted.contains(&entry.outcome))
            .count() as u64
    };
    Report {
        plan_id: plan.id.clone(),
        source: plan.source.clone(),
        mode,
        dry_run,
        started_ms,
        finished_ms: crate::paths::now_ms(),
        freed_bytes: run.freed,
        deleted_count: count(&[Outcome::Deleted, Outcome::WouldDelete]),
        skipped_count: count(&[Outcome::Skipped]),
        failed_count: count(&[Outcome::Failed]),
        cancelled,
        undone: false,
        log_path: String::new(),
        entries: run.entries,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::Mutex;

    /// Records every call and deletes nothing.
    #[derive(Default)]
    struct Spy {
        calls: Mutex<Vec<String>>,
    }

    impl Remover for Spy {
        fn recycle(&self, paths: &[PathBuf]) -> Result<(), String> {
            let mut calls = self.calls.lock().unwrap();
            calls.extend(paths.iter().map(|path| format!("recycle {}", path.display())));
            Ok(())
        }
        fn remove_file(&self, path: &Path) -> Result<(), String> {
            self.calls.lock().unwrap().push(format!("remove_file {}", path.display()));
            Ok(())
        }
        fn remove_dir(&self, path: &Path) -> Result<(), String> {
            self.calls.lock().unwrap().push(format!("remove_dir {}", path.display()));
            Ok(())
        }
    }

    /// "Recycles" by moving into a private folder, so tests never touch the
    /// real Recycle Bin. Permanent operations use the real, guarded remover.
    struct FakeBin {
        bin: PathBuf,
    }

    impl Remover for FakeBin {
        fn recycle(&self, paths: &[PathBuf]) -> Result<(), String> {
            for path in paths {
                guard::check_deletable(&path.to_string_lossy()).map_err(|refusal| refusal.to_string())?;
                let target = self.bin.join(path.file_name().unwrap());
                fs::rename(path, target).map_err(|error| error.to_string())?;
            }
            Ok(())
        }
        fn remove_file(&self, path: &Path) -> Result<(), String> {
            SystemRemover.remove_file(path)
        }
        fn remove_dir(&self, path: &Path) -> Result<(), String> {
            SystemRemover.remove_dir(path)
        }
    }

    fn real_temp() -> (tempfile::TempDir, String) {
        let temp = tempfile::tempdir().unwrap();
        let real = fs::canonicalize(temp.path()).unwrap();
        let text = real.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        (temp, text)
    }

    fn candidate(path: &str, is_dir: bool) -> Candidate {
        Candidate {
            path: path.to_string(),
            size: 1000,
            files: 1,
            is_dir,
            category: "temp".into(),
            reason: "test".into(),
        }
    }

    fn run(plan: &Plan, mode: Mode, dry_run: bool, remover: &dyn Remover) -> Report {
        execute(plan, mode, dry_run, remover, &AtomicBool::new(false), &|_, _, _| {})
    }

    fn critical_paths() -> Vec<String> {
        let windows = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let profile = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\Users\\Default".into());
        vec![
            windows.clone(),
            format!("{windows}\\System32"),
            format!("{windows}\\System32\\kernel32.dll"),
            format!("{windows}\\System32\\config\\SYSTEM"),
            format!("{windows}\\WinSxS"),
            format!("{windows}\\explorer.exe"),
            "C:\\Program Files".into(),
            "C:\\Program Files (x86)".into(),
            "C:\\ProgramData\\Microsoft".into(),
            "C:\\pagefile.sys".into(),
            "C:\\hiberfil.sys".into(),
            "C:\\swapfile.sys".into(),
            "C:\\".into(),
            "C:\\Users".into(),
            profile.clone(),
            format!("{profile}\\NTUSER.DAT"),
            format!("{profile}\\Documents"),
            "c:/windows/system32/drivers".into(),
            "C:\\Users\\Public\\..\\..\\Windows".into(),
        ]
    }

    #[test]
    fn critical_paths_are_never_ready_in_a_plan() {
        let candidates = critical_paths().iter().map(|path| candidate(path, true)).collect();
        let plan = build_plan("test", candidates, &[]);
        for item in &plan.items {
            assert_eq!(item.status, ItemStatus::Protected, "{} must be Protected", item.path);
        }
        assert_eq!(plan.ready_count, 0);
        assert_eq!(plan.ready_bytes, 0);
    }

    #[test]
    fn execute_never_calls_the_remover_for_critical_paths() {
        // Forge a plan that wrongly claims critical paths are Ready, as a
        // buggy or malicious caller might. Execution must still refuse.
        for mode in [Mode::Recycle, Mode::Permanent] {
            let items = critical_paths()
                .into_iter()
                .map(|path| PlanItem {
                    path,
                    size: 1,
                    files: 1,
                    is_dir: true,
                    category: String::new(),
                    reason: String::new(),
                    status: ItemStatus::Ready,
                    detail: String::new(),
                })
                .collect::<Vec<_>>();
            let count = items.len() as u64;
            let plan = Plan {
                id: "forged".into(),
                source: "test".into(),
                created_ms: 0,
                items,
                ready_bytes: count,
                ready_files: count,
                ready_count: count,
                blocked_count: 0,
            };
            let spy = Spy::default();
            let report = run(&plan, mode, false, &spy);

            assert!(spy.calls.lock().unwrap().is_empty(), "remover was called: {:?}", spy.calls);
            assert_eq!(report.deleted_count, 0);
            assert_eq!(report.freed_bytes, 0);
            assert_eq!(report.skipped_count, count);
        }
    }

    #[test]
    fn the_real_remover_refuses_critical_paths_by_itself() {
        // These paths do not exist, so even a broken guard could not delete
        // anything; the assertion is that the guard answers before the file
        // system is asked.
        let windows = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let fake = PathBuf::from(format!("{windows}\\System32\\disksage-test-not-a-real-file.bin"));
        for result in [
            SystemRemover.remove_file(&fake),
            SystemRemover.remove_dir(&fake),
            SystemRemover.recycle(std::slice::from_ref(&fake)),
        ] {
            let error = result.expect_err("must be refused");
            assert!(error.starts_with("Protected"), "unexpected error: {error}");
        }
    }

    #[test]
    fn permanent_delete_requires_the_typed_word() {
        assert!(authorize(Mode::Recycle, "").is_ok());
        assert!(authorize(Mode::Permanent, "").is_err());
        assert!(authorize(Mode::Permanent, "delete").is_err());
        assert!(authorize(Mode::Permanent, "DELETE ").is_err());
        assert!(authorize(Mode::Permanent, "DELETE").is_ok());
    }

    #[test]
    fn dry_run_deletes_nothing_and_reports_what_it_would_free() {
        let (_temp, root) = real_temp();
        let file = format!("{root}\\a.tmp");
        fs::write(&file, b"junk").unwrap();
        let plan = build_plan("test", vec![candidate(&file, false)], &[]);
        assert_eq!(plan.ready_count, 1);

        for mode in [Mode::Recycle, Mode::Permanent] {
            let spy = Spy::default();
            let report = run(&plan, mode, true, &spy);
            assert!(spy.calls.lock().unwrap().is_empty());
            assert_eq!(report.entries[0].outcome, Outcome::WouldDelete);
            assert_eq!(report.freed_bytes, 1000);
            assert!(report.dry_run);
        }
        assert!(Path::new(&file).exists());
    }

    #[test]
    fn recycle_moves_files_and_folders() {
        let (_temp, root) = real_temp();
        let bin = PathBuf::from(format!("{root}\\bin"));
        fs::create_dir(&bin).unwrap();
        fs::create_dir_all(format!("{root}\\work\\junkdir\\deep")).unwrap();
        fs::write(format!("{root}\\work\\junkdir\\deep\\x.bin"), vec![0u8; 5000]).unwrap();
        fs::write(format!("{root}\\work\\one.tmp"), b"1").unwrap();
        fs::write(format!("{root}\\work\\two.tmp"), b"2").unwrap();

        let plan = build_plan(
            "test",
            vec![
                candidate(&format!("{root}\\work\\junkdir"), true),
                candidate(&format!("{root}\\work\\one.tmp"), false),
                candidate(&format!("{root}\\work\\two.tmp"), false),
                candidate(&format!("{root}\\work\\never-existed.tmp"), false),
            ],
            &[],
        );
        assert_eq!(plan.ready_count, 3);
        assert_eq!(plan.items[3].status, ItemStatus::Missing);

        let report = run(&plan, Mode::Recycle, false, &FakeBin { bin: bin.clone() });
        assert_eq!(report.deleted_count, 3);
        assert_eq!(report.failed_count, 0);
        assert_eq!(report.freed_bytes, 3000);
        assert!(!Path::new(&format!("{root}\\work\\junkdir")).exists());
        assert!(bin.join("junkdir\\deep\\x.bin").exists());
        assert!(Path::new(&format!("{root}\\work")).exists());
    }

    #[test]
    fn permanent_delete_never_follows_a_junction() {
        let (_temp, root) = real_temp();
        fs::create_dir_all(format!("{root}\\precious")).unwrap();
        fs::write(format!("{root}\\precious\\photo.jpg"), b"irreplaceable").unwrap();
        fs::create_dir_all(format!("{root}\\junk\\sub")).unwrap();
        fs::write(format!("{root}\\junk\\sub\\a.tmp"), b"a").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J", &format!("{root}\\junk\\link"), &format!("{root}\\precious")])
            .output()
            .unwrap();
        assert!(made.status.success());

        let plan = build_plan("test", vec![candidate(&format!("{root}\\junk"), true)], &[]);
        let report = run(&plan, Mode::Permanent, false, &SystemRemover);

        assert_eq!(report.failed_count, 0, "{:?}", report.entries);
        assert!(!Path::new(&format!("{root}\\junk")).exists());
        // The junction was removed; what it pointed at is untouched.
        assert!(Path::new(&format!("{root}\\precious\\photo.jpg")).exists());
    }

    #[test]
    fn a_junction_given_directly_is_skipped_and_its_target_survives() {
        let (_temp, root) = real_temp();
        fs::create_dir_all(format!("{root}\\precious")).unwrap();
        fs::write(format!("{root}\\precious\\photo.jpg"), b"x").unwrap();
        let link = format!("{root}\\link");
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J", &link, &format!("{root}\\precious")])
            .output()
            .unwrap();

        let plan = build_plan(
            "test",
            vec![candidate(&link, true), candidate(&format!("{link}\\photo.jpg"), false)],
            &[],
        );
        assert_eq!(plan.items[0].status, ItemStatus::Link);
        assert_eq!(plan.items[1].status, ItemStatus::Link);
        let report = run(&plan, Mode::Permanent, false, &SystemRemover);
        assert_eq!(report.deleted_count, 0);
        assert!(Path::new(&format!("{root}\\precious\\photo.jpg")).exists());
        assert!(Path::new(&link).exists());
    }

    #[test]
    fn locked_file_is_reported_and_the_rest_of_the_folder_still_goes() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_temp, root) = real_temp();
        fs::create_dir_all(format!("{root}\\cache")).unwrap();
        fs::write(format!("{root}\\cache\\free.bin"), vec![0u8; 100]).unwrap();
        let held_path = format!("{root}\\cache\\held.bin");
        fs::write(&held_path, vec![0u8; 100]).unwrap();
        let holder = fs::OpenOptions::new().read(true).share_mode(3).open(&held_path).unwrap();

        let single = build_plan("test", vec![candidate(&held_path, false)], &[]);
        assert_eq!(single.items[0].status, ItemStatus::Locked);
        assert!(single.items[0].detail.contains("In use"));

        let plan = build_plan("test", vec![candidate(&format!("{root}\\cache"), true)], &[]);
        let report = run(&plan, Mode::Permanent, false, &SystemRemover);
        drop(holder);

        assert!(!Path::new(&format!("{root}\\cache\\free.bin")).exists());
        assert!(Path::new(&held_path).exists());
        assert!(report.failed_count >= 1);
        assert!(report.entries.iter().any(|entry| entry.path.ends_with("held.bin") && entry.detail.contains("In use")));
    }

    #[test]
    fn excluded_paths_are_never_ready() {
        let (_temp, root) = real_temp();
        fs::create_dir_all(format!("{root}\\keep")).unwrap();
        fs::write(format!("{root}\\keep\\a.txt"), b"a").unwrap();
        let plan = build_plan(
            "test",
            vec![candidate(&format!("{root}\\keep\\a.txt"), false)],
            &[format!("{root}\\keep")],
        );
        assert_eq!(plan.items[0].status, ItemStatus::Excluded);
        assert_eq!(plan.ready_count, 0);
    }

    #[test]
    fn cancel_stops_before_deleting() {
        let (_temp, root) = real_temp();
        let file = format!("{root}\\a.tmp");
        fs::write(&file, b"junk").unwrap();
        let plan = build_plan("test", vec![candidate(&file, false)], &[]);
        let report = execute(&plan, Mode::Permanent, false, &SystemRemover, &AtomicBool::new(true), &|_, _, _| {});
        assert!(report.cancelled);
        assert!(Path::new(&file).exists());
    }
}
