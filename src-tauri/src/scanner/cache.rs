//! SQLite snapshot of the last scan, so the app can show results the
//! moment it opens instead of rescanning the drive.

use std::path::Path;

use rusqlite::{params, Connection};

use super::tree::{Node, NodeKind, ScanTree};
use super::walk::DeniedEntry;
use super::{FinishedScan, ScanSummary};

fn kind_to_int(kind: NodeKind) -> i64 {
    match kind {
        NodeKind::File => 0,
        NodeKind::Dir => 1,
        NodeKind::Link => 2,
        NodeKind::Denied => 3,
    }
}

fn kind_from_int(value: i64) -> NodeKind {
    match value {
        1 => NodeKind::Dir,
        2 => NodeKind::Link,
        3 => NodeKind::Denied,
        _ => NodeKind::File,
    }
}

/// Replaces the stored snapshot with `scan`.
pub fn save(
    path: &Path,
    tree: &ScanTree,
    summary: &ScanSummary,
    denied: &[DeniedEntry],
    skipped_links: &[String],
) -> Result<(), String> {
    let run = || -> rusqlite::Result<()> {
        let mut connection = Connection::open(path)?;
        // The cache can always be rebuilt by scanning, so trade durability for speed.
        connection.execute_batch(
            "PRAGMA journal_mode = OFF;
             PRAGMA synchronous = OFF;
             DROP TABLE IF EXISTS nodes;
             DROP TABLE IF EXISTS meta;
             CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE nodes (
                 id INTEGER PRIMARY KEY,
                 parent INTEGER NOT NULL,
                 first_child INTEGER NOT NULL,
                 child_count INTEGER NOT NULL,
                 kind INTEGER NOT NULL,
                 name TEXT NOT NULL,
                 size INTEGER NOT NULL,
                 logical INTEGER NOT NULL,
                 files INTEGER NOT NULL,
                 modified_ms INTEGER NOT NULL,
                 accessed_ms INTEGER NOT NULL
             );",
        )?;
        let transaction = connection.transaction()?;
        {
            let mut insert = transaction.prepare(
                "INSERT INTO nodes VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )?;
            for (id, node) in tree.nodes().iter().enumerate() {
                insert.execute(params![
                    id as i64,
                    i64::from(node.parent),
                    i64::from(node.first_child),
                    i64::from(node.child_count),
                    kind_to_int(node.kind),
                    &*node.name,
                    node.size as i64,
                    node.logical as i64,
                    node.files as i64,
                    node.modified_ms,
                    node.accessed_ms,
                ])?;
            }
            let mut meta = transaction.prepare("INSERT INTO meta VALUES (?1, ?2)")?;
            let json = |value: String| value;
            meta.execute(params!["summary", json(serde_json::to_string(summary).unwrap_or_default())])?;
            meta.execute(params!["denied", json(serde_json::to_string(denied).unwrap_or_default())])?;
            meta.execute(params![
                "skipped_links",
                json(serde_json::to_string(skipped_links).unwrap_or_default())
            ])?;
            meta.execute(params!["saved_ms", crate::paths::now_ms().to_string()])?;
        }
        transaction.commit()
    };
    run().map_err(|error| error.to_string())
}

/// Loads the stored snapshot, or `None` if there is none or it is damaged.
pub fn load(path: &Path) -> Option<(FinishedScan, i64)> {
    if !path.exists() {
        return None;
    }
    let connection = Connection::open(path).ok()?;
    let meta = |key: &str| -> Option<String> {
        connection
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| row.get(0))
            .ok()
    };
    let summary: ScanSummary = serde_json::from_str(&meta("summary")?).ok()?;
    let denied: Vec<DeniedEntry> = serde_json::from_str(&meta("denied")?).unwrap_or_default();
    let skipped_links: Vec<String> = serde_json::from_str(&meta("skipped_links")?).unwrap_or_default();
    let saved_ms: i64 = meta("saved_ms")?.parse().ok()?;

    let mut statement = connection
        .prepare(
            "SELECT parent, first_child, child_count, kind, name, size, logical, files, modified_ms, accessed_ms
             FROM nodes ORDER BY id",
        )
        .ok()?;
    let nodes: Vec<Node> = statement
        .query_map([], |row| {
            Ok(Node {
                parent: row.get::<_, i64>(0)? as u32,
                first_child: row.get::<_, i64>(1)? as u32,
                child_count: row.get::<_, i64>(2)? as u32,
                kind: kind_from_int(row.get(3)?),
                name: row.get::<_, String>(4)?.into_boxed_str(),
                size: row.get::<_, i64>(5)? as u64,
                logical: row.get::<_, i64>(6)? as u64,
                files: row.get::<_, i64>(7)? as u64,
                modified_ms: row.get(8)?,
                accessed_ms: row.get(9)?,
            })
        })
        .ok()?
        .collect::<rusqlite::Result<_>>()
        .ok()?;

    Some((
        FinishedScan {
            tree: ScanTree::from_nodes(nodes)?,
            denied,
            skipped_links,
            summary,
        },
        saved_ms,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn a_scan_survives_a_save_and_load() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(temp.path().join("data/sub")).unwrap();
        std::fs::write(temp.path().join("data/a.bin"), vec![0u8; 9_000]).unwrap();
        std::fs::write(temp.path().join("data/sub/b.bin"), vec![0u8; 20_000]).unwrap();
        let scan = crate::scanner::run_scan(
            &temp.path().join("data").to_string_lossy(),
            &AtomicBool::new(false),
            &|_| {},
        )
        .unwrap();

        let database = temp.path().join("cache.sqlite");
        let save_it = || save(&database, &scan.tree, &scan.summary, &scan.denied, &scan.skipped_links);
        save_it().unwrap();
        // Saving twice replaces, it does not append.
        save_it().unwrap();
        let (loaded, saved_ms) = load(&database).unwrap();

        assert!(saved_ms > 0);
        assert_eq!(loaded.tree.len(), scan.tree.len());
        assert_eq!(loaded.summary.logical_size, 29_000);
        assert_eq!(loaded.tree.root().size, scan.tree.root().size);
        for id in 0..scan.tree.len() as u32 {
            assert_eq!(loaded.tree.path_of(id), scan.tree.path_of(id));
            assert_eq!(loaded.tree.get(id).unwrap().kind, scan.tree.get(id).unwrap().kind);
            assert_eq!(loaded.tree.get(id).unwrap().modified_ms, scan.tree.get(id).unwrap().modified_ms);
        }
    }

    #[test]
    fn missing_or_garbage_cache_loads_as_none() {
        let temp = tempfile::tempdir().unwrap();
        assert!(load(&temp.path().join("nope.sqlite")).is_none());
        let garbage = temp.path().join("garbage.sqlite");
        std::fs::write(&garbage, b"this is not a database").unwrap();
        assert!(load(&garbage).is_none());
    }
}
