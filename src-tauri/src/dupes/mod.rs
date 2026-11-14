//! Duplicate finder: group by size, then by the first 64 KB, then by a
//! full BLAKE3 hash. Each stage only reads files the previous one could
//! not tell apart, so most files are never read at all.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rayon::prelude::*;
use serde::Serialize;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION};

const HEAD_BYTES: usize = 64 * 1024;

/// A file offered to the duplicate finder.
#[derive(Debug, Clone)]
pub struct Input {
    pub path: String,
    pub size: u64,
    pub modified_ms: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DupeFile {
    pub path: String,
    pub modified_ms: i64,
    /// The newest copy is kept; the others are pre-selected for removal.
    pub keep: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DupeGroup {
    pub hash: String,
    pub size: u64,
    /// Bytes freed by removing every copy except the kept one.
    pub wasted: u64,
    pub files: Vec<DupeFile>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub stage: &'static str,
    pub done: u64,
    pub total: u64,
}

type Hash = [u8; 32];

fn hash_head(path: &str) -> Option<Hash> {
    let mut file = File::open(path).ok()?;
    let mut buffer = vec![0u8; HEAD_BYTES];
    let mut filled = 0;
    while filled < HEAD_BYTES {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(_) => return None,
        }
    }
    Some(*blake3::hash(&buffer[..filled]).as_bytes())
}

fn hash_full(path: &str, cancel: &AtomicBool) -> Option<Hash> {
    let mut file = File::open(path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                hasher.update(&buffer[..read]);
            }
            Err(_) => return None,
        }
    }
    Some(*hasher.finalize().as_bytes())
}

/// Volume serial + file index: two paths with the same identity are hard
/// links to one file, and deleting one of them frees nothing.
fn file_identity(path: &str) -> Option<(u32, u64)> {
    let file = File::open(Path::new(path)).ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is valid while `file` lives and `info` is writable.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
    Some((
        info.dwVolumeSerialNumber,
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    ))
}

/// Splits each group by `key`, keeping only sub-groups of two or more.
fn refine<K, F>(
    groups: Vec<Vec<Input>>,
    stage: &'static str,
    cancel: &AtomicBool,
    progress: &(dyn Fn(Progress) + Sync),
    key: F,
) -> Vec<Vec<Input>>
where
    K: std::hash::Hash + Eq + Send,
    F: Fn(&Input) -> Option<K> + Sync,
{
    let total: u64 = groups.iter().map(|group| group.len() as u64).sum();
    let done = AtomicU64::new(0);
    groups
        .into_par_iter()
        .flat_map_iter(|group| {
            let mut buckets: HashMap<K, Vec<Input>> = HashMap::new();
            for input in group {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                if let Some(value) = key(&input) {
                    buckets.entry(value).or_default().push(input);
                }
                let count = done.fetch_add(1, Ordering::Relaxed) + 1;
                if count.is_multiple_of(16) || count == total {
                    progress(Progress { stage, done: count, total });
                }
            }
            buckets.into_values().filter(|bucket| bucket.len() > 1)
        })
        .collect()
}

/// Finds groups of identical files among `inputs`. Returns an empty list
/// if cancelled. Groups are sorted by wasted space, largest first.
pub fn find(
    inputs: Vec<Input>,
    cancel: &AtomicBool,
    progress: &(dyn Fn(Progress) + Sync),
) -> Vec<DupeGroup> {
    // Stage 1: same size (no file is read).
    let mut by_size: HashMap<u64, Vec<Input>> = HashMap::new();
    for input in inputs {
        if input.size > 0 {
            by_size.entry(input.size).or_default().push(input);
        }
    }
    let groups: Vec<Vec<Input>> = by_size.into_values().filter(|group| group.len() > 1).collect();

    // Stage 2: same first 64 KB. Stage 3: same full hash.
    let groups = refine(groups, "Comparing file starts", cancel, progress, |input| {
        hash_head(&input.path)
    });
    let hashed: Vec<(Hash, Vec<Input>)> = {
        let total: u64 = groups.iter().map(|group| group.len() as u64).sum();
        let done = AtomicU64::new(0);
        groups
            .into_par_iter()
            .flat_map_iter(|group| {
                let mut buckets: HashMap<Hash, Vec<Input>> = HashMap::new();
                for input in group {
                    // Files that fit in the head were already fully compared.
                    let hash = if input.size as usize <= HEAD_BYTES {
                        hash_head(&input.path)
                    } else {
                        hash_full(&input.path, cancel)
                    };
                    if let Some(hash) = hash {
                        buckets.entry(hash).or_default().push(input);
                    }
                    let count = done.fetch_add(1, Ordering::Relaxed) + 1;
                    progress(Progress { stage: "Hashing full files", done: count, total });
                }
                buckets.into_iter().filter(|(_, bucket)| bucket.len() > 1)
            })
            .collect()
    };
    if cancel.load(Ordering::Relaxed) {
        return Vec::new();
    }

    let mut result: Vec<DupeGroup> = hashed
        .into_iter()
        .filter_map(|(hash, group)| {
            // Hard links to the same file are one copy, not several.
            let mut seen = std::collections::HashSet::new();
            let mut distinct: Vec<Input> = group
                .into_iter()
                .filter(|input| match file_identity(&input.path) {
                    Some(identity) => seen.insert(identity),
                    None => true,
                })
                .collect();
            if distinct.len() < 2 {
                return None;
            }
            // Newest first; the newest is the one to keep.
            distinct.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms).then_with(|| a.path.cmp(&b.path)));
            let size = distinct[0].size;
            Some(DupeGroup {
                hash: hash.iter().take(8).map(|byte| format!("{byte:02x}")).collect(),
                size,
                wasted: size * (distinct.len() as u64 - 1),
                files: distinct
                    .into_iter()
                    .enumerate()
                    .map(|(index, input)| DupeFile {
                        path: input.path,
                        modified_ms: input.modified_ms,
                        keep: index == 0,
                    })
                    .collect(),
            })
        })
        .collect();
    result.sort_by(|a, b| b.wasted.cmp(&a.wasted).then_with(|| a.hash.cmp(&b.hash)));
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn input(dir: &Path, name: &str, content: &[u8], modified_ms: i64) -> Input {
        let path = dir.join(name);
        fs::write(&path, content).unwrap();
        Input {
            path: path.to_string_lossy().into_owned(),
            size: content.len() as u64,
            modified_ms,
        }
    }

    fn run(inputs: Vec<Input>) -> Vec<DupeGroup> {
        find(inputs, &AtomicBool::new(false), &|_| {})
    }

    #[test]
    fn finds_identical_files_and_keeps_the_newest() {
        let temp = tempfile::tempdir().unwrap();
        let big = vec![7u8; 200_000];
        let inputs = vec![
            input(temp.path(), "old.bin", &big, 100),
            input(temp.path(), "new.bin", &big, 300),
            input(temp.path(), "mid.bin", &big, 200),
            input(temp.path(), "unique.bin", &vec![9u8; 150_000], 100),
        ];
        let groups = run(inputs);

        assert_eq!(groups.len(), 1);
        let group = &groups[0];
        assert_eq!(group.size, 200_000);
        assert_eq!(group.wasted, 400_000);
        let names: Vec<_> = group.files.iter().map(|file| (file.path.rsplit('\\').next().unwrap(), file.keep)).collect();
        assert_eq!(names, [("new.bin", true), ("mid.bin", false), ("old.bin", false)]);
    }

    #[test]
    fn same_size_and_same_start_but_different_end_is_not_a_duplicate() {
        let temp = tempfile::tempdir().unwrap();
        let mut a = vec![1u8; 300_000];
        let b = a.clone();
        a[299_999] = 2;
        let groups = run(vec![input(temp.path(), "a.bin", &a, 1), input(temp.path(), "b.bin", &b, 2)]);
        assert!(groups.is_empty());
    }

    #[test]
    fn same_size_different_start_is_not_a_duplicate() {
        let temp = tempfile::tempdir().unwrap();
        let groups = run(vec![
            input(temp.path(), "a.bin", &[1u8; 1000], 1),
            input(temp.path(), "b.bin", &[2u8; 1000], 2),
        ]);
        assert!(groups.is_empty());
    }

    #[test]
    fn hard_links_are_not_reported_as_duplicates() {
        let temp = tempfile::tempdir().unwrap();
        let original = input(temp.path(), "original.bin", &[5u8; 5000], 1);
        let link_path = temp.path().join("hardlink.bin");
        fs::hard_link(&original.path, &link_path).unwrap();
        let link = Input {
            path: link_path.to_string_lossy().into_owned(),
            size: 5000,
            modified_ms: 2,
        };
        assert!(run(vec![original, link]).is_empty());
    }

    #[test]
    fn groups_are_sorted_by_wasted_space_and_cancel_returns_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let inputs = || {
            vec![
                input(temp.path(), "s1.bin", &[1u8; 1000], 1),
                input(temp.path(), "s2.bin", &[1u8; 1000], 2),
                input(temp.path(), "l1.bin", &[2u8; 90_000], 1),
                input(temp.path(), "l2.bin", &[2u8; 90_000], 2),
            ]
        };
        let groups = run(inputs());
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].size, 90_000);

        assert!(find(inputs(), &AtomicBool::new(true), &|_| {}).is_empty());
    }
}
