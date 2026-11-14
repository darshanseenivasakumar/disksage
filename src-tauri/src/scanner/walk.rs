//! Parallel directory walk. Read-only: nothing in here modifies the disk.

use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::tree::{NodeKind, ScanTree, TmpNode};
use super::winfs::{self, RawEntry};

/// Keep the lists bounded even on a drive with huge numbers of failures.
const MAX_LOGGED: usize = 10_000;

/// Live counters the progress reporter reads while the walk is running.
#[derive(Default)]
pub struct Counters {
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub bytes: AtomicU64,
    pub current_path: Mutex<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeniedEntry {
    pub path: String,
    pub reason: String,
}

pub struct ScanOutput {
    pub tree: ScanTree,
    pub denied: Vec<DeniedEntry>,
    pub denied_count: u64,
    pub skipped_links: Vec<String>,
    pub cancelled: bool,
}

struct Context<'a, R> {
    read_dir: &'a R,
    cancel: &'a AtomicBool,
    counters: &'a Counters,
    denied: Mutex<Vec<DeniedEntry>>,
    denied_count: AtomicU64,
    skipped_links: Mutex<Vec<String>>,
}

/// Scans `root` using the real file system.
pub fn scan(root: &Path, cancel: &AtomicBool, counters: &Counters) -> io::Result<ScanOutput> {
    scan_with(root, cancel, counters, &winfs::read_dir)
}

/// Same as [`scan`] with the directory reader injected, so tests can
/// simulate unreadable folders without touching real permissions.
pub fn scan_with<R>(
    root: &Path,
    cancel: &AtomicBool,
    counters: &Counters,
    read_dir: &R,
) -> io::Result<ScanOutput>
where
    R: Fn(&Path) -> io::Result<Vec<RawEntry>> + Sync,
{
    let context = Context {
        read_dir,
        cancel,
        counters,
        denied: Mutex::new(Vec::new()),
        denied_count: AtomicU64::new(0),
        skipped_links: Mutex::new(Vec::new()),
    };

    // A failure on the root itself is a real error; failures below it are logged.
    let children = walk_dir(root, &context)?;
    let root_node = TmpNode::dir(&root.to_string_lossy(), 0, children);

    Ok(ScanOutput {
        tree: ScanTree::from_tmp(root_node),
        denied: context.denied.into_inner().unwrap_or_default(),
        denied_count: context.denied_count.into_inner(),
        skipped_links: context.skipped_links.into_inner().unwrap_or_default(),
        cancelled: cancel.load(Ordering::Relaxed),
    })
}

fn walk_dir<R>(path: &Path, context: &Context<R>) -> io::Result<Vec<TmpNode>>
where
    R: Fn(&Path) -> io::Result<Vec<RawEntry>> + Sync,
{
    if context.cancel.load(Ordering::Relaxed) {
        return Ok(Vec::new());
    }

    let entries = (context.read_dir)(path)?;
    context.counters.dirs.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut current) = context.counters.current_path.try_lock() {
        current.clear();
        current.push_str(&path.to_string_lossy());
    }

    let (dirs, files): (Vec<RawEntry>, Vec<RawEntry>) =
        entries.into_iter().partition(RawEntry::is_dir);

    let mut nodes = Vec::with_capacity(dirs.len() + files.len());
    let mut file_bytes = 0u64;
    for file in &files {
        file_bytes += file.allocated;
        nodes.push(TmpNode::leaf(
            &file.name,
            NodeKind::File,
            file.allocated,
            file.logical,
            file.modified_ms,
        ).with_accessed(file.accessed_ms));
    }
    context
        .counters
        .files
        .fetch_add(files.len() as u64, Ordering::Relaxed);
    context
        .counters
        .bytes
        .fetch_add(file_bytes, Ordering::Relaxed);

    // Sub-folders are walked in parallel; rayon's work stealing spreads the
    // recursion across all cores.
    let dir_nodes: Vec<TmpNode> = dirs
        .into_par_iter()
        .map(|dir| {
            let child_path = path.join(&dir.name);

            if !winfs::should_descend(dir.attributes, dir.reparse_tag) {
                push_bounded(&context.skipped_links, child_path.to_string_lossy().into_owned());
                return TmpNode::leaf(&dir.name, NodeKind::Link, 0, 0, dir.modified_ms);
            }

            match walk_dir(&child_path, context) {
                Ok(children) => TmpNode::dir(&dir.name, dir.modified_ms, children),
                Err(error) => {
                    context.denied_count.fetch_add(1, Ordering::Relaxed);
                    push_bounded(
                        &context.denied,
                        DeniedEntry {
                            path: child_path.to_string_lossy().into_owned(),
                            reason: error.to_string(),
                        },
                    );
                    TmpNode::leaf(&dir.name, NodeKind::Denied, 0, 0, dir.modified_ms)
                }
            }
        })
        .collect();

    nodes.extend(dir_nodes);
    Ok(nodes)
}

fn push_bounded<T>(list: &Mutex<Vec<T>>, item: T) {
    if let Ok(mut list) = list.lock()
        && list.len() < MAX_LOGGED
    {
        list.push(item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    fn run(root: &Path) -> ScanOutput {
        scan(root, &AtomicBool::new(false), &Counters::default()).expect("scan succeeds")
    }

    fn child<'a>(tree: &'a ScanTree, parent: u32, name: &str) -> (u32, &'a super::super::tree::Node) {
        tree.children(parent)
            .find(|(_, node)| &*node.name == name)
            .unwrap_or_else(|| panic!("no child named {name}"))
    }

    #[test]
    fn real_folder_sizes_roll_up() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("a/b")).unwrap();
        fs::write(temp.path().join("top.bin"), vec![1u8; 10_000]).unwrap();
        fs::write(temp.path().join("a/one.bin"), vec![2u8; 20_000]).unwrap();
        fs::write(temp.path().join("a/b/two.bin"), vec![3u8; 30_000]).unwrap();

        let output = run(temp.path());
        let tree = &output.tree;

        assert_eq!(tree.root().files, 3);
        assert_eq!(tree.root().logical, 60_000);
        let (a_id, a) = child(tree, 0, "a");
        assert_eq!(a.logical, 50_000);
        assert_eq!(a.kind, NodeKind::Dir);
        let (_, b) = child(tree, a_id, "b");
        assert_eq!(b.logical, 30_000);
        // Files this large are never stored inside the MFT, so they occupy
        // at least their own length on disk.
        assert!(tree.root().size >= 60_000, "size on disk was {}", tree.root().size);
        assert!(output.denied.is_empty());
        assert!(!output.cancelled);
    }

    #[test]
    fn junction_back_to_parent_is_listed_but_not_entered() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("file.bin"), vec![0u8; 5_000]).unwrap();
        let link = temp.path().join("loop");
        let status = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(temp.path())
            .output()
            .unwrap();
        assert!(status.status.success(), "mklink failed: {status:?}");

        // If the junction were followed this would recurse until the path
        // limit; finishing at all is part of the assertion.
        let output = run(temp.path());

        let (_, node) = child(&output.tree, 0, "loop");
        assert_eq!(node.kind, NodeKind::Link);
        assert_eq!(node.child_count, 0);
        assert_eq!(output.tree.root().files, 1);
        assert_eq!(output.skipped_links.len(), 1);
    }

    #[test]
    fn unreadable_folder_is_logged_and_the_scan_continues() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("locked")).unwrap();
        fs::create_dir_all(temp.path().join("open")).unwrap();
        fs::write(temp.path().join("locked/secret.bin"), vec![0u8; 9_000]).unwrap();
        fs::write(temp.path().join("open/ok.bin"), vec![0u8; 7_000]).unwrap();

        let reader = |path: &Path| {
            if path.ends_with("locked") {
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            } else {
                winfs::read_dir(path)
            }
        };
        let output = scan_with(
            temp.path(),
            &AtomicBool::new(false),
            &Counters::default(),
            &reader,
        )
        .unwrap();

        let (_, locked) = child(&output.tree, 0, "locked");
        assert_eq!(locked.kind, NodeKind::Denied);
        assert_eq!(output.denied_count, 1);
        assert!(output.denied[0].path.ends_with("locked"));
        assert_eq!(output.tree.root().logical, 7_000);
    }

    #[test]
    fn cancel_flag_stops_the_walk() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("file.bin"), vec![0u8; 100]).unwrap();

        let output = scan(temp.path(), &AtomicBool::new(true), &Counters::default()).unwrap();

        assert!(output.cancelled);
        assert_eq!(output.tree.root().files, 0);
    }

    #[test]
    fn missing_root_is_an_error() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("does-not-exist");
        assert!(scan(&missing, &AtomicBool::new(false), &Counters::default()).is_err());
    }

    #[test]
    fn counters_track_progress() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("sub")).unwrap();
        fs::write(temp.path().join("sub/x.bin"), vec![0u8; 100]).unwrap();
        fs::write(temp.path().join("y.bin"), vec![0u8; 100]).unwrap();

        let counters = Counters::default();
        scan(temp.path(), &AtomicBool::new(false), &counters).unwrap();

        assert_eq!(counters.files.load(Ordering::Relaxed), 2);
        assert_eq!(counters.dirs.load(Ordering::Relaxed), 2);
    }
}
