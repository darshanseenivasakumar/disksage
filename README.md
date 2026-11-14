# DiskSage

A Windows 10/11 desktop app that scans your drives, shows what uses the space, rates how important each file is, and frees space safely.

Tauri 2 + Rust backend, React + TypeScript + Tailwind frontend.

## Run

```
pnpm install
pnpm tauri dev
```

Build the installer (`src-tauri/target/release/bundle/`):

```
pnpm tauri build
```

## Checks

Run from `src-tauri`:

```
cargo test
cargo clippy --all-targets -- -D warnings
cargo test real_recycle_bin -- --ignored
```

The last one sends a file it creates itself to the real Recycle Bin and restores it.

Scan and classify from the command line, read-only:

```
cargo run --example scan -- C:\
```

## Layout

| Path | What it does |
|---|---|
| `src-tauri/src/scanner/` | Parallel directory walk, size tree, SQLite snapshot of the last scan |
| `src-tauri/src/classifier/` | rules.json loader and the tier/category engine |
| `src-tauri/src/cleaner/guard.rs` | Compiled-in list of paths that can never be deleted |
| `src-tauri/src/cleaner/engine.rs` | Preview and execution of deletes |
| `src-tauri/src/cleaner/log.rs` | Cleanup logs, undo, Recycle Bin |
| `src-tauri/src/cleaner/admin.rs` | Elevation, DISM, scheduled task |
| `src-tauri/src/dupes/` | Duplicate finder (size, first 64 KB, BLAKE3) |
| `src-tauri/src/session.rs` | A scan plus its classification: rows, queries, cleanup candidates |
| `src-tauri/src/commands.rs` | Tauri commands the UI calls |
| `src/pages/` | Dashboard, Explorer, Cleanup, Duplicates, Settings |

## Safety rules

- Every delete goes through `guard::check_deletable`, immediately before the delete call.
- The protected list is compiled in. `rules.json` cannot make a system path deletable.
- Deletes need a stored preview; permanent deletes also need the word `DELETE` typed.
- Junctions and symlinks are never followed, by the scanner or the deleter.
- Dry-run mode (Settings) runs every check and writes a log without deleting.

## User data

`%APPDATA%\DiskSage` holds `rules.json`, `settings.json`, the scan cache and cleanup logs.

`DISKSAGE_PAGE=cleanup` (or `explorer:treemap`, `settings`, ...) opens the app on that page; a developer aid.

## Not implemented

- Direct NTFS MFT scanning.
- Auto-update (needs a signing key and a hosting URL for update files).
- In-app removal of `Windows.old` (the app opens Windows Disk Cleanup instead).
- The scan cache restores the last scan on start; it does not skip unchanged folders on rescan.
