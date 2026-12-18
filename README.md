<p align="center"><img src="src-tauri/icons/128x128.png" width="88" alt=""></p>
<h1 align="center">DiskSage</h1>
<p align="center">Find what's filling your Windows drive. Review what to keep before you clean up.</p>
<p align="center">
  <a href="https://github.com/darshanseenivasakumar/disksage/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/darshanseenivasakumar/disksage?color=087f70"></a>
  <a href="https://github.com/darshanseenivasakumar/disksage/actions/workflows/windows.yml"><img alt="Windows checks" src="https://github.com/darshanseenivasakumar/disksage/actions/workflows/windows.yml/badge.svg?branch=master"></a>
</p>

## Download for Windows 10 and 11

| Windows x64 | When to use it |
| --- | --- |
| **[Download the installer](https://github.com/darshanseenivasakumar/disksage/releases/latest/download/DiskSage-Setup-x64.exe)** | Install DiskSage for regular use. |
| [Download the standalone EXE](https://github.com/darshanseenivasakumar/disksage/releases/latest/download/DiskSage-x64.exe) | Run without installation. Requires [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/). Settings and scan history still use AppData. |

The first release is unsigned. Windows may show an unknown publisher warning. Compare the output below with [SHA256SUMS.txt](https://github.com/darshanseenivasakumar/disksage/releases/latest/download/SHA256SUMS.txt) for the same release to check the download.

```powershell
Get-FileHash .\DiskSage-Setup-x64.exe -Algorithm SHA256
```

## Your first scan

1. **Scan a folder.** Start with Downloads. The Dashboard summarizes space usage and the Explorer treemap shows which folders take up the most room.
2. **Inspect large files.** Check each file's importance rating and the rule behind it. Add exclusions for folders you want to keep.
3. **Try a dry run.** Enable **Settings → Dry-run mode**, then preview Cleanup. Review the log before turning dry run off.
4. **Review duplicates separately.** DiskSage groups files by size and compares their contents using BLAKE3. In v0.1.0, it preselects all but the newest copy in each group. Check every selected path, especially inside apps and projects. Identical files can be needed in multiple places.

Prefer the Recycle Bin for recoverable cleanup. Permanent deletion cannot be undone. Weekly cleanup is optional and runs without an interactive preview.

## Build from source

Use Windows x64 with Node.js 24+, pnpm 11, stable Rust (MSVC), Visual Studio C++ Build Tools, the Windows SDK and WebView2.

```powershell
pnpm install --frozen-lockfile
pnpm tauri dev
```

To produce both EXEs and SHA-256 hashes in `dist/release`, run these commands from the repository root in a clean checkout.

```powershell
pnpm tauri build --bundles nsis
./scripts/package.ps1
```

The [Windows workflow](.github/workflows/windows.yml) checks pull requests and pushes to master. For a release, update the versions in package.json, Cargo.toml, Cargo.lock and tauri.conf.json together. Push the matching tag (for example, `v0.2.0`) to build the files and draft a GitHub release. Review the notes and test the downloads before publishing.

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
- Interactive file cleanup requires a stored preview. Permanent deletion also requires typing `DELETE`.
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
