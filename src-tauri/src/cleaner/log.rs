//! Cleanup logs (one JSON file per cleanup) and "Undo last cleanup".

use std::path::{Path, PathBuf};

use serde::Serialize;
use windows::core::PCWSTR;
use windows::Win32::UI::Shell::{SHEmptyRecycleBinW, SHQueryRecycleBinW, SHQUERYRBINFO};

use super::engine::{Mode, Outcome, Report, PERMANENT_CONFIRMATION};
use crate::paths;

/// Writes the report next to the others and records where it went.
pub fn write_report(report: &mut Report) -> Result<PathBuf, String> {
    write_report_in(&paths::logs_dir(), report)
}

pub fn write_report_in(dir: &Path, report: &mut Report) -> Result<PathBuf, String> {
    let path = dir.join(format!("cleanup-{}.json", report.started_ms));
    report.log_path = path.to_string_lossy().into_owned();
    let text = serde_json::to_string_pretty(report).map_err(|error| error.to_string())?;
    std::fs::write(&path, text).map_err(|error| error.to_string())?;
    Ok(path)
}

/// All readable reports in a folder, newest first.
pub fn read_reports_in(dir: &Path) -> Vec<Report> {
    let mut reports: Vec<Report> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("cleanup-"))
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .filter_map(|text| serde_json::from_str(&text).ok())
        .collect();
    reports.sort_by_key(|report: &Report| std::cmp::Reverse(report.started_ms));
    reports
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportSummary {
    pub started_ms: i64,
    pub source: String,
    pub mode: Mode,
    pub dry_run: bool,
    pub freed_bytes: u64,
    pub deleted_count: u64,
    pub failed_count: u64,
    pub skipped_count: u64,
    pub undone: bool,
    pub undoable: bool,
    pub log_path: String,
}

fn is_undoable(report: &Report) -> bool {
    report.mode == Mode::Recycle && !report.dry_run && !report.undone && report.deleted_count > 0
}

pub fn summaries() -> Vec<ReportSummary> {
    let reports = read_reports_in(&paths::logs_dir());
    // Only the most recent real cleanup can be undone.
    let latest_real = reports.iter().find(|report| !report.dry_run).map(|report| report.started_ms);
    reports
        .iter()
        .take(50)
        .map(|report| ReportSummary {
            started_ms: report.started_ms,
            source: report.source.clone(),
            mode: report.mode,
            dry_run: report.dry_run,
            freed_bytes: report.freed_bytes,
            deleted_count: report.deleted_count,
            failed_count: report.failed_count,
            skipped_count: report.skipped_count,
            undone: report.undone,
            undoable: is_undoable(report) && Some(report.started_ms) == latest_real,
            log_path: report.log_path.clone(),
        })
        .collect()
}

/// Which Recycle Bin entries belong to a cleanup: same original path
/// (ignoring case) and deleted no earlier than the cleanup started.
/// `bin` is `(original path, deletion time in seconds)`.
pub fn select_for_restore(report: &Report, bin: &[(String, i64)]) -> Vec<usize> {
    let wanted: std::collections::HashSet<String> = report
        .entries
        .iter()
        .filter(|entry| entry.outcome == Outcome::Deleted)
        .map(|entry| entry.path.to_lowercase())
        .collect();
    let earliest = report.started_ms / 1000 - 5;
    bin.iter()
        .enumerate()
        .filter(|(_, (path, deleted))| *deleted >= earliest && wanted.contains(&path.to_lowercase()))
        .map(|(index, _)| index)
        .collect()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoReport {
    pub restored: u64,
    pub expected: u64,
    pub messages: Vec<String>,
}

/// Restores what the most recent real cleanup sent to the Recycle Bin.
pub fn undo_last() -> Result<UndoReport, String> {
    undo_last_in(&paths::logs_dir())
}

pub fn undo_last_in(dir: &Path) -> Result<UndoReport, String> {
    let mut report = read_reports_in(dir)
        .into_iter()
        .find(|report| !report.dry_run)
        .ok_or("There is no cleanup to undo.")?;
    if report.mode == Mode::Permanent {
        return Err("The last cleanup was a permanent delete. It cannot be undone.".into());
    }
    if report.undone {
        return Err("The last cleanup was already undone.".into());
    }

    let items = trash::os_limited::list().map_err(|error| error.to_string())?;
    let bin: Vec<(String, i64)> = items
        .iter()
        .map(|item| (item.original_path().to_string_lossy().into_owned(), item.time_deleted))
        .collect();
    let chosen = select_for_restore(&report, &bin);
    let expected = report
        .entries
        .iter()
        .filter(|entry| entry.outcome == Outcome::Deleted)
        .count() as u64;

    let mut restored = 0u64;
    let mut messages = Vec::new();
    for (index, item) in items.into_iter().enumerate() {
        if !chosen.contains(&index) {
            continue;
        }
        let original = item.original_path();
        match trash::os_limited::restore_all([item]) {
            Ok(()) => restored += 1,
            Err(error) => messages.push(format!("{}: {error}", original.display())),
        }
    }
    let missing = expected.saturating_sub(restored + messages.len() as u64);
    if missing > 0 {
        messages.push(format!(
            "{missing} of {expected} items were no longer in the Recycle Bin (emptied, or too large to be recycled)."
        ));
    }
    if restored > 0 {
        report.undone = true;
        let _ = write_report_in(dir, &mut report);
    }
    Ok(UndoReport {
        restored,
        expected,
        messages,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecycleBinInfo {
    pub bytes: u64,
    pub items: u64,
}

/// Size and item count of the Recycle Bin across all drives.
pub fn recycle_bin_info() -> RecycleBinInfo {
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a correctly sized, writable struct; a null root means all drives.
    let queried = unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) };
    if queried.is_err() {
        return RecycleBinInfo { bytes: 0, items: 0 };
    }
    RecycleBinInfo {
        bytes: info.i64Size.max(0) as u64,
        items: info.i64NumItems.max(0) as u64,
    }
}

/// Empties the Recycle Bin. Permanent, so it needs the typed confirmation,
/// and afterwards earlier cleanups can no longer be undone.
pub fn empty_recycle_bin(confirmation: &str, dry_run: bool) -> Result<RecycleBinInfo, String> {
    if confirmation != PERMANENT_CONFIRMATION {
        return Err(format!(
            "Emptying the Recycle Bin is permanent. Type {PERMANENT_CONFIRMATION} to confirm."
        ));
    }
    let before = recycle_bin_info();
    if dry_run || before.items == 0 {
        return Ok(before);
    }
    const NO_CONFIRMATION_NO_UI_NO_SOUND: u32 = 0x1 | 0x2 | 0x4;
    // SAFETY: no window, all drives, documented flag values.
    unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), NO_CONFIRMATION_NO_UI_NO_SOUND) }
        .map_err(|error| error.to_string())?;
    Ok(before)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleaner::engine::LogEntry;

    fn report(mode: Mode, dry_run: bool, started_ms: i64) -> Report {
        Report {
            plan_id: "p".into(),
            source: "test".into(),
            mode,
            dry_run,
            started_ms,
            finished_ms: started_ms + 10,
            freed_bytes: 10,
            deleted_count: 1,
            skipped_count: 1,
            failed_count: 0,
            cancelled: false,
            undone: false,
            log_path: String::new(),
            entries: vec![
                LogEntry { path: "C:\\T\\a.tmp".into(), size: 10, outcome: Outcome::Deleted, detail: String::new() },
                LogEntry { path: "C:\\T\\locked.tmp".into(), size: 0, outcome: Outcome::Failed, detail: "In use".into() },
            ],
        }
    }

    #[test]
    fn reports_round_trip_through_json_newest_first() {
        let temp = tempfile::tempdir().unwrap();
        let mut old = report(Mode::Recycle, false, 1_000);
        let mut new = report(Mode::Permanent, true, 2_000);
        write_report_in(temp.path(), &mut old).unwrap();
        let path = write_report_in(temp.path(), &mut new).unwrap();
        assert!(path.exists());

        let read = read_reports_in(temp.path());
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].started_ms, 2_000);
        assert_eq!(read[0].mode, Mode::Permanent);
        assert_eq!(read[1].entries[0].path, "C:\\T\\a.tmp");
        assert!(read[1].log_path.ends_with("cleanup-1000.json"));
    }

    #[test]
    fn restore_selection_matches_path_and_time() {
        let report = report(Mode::Recycle, false, 100_000);
        let bin = vec![
            ("c:\\t\\A.TMP".to_string(), 100),       // ours, case differs
            ("C:\\T\\a.tmp".to_string(), 50),        // same path, deleted long before
            ("C:\\T\\other.tmp".to_string(), 100),   // not ours
            ("C:\\T\\locked.tmp".to_string(), 100),  // failed, so never recycled by us
        ];
        assert_eq!(select_for_restore(&report, &bin), vec![0]);
    }

    #[test]
    fn only_real_recycle_cleanups_are_undoable() {
        assert!(is_undoable(&report(Mode::Recycle, false, 1)));
        assert!(!is_undoable(&report(Mode::Recycle, true, 1)));
        assert!(!is_undoable(&report(Mode::Permanent, false, 1)));
        let mut undone = report(Mode::Recycle, false, 1);
        undone.undone = true;
        assert!(!is_undoable(&undone));
    }

    #[test]
    fn emptying_the_bin_needs_the_typed_word() {
        assert!(empty_recycle_bin("", true).is_err());
        assert!(empty_recycle_bin("yes", true).is_err());
        // Dry run with the right word: reports the size and deletes nothing.
        assert!(empty_recycle_bin("DELETE", true).is_ok());
    }

    /// Uses the real Recycle Bin, with one small file this test creates.
    /// Run on demand: `cargo test real_recycle_bin -- --ignored`.
    #[test]
    #[ignore = "touches the real Recycle Bin"]
    fn real_recycle_bin_round_trip_with_undo() {
        use crate::cleaner::engine::{build_plan, execute, Candidate, SystemRemover};
        use std::sync::atomic::AtomicBool;

        let temp = tempfile::tempdir().unwrap();
        let real = std::fs::canonicalize(temp.path()).unwrap();
        let root = real.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        let file = format!("{root}\\disksage-undo-test.txt");
        std::fs::write(&file, b"restore me").unwrap();
        let logs = temp.path().join("logs");
        std::fs::create_dir(&logs).unwrap();

        let plan = build_plan(
            "test",
            vec![Candidate {
                path: file.clone(),
                size: 10,
                files: 1,
                is_dir: false,
                category: "temp".into(),
                reason: "test".into(),
            }],
            &[],
        );
        let mut report = execute(&plan, Mode::Recycle, false, &SystemRemover, &AtomicBool::new(false), &|_, _, _| {});
        assert_eq!(report.deleted_count, 1, "{:?}", report.entries);
        assert!(!Path::new(&file).exists(), "file should be in the Recycle Bin");
        write_report_in(&logs, &mut report).unwrap();

        let undo = undo_last_in(&logs).unwrap();
        assert_eq!(undo.restored, 1, "{:?}", undo.messages);
        assert_eq!(std::fs::read(&file).unwrap(), b"restore me");
        assert!(read_reports_in(&logs)[0].undone);
        assert!(undo_last_in(&logs).is_err(), "a cleanup can only be undone once");
    }
}
