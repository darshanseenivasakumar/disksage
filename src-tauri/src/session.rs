//! A finished scan plus its classification: everything the UI browses.

use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use crate::classifier::{
    self, Category, Classification, CompiledRules, Tier, FLAG_KEEP, FLAG_MANAGED,
    FLAG_UNDER_SAFE_RULE,
};
use crate::cleaner::engine::Candidate;
use crate::cleaner::{guard, locks};
use crate::dupes;
use crate::scanner::tree::{NodeKind, ScanTree};
use crate::scanner::walk::DeniedEntry;
use crate::scanner::{FinishedScan, ScanSummary};

/// Most rows sent for one folder; the rest are folded into a single row.
const MAX_ROWS: usize = 2_000;
/// Row id of the synthetic "unaccounted" row (never a real node).
pub const UNACCOUNTED_ID: u32 = u32::MAX;
/// Row id of the synthetic "N smaller items" row.
pub const MORE_ID: u32 = u32::MAX - 1;
const DAY_MS: i64 = 86_400_000;

/// The camelCase name serde gives an enum value, e.g. `devJunk`.
pub fn key<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RowKind {
    File,
    Dir,
    Link,
    Denied,
    Unaccounted,
    More,
}

impl From<NodeKind> for RowKind {
    fn from(kind: NodeKind) -> Self {
        match kind {
            NodeKind::File => RowKind::File,
            NodeKind::Dir => RowKind::Dir,
            NodeKind::Link => RowKind::Link,
            NodeKind::Denied => RowKind::Denied,
        }
    }
}

/// One line of the tree table or one treemap tile.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeRow {
    pub id: u32,
    pub name: String,
    pub kind: RowKind,
    pub size: u64,
    pub logical_size: u64,
    pub files: u64,
    /// Share of the parent folder, 0.0 to 100.0.
    pub percent: f64,
    pub has_children: bool,
    pub modified_ms: i64,
    pub tier: Option<Tier>,
    pub category: Option<Category>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TierTotal {
    pub tier: Tier,
    pub bytes: u64,
    pub files: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryTotal {
    pub category: Category,
    pub bytes: u64,
    pub files: u64,
    /// Bytes per tier, in the order critical, important, review, safe.
    pub by_tier: [u64; 4],
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopFolder {
    pub id: u32,
    pub path: String,
    pub size: u64,
    pub files: u64,
    pub tier: Tier,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub summary: ScanSummary,
    /// When the shown results were scanned, if they came from the cache.
    pub cached_ms: Option<i64>,
    pub tiers: Vec<TierTotal>,
    pub categories: Vec<CategoryTotal>,
    pub top_folders: Vec<TopFolder>,
    /// What "Clean Safe Junk" would offer right now.
    pub cleanable_bytes: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FileQuery {
    /// Only files inside this folder (node id). Whole scan when absent.
    pub under: Option<u32>,
    pub tiers: Vec<Tier>,
    pub categories: Vec<Category>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    /// Not modified for at least this many days.
    pub older_than_days: Option<i64>,
    /// Modified within this many days.
    pub newer_than_days: Option<i64>,
    pub extensions: Vec<String>,
    pub name_contains: String,
    /// "size" (default), "name" or "modified".
    pub sort: String,
    pub ascending: bool,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRow {
    pub id: u32,
    pub name: String,
    pub path: String,
    pub size: u64,
    pub logical_size: u64,
    pub modified_ms: i64,
    pub accessed_ms: i64,
    pub tier: Tier,
    pub category: Category,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryResult {
    pub rows: Vec<FileRow>,
    pub total_count: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Explanation {
    pub id: u32,
    pub path: String,
    pub kind: RowKind,
    pub tier: Tier,
    pub category: Category,
    pub reason: String,
    pub size: u64,
    pub logical_size: u64,
    pub files: u64,
    pub modified_ms: i64,
    pub accessed_ms: i64,
    /// Set when the compiled-in guard refuses to delete this path.
    pub protected: Option<String>,
    pub locked: bool,
    pub lock_owners: Vec<String>,
    pub deletable: bool,
}

pub struct Session {
    pub tree: ScanTree,
    pub denied: Vec<DeniedEntry>,
    pub skipped_links: Vec<String>,
    pub summary: ScanSummary,
    pub cached_ms: Option<i64>,
    class: RwLock<Arc<Classification>>,
}

impl Session {
    pub fn new(
        scan: FinishedScan,
        rules: &CompiledRules,
        exclusions: &[String],
        now_ms: i64,
        cached_ms: Option<i64>,
    ) -> Self {
        let class = classifier::classify(&scan.tree, rules, exclusions, now_ms);
        Self {
            tree: scan.tree,
            denied: scan.denied,
            skipped_links: scan.skipped_links,
            summary: scan.summary,
            cached_ms,
            class: RwLock::new(Arc::new(class)),
        }
    }

    /// Re-runs classification (rules reloaded, or an exclusion added).
    pub fn reclassify(&self, rules: &CompiledRules, exclusions: &[String], now_ms: i64) {
        let class = classifier::classify(&self.tree, rules, exclusions, now_ms);
        if let Ok(mut slot) = self.class.write() {
            *slot = Arc::new(class);
        }
    }

    pub fn class(&self) -> Arc<Classification> {
        self.class
            .read()
            .map(|class| Arc::clone(&class))
            .unwrap_or_else(|poisoned| Arc::clone(&poisoned.into_inner()))
    }

    /// Rows for the children of `parent_id`, biggest first.
    pub fn child_rows(&self, parent_id: u32) -> Option<Vec<NodeRow>> {
        let class = self.class();
        let parent = self.tree.get(parent_id)?;
        let unaccounted = if parent_id == 0 {
            self.summary.unaccounted.filter(|&bytes| bytes > 0)
        } else {
            None
        };
        let denominator = (parent.size + unaccounted.unwrap_or(0)).max(1) as f64;
        let percent = |bytes: u64| bytes as f64 * 100.0 / denominator;

        let mut rows = Vec::new();
        let (mut rest_count, mut rest_size, mut rest_logical, mut rest_files) = (0u64, 0u64, 0u64, 0u64);
        for (id, node) in self.tree.children(parent_id) {
            if rows.len() < MAX_ROWS {
                rows.push(NodeRow {
                    id,
                    name: node.name.to_string(),
                    kind: node.kind.into(),
                    size: node.size,
                    logical_size: node.logical,
                    files: node.files,
                    percent: percent(node.size),
                    has_children: node.child_count > 0,
                    modified_ms: node.modified_ms,
                    tier: Some(class.tier[id as usize]),
                    category: Some(class.category[id as usize]),
                });
            } else {
                rest_count += 1;
                rest_size += node.size;
                rest_logical += node.logical;
                rest_files += node.files;
            }
        }
        if rest_count > 0 {
            rows.push(NodeRow {
                id: MORE_ID,
                name: format!("{rest_count} smaller items"),
                kind: RowKind::More,
                size: rest_size,
                logical_size: rest_logical,
                files: rest_files,
                percent: percent(rest_size),
                has_children: false,
                modified_ms: 0,
                tier: None,
                category: None,
            });
        }
        if let Some(bytes) = unaccounted {
            rows.push(NodeRow {
                id: UNACCOUNTED_ID,
                name: "Unaccounted / unreadable".to_string(),
                kind: RowKind::Unaccounted,
                size: bytes,
                logical_size: bytes,
                files: 0,
                percent: percent(bytes),
                has_children: false,
                modified_ms: 0,
                tier: None,
                category: None,
            });
            rows.sort_by_key(|row| std::cmp::Reverse(row.size));
        }
        Some(rows)
    }

    /// Ten informative big folders: starts from the top level and keeps
    /// splitting the biggest folder into its sub-folders while those
    /// sub-folders hold most of its size.
    fn top_folders(&self, class: &Classification) -> Vec<TopFolder> {
        let dirs_of = |id: u32| -> Vec<u32> {
            self.tree
                .children(id)
                .filter(|(_, node)| node.kind == NodeKind::Dir)
                .map(|(child, _)| child)
                .collect()
        };
        let size = |id: u32| self.tree.get(id).map_or(0, |node| node.size);

        let mut picked = dirs_of(0);
        let mut settled: Vec<u32> = Vec::new();
        for _ in 0..200 {
            if picked.len() + settled.len() >= 10 && settled.len() >= 3 {
                break;
            }
            let Some(position) = (0..picked.len()).max_by_key(|&index| size(picked[index])) else {
                break;
            };
            let biggest = picked.swap_remove(position);
            let children = dirs_of(biggest);
            let in_children: u64 = children.iter().map(|&child| size(child)).sum();
            if !children.is_empty() && in_children * 10 >= size(biggest) * 7 {
                picked.extend(children);
            } else {
                settled.push(biggest);
            }
        }
        settled.extend(picked);
        settled.sort_by_key(|&id| std::cmp::Reverse(size(id)));
        settled
            .into_iter()
            .take(10)
            .filter_map(|id| {
                let node = self.tree.get(id)?;
                Some(TopFolder {
                    id,
                    path: self.tree.path_of(id)?,
                    size: node.size,
                    files: node.files,
                    tier: class.tier[id as usize],
                })
            })
            .collect()
    }

    pub fn overview(&self) -> Overview {
        let class = self.class();
        let tiers = Tier::ALL
            .iter()
            .map(|&tier| TierTotal {
                tier,
                bytes: class.totals.by_tier[tier as usize].bytes,
                files: class.totals.by_tier[tier as usize].files,
            })
            .collect();
        let mut categories: Vec<CategoryTotal> = Category::ALL
            .iter()
            .map(|&category| {
                let row = &class.totals.by_category[category as usize];
                CategoryTotal {
                    category,
                    bytes: row.iter().map(|bucket| bucket.bytes).sum(),
                    files: row.iter().map(|bucket| bucket.files).sum(),
                    by_tier: [row[0].bytes, row[1].bytes, row[2].bytes, row[3].bytes],
                }
            })
            .filter(|total| total.files > 0)
            .collect();
        categories.sort_by_key(|total| std::cmp::Reverse(total.bytes));

        Overview {
            summary: self.summary.clone(),
            cached_ms: self.cached_ms,
            tiers,
            categories,
            top_folders: self.top_folders(&class),
            cleanable_bytes: self.safe_candidates(&[]).iter().map(|item| item.size).sum(),
        }
    }

    /// Filtered, sorted list of files for the file table.
    pub fn query(&self, query: &FileQuery, now_ms: i64) -> QueryResult {
        let class = self.class();
        let extensions: Vec<String> = query
            .extensions
            .iter()
            .map(|extension| format!(".{}", extension.trim().trim_start_matches('.').to_lowercase()))
            .filter(|extension| extension.len() > 1)
            .collect();
        let needle = query.name_contains.trim().to_lowercase();
        let older_before = query.older_than_days.map(|days| now_ms - days * DAY_MS);
        let newer_after = query.newer_than_days.map(|days| now_ms - days * DAY_MS);

        let mut matches: Vec<u32> = Vec::new();
        let mut total_bytes = 0u64;
        let mut stack = vec![query.under.unwrap_or(0)];
        while let Some(dir) = stack.pop() {
            for (id, node) in self.tree.children(dir) {
                if node.kind == NodeKind::Dir {
                    if node.child_count > 0 {
                        stack.push(id);
                    }
                    continue;
                }
                if node.kind != NodeKind::File {
                    continue;
                }
                let index = id as usize;
                if (!query.tiers.is_empty() && !query.tiers.contains(&class.tier[index]))
                    || (!query.categories.is_empty() && !query.categories.contains(&class.category[index]))
                    || query.min_size.is_some_and(|min| node.size < min)
                    || query.max_size.is_some_and(|max| node.size > max)
                    || older_before.is_some_and(|limit| node.modified_ms > limit)
                    || newer_after.is_some_and(|limit| node.modified_ms < limit)
                {
                    continue;
                }
                if !extensions.is_empty() || !needle.is_empty() {
                    let lower = node.name.to_lowercase();
                    if (!extensions.is_empty() && !extensions.iter().any(|ext| lower.ends_with(ext.as_str())))
                        || (!needle.is_empty() && !lower.contains(&needle))
                    {
                        continue;
                    }
                }
                total_bytes += node.size;
                matches.push(id);
            }
        }

        let node = |id: u32| &self.tree.nodes()[id as usize];
        match query.sort.as_str() {
            "name" => matches.sort_by_cached_key(|&id| node(id).name.to_lowercase()),
            "modified" => matches.sort_by_key(|&id| node(id).modified_ms),
            _ => matches.sort_by_key(|&id| node(id).size),
        }
        // Size and date default to biggest/newest first; names to A-Z.
        let natural_descending = query.sort != "name";
        if natural_descending != query.ascending {
            matches.reverse();
        }

        let limit = query.limit.unwrap_or(500).min(5_000);
        let rows = matches
            .iter()
            .take(limit)
            .filter_map(|&id| {
                let item = node(id);
                Some(FileRow {
                    id,
                    name: item.name.to_string(),
                    path: self.tree.path_of(id)?,
                    size: item.size,
                    logical_size: item.logical,
                    modified_ms: item.modified_ms,
                    accessed_ms: item.accessed_ms,
                    tier: class.tier[id as usize],
                    category: class.category[id as usize],
                })
            })
            .collect();
        QueryResult {
            rows,
            total_count: matches.len() as u64,
            total_bytes,
        }
    }

    /// "Show why it has this tier", plus live lock and guard status.
    pub fn explain(&self, id: u32) -> Option<Explanation> {
        let class = self.class();
        let node = self.tree.get(id)?;
        let path = self.tree.path_of(id)?;
        let protected = guard::protected_reason(&path).map(str::to_string);
        let (locked, lock_owners) = if node.kind == NodeKind::File {
            let as_path = std::path::Path::new(&path);
            let locked = locks::is_locked(as_path);
            (locked, if locked { locks::lock_owners(as_path) } else { Vec::new() })
        } else {
            (false, Vec::new())
        };
        let tier = class.tier[id as usize];
        Some(Explanation {
            id,
            kind: node.kind.into(),
            tier,
            category: class.category[id as usize],
            reason: class.reason_of(id).to_string(),
            size: node.size,
            logical_size: node.logical,
            files: node.files,
            modified_ms: node.modified_ms,
            accessed_ms: node.accessed_ms,
            deletable: protected.is_none()
                && tier != Tier::Critical
                && !locked
                && matches!(node.kind, NodeKind::File | NodeKind::Dir)
                && !class.has_flag(id, FLAG_MANAGED),
            protected,
            locked,
            lock_owners,
            path,
        })
    }

    pub fn candidate(&self, id: u32) -> Option<Candidate> {
        let class = self.class();
        let node = self.tree.get(id)?;
        Some(Candidate {
            path: self.tree.path_of(id)?,
            size: node.size,
            files: node.files.max(u64::from(node.kind == NodeKind::File)),
            is_dir: node.kind != NodeKind::File,
            category: key(&class.category[id as usize]),
            reason: class.reason_of(id).to_string(),
        })
    }

    /// What "Clean Safe Junk" offers: the top-most items that are entirely
    /// SAFE, sit under a SAFE rule, and are not folders that must be kept.
    pub fn safe_candidates(&self, categories: &[Category]) -> Vec<Candidate> {
        let class = self.class();
        let mut out = Vec::new();
        let mut stack = vec![0u32];
        while let Some(dir) = stack.pop() {
            for (id, node) in self.tree.children(dir) {
                let index = id as usize;
                let flags = class.flags[index];
                if flags & FLAG_MANAGED != 0 || !matches!(node.kind, NodeKind::File | NodeKind::Dir) {
                    continue;
                }
                let cleanable = class.tier[index] == Tier::Safe
                    && flags & FLAG_UNDER_SAFE_RULE != 0
                    && flags & FLAG_KEEP == 0;
                if cleanable {
                    let wanted = categories.is_empty() || categories.contains(&class.category[index]);
                    if let Some(path) = self.tree.path_of(id).filter(|_| wanted) {
                        out.push(Candidate {
                            path,
                            size: node.size,
                            files: node.files,
                            is_dir: node.kind == NodeKind::Dir,
                            category: key(&class.category[index]),
                            reason: class.reason_of(id).to_string(),
                        });
                    }
                } else if node.kind == NodeKind::Dir && node.child_count > 0 {
                    stack.push(id);
                }
            }
        }
        out.sort_by_key(|item| std::cmp::Reverse(item.size));
        out
    }

    /// Files worth comparing for duplicates. Critical files are left out,
    /// and so are files with no data on disk (OneDrive online-only files
    /// would otherwise be downloaded just to hash them).
    pub fn duplicate_inputs(&self, min_size: u64) -> Vec<dupes::Input> {
        let class = self.class();
        self.tree
            .nodes()
            .iter()
            .enumerate()
            .filter(|(index, node)| {
                node.kind == NodeKind::File
                    && node.logical >= min_size.max(1)
                    && node.size > 0
                    && class.tier[*index] != Tier::Critical
                    && class.flags[*index] & FLAG_MANAGED == 0
            })
            .filter_map(|(index, node)| {
                Some(dupes::Input {
                    path: self.tree.path_of(index as u32)?,
                    size: node.logical,
                    modified_ms: node.modified_ms,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::tree::TmpNode;

    const NOW: i64 = 1_800_000_000_000;
    const MB: u64 = 1024 * 1024;

    fn file(name: &str, size: u64, age_days: i64) -> TmpNode {
        TmpNode::leaf(name, NodeKind::File, size, size, NOW - age_days * DAY_MS)
    }

    fn dir(name: &str, children: Vec<TmpNode>) -> TmpNode {
        TmpNode::dir(name, NOW - 400 * DAY_MS, children)
    }

    fn rules() -> CompiledRules {
        CompiledRules::from_json(
            r#"{
              "pathRules": [
                { "id": "cache", "tier": "safe", "category": "caches", "reason": "cache", "contentsOnly": true, "paths": ["Q:\\App\\Cache"] },
                { "id": "temp", "tier": "safe", "category": "temp", "reason": "temp", "contentsOnly": true, "minAgeDays": 1, "paths": ["Q:\\Temp"] },
                { "id": "bin", "tier": "safe", "category": "recycleBin", "reason": "bin", "managed": true, "paths": ["Q:\\Bin"] }
              ],
              "extensions": { "media": ["mp4"] }
            }"#,
        )
        .unwrap()
    }

    fn session(unaccounted: Option<u64>, exclusions: &[String]) -> Session {
        let tree = ScanTree::from_tmp(dir(
            "Q:\\",
            vec![
                dir(
                    "App",
                    vec![
                        dir("Cache", vec![dir("blobs", vec![file("b1", 30 * MB, 5), file("b2", 10 * MB, 5)]), file("index", MB, 5)]),
                        file("app.cfg", 100, 300),
                    ],
                ),
                dir("Temp", vec![file("old.tmp", 5 * MB, 9), file("new.tmp", 7 * MB, 0)]),
                dir("Bin", vec![file("$R1", 50 * MB, 9)]),
                dir("Video", vec![file("clip.mp4", 900 * MB, 300), file("notes.txt", 100, 2)]),
            ],
        ));
        let size = tree.root().size;
        let scan = FinishedScan {
            summary: ScanSummary {
                root_path: "Q:\\".into(),
                size,
                logical_size: size,
                files: tree.root().files,
                dirs: 0,
                denied_count: 0,
                skipped_links: 0,
                elapsed_ms: 0,
                drive_used: unaccounted.map(|bytes| bytes + size),
                unaccounted,
            },
            tree,
            denied: Vec::new(),
            skipped_links: Vec::new(),
        };
        Session::new(scan, &rules(), exclusions, NOW, None)
    }

    #[test]
    fn rows_carry_tier_and_percent_and_sort_by_size() {
        let s = session(None, &[]);
        let rows = s.child_rows(0).unwrap();
        assert_eq!(rows[0].name, "Video");
        assert_eq!(rows[0].tier, Some(Tier::Important));
        let total: f64 = rows.iter().map(|row| row.percent).sum();
        assert!((total - 100.0).abs() < 0.001);
        assert!(s.child_rows(99_999).is_none());
    }

    #[test]
    fn unaccounted_row_appears_only_when_there_is_a_gap() {
        let rows = session(Some(2000 * MB), &[]).child_rows(0).unwrap();
        assert_eq!(rows[0].kind, RowKind::Unaccounted);
        assert_eq!(rows[0].size, 2000 * MB);
        assert!(session(Some(0), &[]).child_rows(0).unwrap().iter().all(|row| row.kind != RowKind::Unaccounted));
    }

    #[test]
    fn safe_candidates_are_topmost_safe_items_and_never_kept_folders_or_managed() {
        let s = session(None, &[]);
        let paths: Vec<String> = s.safe_candidates(&[]).into_iter().map(|item| item.path).collect();
        assert_eq!(
            paths,
            ["Q:\\App\\Cache\\blobs", "Q:\\Temp\\old.tmp", "Q:\\App\\Cache\\index"]
        );
        // Category filter.
        let temp_only = s.safe_candidates(&[Category::Temp]);
        assert_eq!(temp_only.len(), 1);
        assert_eq!(temp_only[0].category, "temp");
        // Overview agrees with the plan, and excludes the Recycle Bin.
        assert_eq!(s.overview().cleanable_bytes, 46 * MB);
    }

    #[test]
    fn exclusions_remove_items_from_the_safe_list() {
        let s = session(None, &["Q:\\App\\Cache\\blobs".to_string()]);
        let paths: Vec<String> = s.safe_candidates(&[]).into_iter().map(|item| item.path).collect();
        assert_eq!(paths, ["Q:\\Temp\\old.tmp", "Q:\\App\\Cache\\index"]);
    }

    #[test]
    fn query_filters_and_sorts() {
        let s = session(None, &[]);
        let all = s.query(&FileQuery::default(), NOW);
        assert_eq!(all.total_count, 9);
        assert_eq!(all.rows[0].name, "clip.mp4");
        assert_eq!(all.rows[0].path, "Q:\\Video\\clip.mp4");

        let safe = s.query(&FileQuery { tiers: vec![Tier::Safe], ..Default::default() }, NOW);
        assert_eq!(safe.total_count, 5);

        let media = s.query(&FileQuery { categories: vec![Category::Media], ..Default::default() }, NOW);
        assert_eq!(media.total_count, 1);

        let big = s.query(&FileQuery { min_size: Some(20 * MB), max_size: Some(100 * MB), ..Default::default() }, NOW);
        assert_eq!(big.total_count, 2);

        let old = s.query(&FileQuery { older_than_days: Some(100), ..Default::default() }, NOW);
        assert_eq!(old.total_count, 2);
        let recent = s.query(&FileQuery { newer_than_days: Some(3), ..Default::default() }, NOW);
        assert_eq!(recent.total_count, 2);

        let by_ext = s.query(&FileQuery { extensions: vec!["TMP".into(), ".txt".into()], ..Default::default() }, NOW);
        assert_eq!(by_ext.total_count, 3);

        let by_name = s.query(
            &FileQuery { name_contains: "TMP".into(), sort: "name".into(), ..Default::default() },
            NOW,
        );
        let names: Vec<&str> = by_name.rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["new.tmp", "old.tmp"]);

        let app_id = s.child_rows(0).unwrap().iter().find(|row| row.name == "App").unwrap().id;
        let under = s.query(&FileQuery { under: Some(app_id), ascending: true, ..Default::default() }, NOW);
        assert_eq!(under.total_count, 4);
        assert_eq!(under.rows[0].name, "app.cfg");
    }

    #[test]
    fn overview_totals_and_top_folders() {
        let s = session(None, &[]);
        let overview = s.overview();
        let total: u64 = overview.tiers.iter().map(|tier| tier.bytes).sum();
        assert_eq!(total, s.tree.root().size);
        assert!(!overview.top_folders.is_empty());
        assert_eq!(overview.top_folders[0].path, "Q:\\Video");
        assert!(overview.categories.iter().any(|category| category.category == Category::Media));
    }

    #[test]
    fn explain_reports_reason_and_guard() {
        let s = session(None, &[]);
        let bin_file = s.query(&FileQuery { name_contains: "$R1".into(), ..Default::default() }, NOW).rows[0].id;
        let explanation = s.explain(bin_file).unwrap();
        assert_eq!(explanation.tier, Tier::Safe);
        assert!(!explanation.deletable, "managed items go through their own tool");

        let clip = s.query(&FileQuery { name_contains: "clip".into(), ..Default::default() }, NOW).rows[0].id;
        let explanation = s.explain(clip).unwrap();
        assert_eq!(explanation.tier, Tier::Review);
        assert!(explanation.reason.contains("MB"));
        assert!(explanation.deletable);
    }

    #[test]
    fn duplicate_inputs_skip_small_and_empty_on_disk_files() {
        let s = session(None, &[]);
        let inputs = s.duplicate_inputs(MB);
        assert!(inputs.iter().all(|input| input.size >= MB));
        assert!(inputs.iter().all(|input| !input.path.contains("\\Bin\\")));
        assert!(inputs.iter().any(|input| input.path.ends_with("clip.mp4")));
    }
}
