//! Command-line check of the scanner and classifier, without the UI:
//!
//!     cargo run --example scan -- C:\
//!
//! Prints the summary, tier totals, what "Clean Safe Junk" would offer and
//! the biggest folders. Read-only: it never deletes anything.

use std::sync::atomic::AtomicBool;

use disksage_lib::classifier::CompiledRules;
use disksage_lib::scanner::{run_scan, ScanEvent};
use disksage_lib::session::Session;

fn gib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0 * 1024.0)
}

fn main() {
    let root = std::env::args().nth(1).unwrap_or_else(|| ".".to_string());
    let root = std::path::absolute(&root)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or(root);

    let scan = run_scan(&root, &AtomicBool::new(false), &|event| {
        if let ScanEvent::Failed { message } = event {
            eprintln!("{message}");
        }
    });
    let Some(scan) = scan else {
        std::process::exit(1);
    };

    let started = std::time::Instant::now();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0);
    let session = Session::new(scan, &CompiledRules::builtin(), &[], now_ms, None);
    let classify_ms = started.elapsed().as_millis();
    let overview = session.overview();
    let summary = &overview.summary;

    println!("root         {}", summary.root_path);
    println!("size on disk {:.2} GiB", gib(summary.size));
    println!("files        {}", summary.files);
    println!("folders      {}", summary.dirs);
    println!("unreadable   {}", summary.denied_count);
    println!("links        {}", summary.skipped_links);
    println!("scan         {} ms, classify {} ms", summary.elapsed_ms, classify_ms);
    if let (Some(used), Some(unaccounted)) = (summary.drive_used, summary.unaccounted) {
        println!("drive used   {:.2} GiB, unaccounted {:.2} GiB", gib(used), gib(unaccounted));
    }

    println!("\nBY TIER");
    for tier in &overview.tiers {
        println!("{:>10.2} GiB {:>9} files  {:?}", gib(tier.bytes), tier.files, tier.tier);
    }
    println!("\nBY CATEGORY (critical / important / review / safe, GiB)");
    for category in &overview.categories {
        println!(
            "{:>10.2} GiB  {:<12} {:>7.2} {:>7.2} {:>7.2} {:>7.2}",
            gib(category.bytes),
            format!("{:?}", category.category),
            gib(category.by_tier[0]),
            gib(category.by_tier[1]),
            gib(category.by_tier[2]),
            gib(category.by_tier[3]),
        );
    }

    let candidates = session.safe_candidates(&[]);
    println!(
        "\nCLEAN SAFE JUNK would offer {} items, {:.2} GiB. Largest:",
        candidates.len(),
        gib(overview.cleanable_bytes)
    );
    for item in candidates.iter().take(12) {
        println!("{:>10.3} GiB  {:<10} {}", gib(item.size), item.category, item.path);
    }

    // --cache also stores the scan where the app looks for it on start.
    if std::env::args().any(|argument| argument == "--cache") {
        let saved = disksage_lib::scanner::cache::save(
            &disksage_lib::paths::cache_path(),
            &session.tree,
            &session.summary,
            &session.denied,
            &session.skipped_links,
        );
        println!("\ncache: {saved:?}");
    }

    println!("\nTOP FOLDERS");
    for folder in &overview.top_folders {
        println!("{:>10.2} GiB  {:?}  {}", gib(folder.size), folder.tier, folder.path);
    }
}
