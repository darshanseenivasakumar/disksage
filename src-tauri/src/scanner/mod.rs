//! Scanner: walks a drive or folder and produces a size tree.
//! The SQLite cache and the MFT reader join this module in later phases.

pub mod cache;
pub mod tree;
pub mod walk;
pub mod winfs;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use tree::ScanTree;
use walk::{Counters, DeniedEntry};

/// How often the UI gets a progress update.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanSummary {
    pub root_path: String,
    pub size: u64,
    pub logical_size: u64,
    pub files: u64,
    pub dirs: u64,
    pub denied_count: u64,
    pub skipped_links: u64,
    pub elapsed_ms: u64,
    /// Used bytes of the drive, when the scan root is a drive root.
    pub drive_used: Option<u64>,
    /// `drive_used` minus what the scan could see (never negative).
    pub unaccounted: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "event",
    content = "data"
)]
pub enum ScanEvent {
    Progress {
        files: u64,
        dirs: u64,
        bytes: u64,
        files_per_sec: u64,
        elapsed_ms: u64,
        current_path: String,
    },
    Finished {
        summary: ScanSummary,
    },
    Cancelled,
    Failed {
        message: String,
    },
}

/// A completed scan kept in memory for the UI to browse.
pub struct FinishedScan {
    pub tree: ScanTree,
    pub denied: Vec<DeniedEntry>,
    pub skipped_links: Vec<String>,
    pub summary: ScanSummary,
}

/// Cleans up a path typed or picked by the user: `c:` and `C:/` become `C:\`,
/// trailing separators are dropped everywhere else.
pub fn normalize_root(input: &str) -> String {
    let mut path = input.trim().replace('/', "\\");
    while path.len() > 3 && path.ends_with('\\') {
        path.pop();
    }
    if path.len() == 2 && path.ends_with(':') {
        path.push('\\');
    }
    if winfs::is_drive_root(&path) {
        path[..1].make_ascii_uppercase();
    }
    path
}

/// Runs a scan to completion, sending progress through `emit`.
/// Returns the finished scan, or `None` if it was cancelled or failed
/// (in which case the matching event has already been emitted).
pub fn run_scan(
    root: &str,
    cancel: &AtomicBool,
    emit: &(dyn Fn(ScanEvent) + Sync),
) -> Option<FinishedScan> {
    let root_path = normalize_root(root);
    let counters = Counters::default();
    let done = AtomicBool::new(false);
    let started = Instant::now();

    let result = std::thread::scope(|scope| {
        // Reporter thread: wakes ten times a second and reports the counters.
        scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                std::thread::sleep(PROGRESS_INTERVAL);
                let files = counters.files.load(Ordering::Relaxed);
                let elapsed_ms = started.elapsed().as_millis() as u64;
                emit(ScanEvent::Progress {
                    files,
                    dirs: counters.dirs.load(Ordering::Relaxed),
                    bytes: counters.bytes.load(Ordering::Relaxed),
                    files_per_sec: files * 1000 / elapsed_ms.max(1),
                    elapsed_ms,
                    current_path: counters
                        .current_path
                        .lock()
                        .map(|path| path.clone())
                        .unwrap_or_default(),
                });
            }
        });

        let result = walk::scan(&PathBuf::from(&root_path), cancel, &counters);
        done.store(true, Ordering::Relaxed);
        result
    });

    let output = match result {
        Ok(output) => output,
        Err(error) => {
            emit(ScanEvent::Failed {
                message: format!("Could not read {root_path}: {error}"),
            });
            return None;
        }
    };
    if output.cancelled {
        emit(ScanEvent::Cancelled);
        return None;
    }

    let size = output.tree.root().size;
    let drive_used = winfs::is_drive_root(&root_path)
        .then(|| winfs::disk_space(&root_path))
        .flatten()
        .map(|(total, free)| total.saturating_sub(free));

    let summary = ScanSummary {
        root_path,
        size,
        logical_size: output.tree.root().logical,
        files: output.tree.root().files,
        dirs: counters.dirs.load(Ordering::Relaxed),
        denied_count: output.denied_count,
        skipped_links: output.skipped_links.len() as u64,
        elapsed_ms: started.elapsed().as_millis() as u64,
        drive_used,
        unaccounted: drive_used.map(|used| used.saturating_sub(size)),
    };
    emit(ScanEvent::Finished {
        summary: summary.clone(),
    });

    Some(FinishedScan {
        tree: output.tree,
        denied: output.denied,
        skipped_links: output.skipped_links,
        summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn normalizes_user_paths() {
        assert_eq!(normalize_root("c:"), "C:\\");
        assert_eq!(normalize_root("c:/"), "C:\\");
        assert_eq!(normalize_root(" D:\\data\\ "), "D:\\data");
        assert_eq!(normalize_root("D:/data/sub//"), "D:\\data\\sub");
    }

    #[test]
    fn run_scan_emits_finished_with_a_summary() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("x.bin"), vec![0u8; 4_000]).unwrap();
        let events = Mutex::new(Vec::new());

        let scan = run_scan(
            &temp.path().to_string_lossy(),
            &AtomicBool::new(false),
            &|event| events.lock().unwrap().push(event),
        )
        .expect("scan finishes");

        assert_eq!(scan.summary.files, 1);
        assert_eq!(scan.summary.logical_size, 4_000);
        assert!(scan.summary.unaccounted.is_none());
        let events = events.into_inner().unwrap();
        assert!(matches!(events.last(), Some(ScanEvent::Finished { .. })));
    }

    #[test]
    fn run_scan_reports_cancel_and_failure() {
        let temp = tempfile::tempdir().unwrap();
        let events = Mutex::new(Vec::new());
        let emit = |event| events.lock().unwrap().push(event);

        assert!(run_scan(&temp.path().to_string_lossy(), &AtomicBool::new(true), &emit).is_none());
        let missing = temp.path().join("nope");
        assert!(run_scan(&missing.to_string_lossy(), &AtomicBool::new(false), &emit).is_none());

        let events = events.into_inner().unwrap();
        assert!(events.iter().any(|event| matches!(event, ScanEvent::Cancelled)));
        assert!(events.iter().any(|event| matches!(event, ScanEvent::Failed { .. })));
    }
}
