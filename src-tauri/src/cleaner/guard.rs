//! The safety guard. Every delete in DiskSage passes through
//! [`check_deletable`], and this list is compiled into the program:
//! editing rules.json cannot make a system path deletable.

use std::path::Path;
use std::sync::OnceLock;

pub const REASON_DRIVE: &str = "This is a whole drive.";
pub const REASON_WINDOWS: &str = "Part of Windows. Removing it can stop the PC from starting.";
pub const REASON_PROGRAMS: &str = "Installed programs. Uninstall them from Settings > Apps.";
pub const REASON_PROGRAMDATA: &str = "Shared data Windows and Microsoft components depend on.";
pub const REASON_BOOT: &str = "Boot, recovery or restore data managed by Windows.";
pub const REASON_PAGING: &str = "Paging, hibernation or boot file in use by Windows.";
pub const REASON_HIVE: &str = "Registry hive.";
pub const REASON_PROFILE: &str = "A user profile or one of its standard folders.";
pub const REASON_CONTAINS: &str = "This folder contains protected system folders.";
pub const REASON_KEEP_FOLDER: &str = "Windows needs this folder to exist; only its contents can be cleaned.";
pub const REASON_OWN_DATA: &str = "DiskSage's own data (cleanup logs needed for undo).";
pub const REASON_RECYCLE_BIN: &str = "The Recycle Bin. Empty it from the Cleanup page.";
pub const REASON_WINDOWS_OLD: &str =
    "Previous Windows installation. Remove it with Windows Disk Cleanup.";

/// Why a path may not be deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Not a plain absolute `X:\...` path, or uses tricks (`..`, wildcards).
    Invalid(String),
    /// On the protected list.
    Protected(&'static str),
    /// The path itself is a junction or symlink.
    Link(String),
    /// The path reaches its target by passing through a link or short name.
    ThroughLink(String),
    /// Nothing exists at this path.
    Missing,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Invalid(why) => write!(f, "Refused: {why}"),
            Refusal::Protected(why) => write!(f, "Protected: {why}"),
            Refusal::Link(why) | Refusal::ThroughLink(why) => write!(f, "Link: {why}"),
            Refusal::Missing => write!(f, "Already gone"),
        }
    }
}

struct Table {
    /// The path and everything below it is protected.
    prefixes: Vec<(String, &'static str)>,
    /// Only the path itself is protected.
    exact: Vec<(String, &'static str)>,
    /// Folders inside a protected prefix whose *contents* may be cleaned.
    exceptions: Vec<String>,
}

fn env_lower(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim_end_matches('\\').to_lowercase())
        .filter(|value| !value.is_empty())
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let system_root = env_lower("SystemRoot").unwrap_or_else(|| "c:\\windows".into());
        let drive = system_root[..2].to_string();
        let program_data = env_lower("ProgramData").unwrap_or_else(|| format!("{drive}\\programdata"));

        let mut prefixes = vec![
            (system_root.clone(), REASON_WINDOWS),
            (format!("{drive}\\program files"), REASON_PROGRAMS),
            (format!("{drive}\\program files (x86)"), REASON_PROGRAMS),
            (format!("{program_data}\\microsoft"), REASON_PROGRAMDATA),
            (format!("{drive}\\windows.old"), REASON_WINDOWS_OLD),
            (
                crate::paths::data_dir().to_string_lossy().to_lowercase(),
                REASON_OWN_DATA,
            ),
        ];
        for name in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
            if let Some(path) = env_lower(name) {
                prefixes.push((path, REASON_PROGRAMS));
            }
        }

        let exceptions = vec![
            format!("{system_root}\\temp"),
            format!("{system_root}\\softwaredistribution\\download"),
            format!("{system_root}\\minidump"),
            format!("{system_root}\\livekernelreports"),
            format!("{system_root}\\logs\\cbs"),
            format!(
                "{system_root}\\serviceprofiles\\networkservice\\appdata\\local\\microsoft\\windows\\deliveryoptimization\\cache"
            ),
            format!("{program_data}\\microsoft\\windows\\wer\\reportarchive"),
            format!("{program_data}\\microsoft\\windows\\wer\\reportqueue"),
            format!("{program_data}\\microsoft\\windows\\wer\\temp"),
        ];

        let mut exact = vec![(program_data, REASON_PROGRAMDATA)];
        if let Some(profile) = env_lower("USERPROFILE") {
            for folder in [
                "", "\\documents", "\\desktop", "\\pictures", "\\downloads", "\\music", "\\videos",
                "\\onedrive", "\\appdata", "\\appdata\\local", "\\appdata\\roaming",
                "\\appdata\\locallow", "\\appdata\\local\\temp",
            ] {
                exact.push((format!("{profile}{folder}"), REASON_PROFILE));
            }
        }
        for name in ["TEMP", "TMP"] {
            if let Some(path) = env_lower(name) {
                exact.push((path, REASON_KEEP_FOLDER));
            }
        }

        Table {
            prefixes,
            exact,
            exceptions,
        }
    })
}

/// True when `path` is `root` or lies below it.
fn under(path: &str, root: &str) -> bool {
    path == root
        || (path.len() > root.len()
            && path.starts_with(root)
            && path.as_bytes()[root.len()] == b'\\')
}

fn strictly_under(path: &str, root: &str) -> bool {
    path != root && under(path, root)
}

/// Brings a path to the single textual form the guard reasons about:
/// `X:\a\b`, backslashes, no trailing separator. Anything that could be
/// interpreted differently by Windows than by a string comparison is refused.
pub fn normalize(path: &str) -> Result<String, Refusal> {
    let invalid = |why: &str| Err(Refusal::Invalid(why.to_string()));
    let mut text = path.trim().replace('/', "\\");
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        text = stripped.to_string();
    }
    if text.starts_with(r"\\") || text.to_lowercase().starts_with(r"unc\") {
        return invalid("network paths are not supported");
    }
    let bytes = text.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return invalid("not an absolute path like C:\\folder");
    }

    let mut out = text[..2].to_uppercase();
    for segment in text[3..].split('\\') {
        if segment.is_empty() {
            continue;
        }
        if segment == "." || segment == ".." {
            return invalid("relative segments (. or ..) are not allowed");
        }
        if segment.ends_with('.') || segment.ends_with(' ') {
            return invalid("names ending in a dot or space are not allowed");
        }
        if segment.contains(['*', '?', '<', '>', '|', '"', ':']) {
            return invalid("wildcards and special characters are not allowed");
        }
        out.push('\\');
        out.push_str(segment);
    }
    if out.len() == 2 {
        out.push('\\');
    }
    Ok(out)
}

/// The protected-list decision for an already normalized, lower-case path.
pub fn protected_reason_lower(path: &str) -> Option<&'static str> {
    if path.len() <= 3 {
        return Some(REASON_DRIVE);
    }
    let segments: Vec<&str> = path[3..].split('\\').collect();
    let first = segments[0];
    let last = segments[segments.len() - 1];

    // Rules that hold on every drive.
    match first {
        "$recycle.bin" => return Some(REASON_RECYCLE_BIN),
        "system volume information" | "boot" | "efi" | "recovery" | "$winreagent"
        | "documents and settings" | "$windows.~bt" | "$windows.~ws" | "$sysreset" => {
            return Some(REASON_BOOT)
        }
        _ => {}
    }
    if segments.len() == 1
        && matches!(
            first,
            "pagefile.sys" | "hiberfil.sys" | "swapfile.sys" | "bootmgr" | "bootnxt"
                | "bootmgr.efi" | "dumpstack.log.tmp" | "dumpstack.log"
        )
    {
        return Some(REASON_PAGING);
    }
    if last.starts_with("ntuser.dat") || last.starts_with("usrclass.dat") {
        return Some(REASON_HIVE);
    }
    if first == "users" && segments.len() <= 2 {
        return Some(REASON_PROFILE);
    }

    let table = table();
    if table.exceptions.iter().any(|root| strictly_under(path, root)) {
        return None;
    }
    if table.exceptions.iter().any(|root| path == root) {
        return Some(REASON_KEEP_FOLDER);
    }
    if let Some((_, reason)) = table.prefixes.iter().find(|(root, _)| under(path, root)) {
        return Some(reason);
    }
    if let Some((_, reason)) = table.exact.iter().find(|(root, _)| path == root) {
        return Some(reason);
    }
    // Deleting an ancestor would delete the protected folder inside it.
    let is_ancestor = table
        .prefixes
        .iter()
        .map(|(root, _)| root)
        .chain(table.exact.iter().map(|(root, _)| root))
        .chain(table.exceptions.iter())
        .any(|root| strictly_under(root, path));
    is_ancestor.then_some(REASON_CONTAINS)
}

/// Protected-list decision for any path string. Paths that cannot be
/// normalized count as protected: when in doubt, do not delete.
pub fn protected_reason(path: &str) -> Option<&'static str> {
    match normalize(path) {
        Ok(normalized) => protected_reason_lower(&normalized.to_lowercase()),
        Err(_) => Some("This path cannot be checked safely."),
    }
}

/// The full pre-delete check, performed again immediately before every
/// delete call. Returns the normalized path on success.
pub fn check_deletable(path: &str) -> Result<String, Refusal> {
    let normalized = normalize(path)?;
    let lower = normalized.to_lowercase();
    if let Some(reason) = protected_reason_lower(&lower) {
        return Err(Refusal::Protected(reason));
    }

    let as_path = Path::new(&normalized);
    let metadata = match std::fs::symlink_metadata(as_path) {
        Ok(metadata) => metadata,
        Err(_) => return Err(Refusal::Missing),
    };
    // On Windows, std reports both symlinks and junctions as symlinks.
    if metadata.file_type().is_symlink() {
        return Err(Refusal::Link(
            "this is a junction or symlink; DiskSage never deletes through links".into(),
        ));
    }

    // Resolve every link and 8.3 short name in the parent chain. If the real
    // location differs from the text we checked, the text check proved
    // nothing, so refuse (and say why if the real location is protected).
    if let Some(parent) = as_path.parent() {
        let real_parent = std::fs::canonicalize(parent)
            .map_err(|_| Refusal::Missing)?
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .trim_end_matches('\\')
            .to_lowercase();
        let text_parent = parent.to_string_lossy().trim_end_matches('\\').to_lowercase();
        if real_parent != text_parent {
            let name = as_path
                .file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if let Some(reason) = protected_reason(&format!("{real_parent}\\{name}")) {
                return Err(Refusal::Protected(reason));
            }
            return Err(Refusal::ThroughLink(
                "the path passes through a link or short name; use the real location".into(),
            ));
        }
    }
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windows() -> String {
        std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())
    }

    fn assert_protected(path: &str) {
        assert!(
            matches!(check_deletable(path), Err(Refusal::Protected(_)) | Err(Refusal::Invalid(_))),
            "{path} must be refused, got {:?}",
            check_deletable(path)
        );
        assert!(protected_reason(path).is_some(), "{path} must be on the protected list");
    }

    #[test]
    fn windows_and_system32_are_refused() {
        let root = windows();
        assert_protected(&root);
        assert_protected(&format!("{root}\\System32"));
        assert_protected(&format!("{root}\\System32\\kernel32.dll"));
        assert_protected(&format!("{root}\\System32\\config\\SYSTEM"));
        assert_protected(&format!("{root}\\WinSxS"));
        assert_protected(&format!("{root}\\WinSxS\\anything\\file.dll"));
        assert_protected(&format!("{root}\\explorer.exe"));
        // Does not need to exist to be refused.
        assert_protected(&format!("{root}\\System32\\disksage-not-a-real-file.bin"));
    }

    #[test]
    fn program_folders_are_refused() {
        assert_protected("C:\\Program Files");
        assert_protected("C:\\Program Files\\Some App\\app.exe");
        assert_protected("C:\\Program Files (x86)\\Some App");
        assert_protected("C:\\ProgramData\\Microsoft\\Windows\\Start Menu");
        assert_protected("C:\\ProgramData");
    }

    #[test]
    fn boot_and_paging_files_are_refused_on_any_drive() {
        for drive in ["C", "D", "Z"] {
            assert_protected(&format!("{drive}:\\pagefile.sys"));
            assert_protected(&format!("{drive}:\\hiberfil.sys"));
            assert_protected(&format!("{drive}:\\swapfile.sys"));
            assert_protected(&format!("{drive}:\\bootmgr"));
            assert_protected(&format!("{drive}:\\System Volume Information"));
            assert_protected(&format!("{drive}:\\System Volume Information\\x"));
            assert_protected(&format!("{drive}:\\$Recycle.Bin\\S-1-5-21\\$R1.txt"));
            assert_protected(&format!("{drive}:\\"));
        }
    }

    #[test]
    fn registry_hives_and_profiles_are_refused() {
        assert_protected("C:\\Users");
        assert_protected("C:\\Users\\Someone");
        assert_protected("C:\\Users\\Someone\\NTUSER.DAT");
        assert_protected("C:\\Users\\Someone\\ntuser.dat.LOG1");
        assert_protected("D:\\backup\\UsrClass.dat");
        if let Ok(profile) = std::env::var("USERPROFILE") {
            assert_protected(&profile);
            assert_protected(&format!("{profile}\\Documents"));
            assert_protected(&format!("{profile}\\Desktop"));
            assert_protected(&format!("{profile}\\AppData"));
            assert_protected(&format!("{profile}\\AppData\\Local"));
        }
    }

    #[test]
    fn case_slashes_and_prefixes_do_not_bypass_the_guard() {
        assert_protected("c:/windows/SYSTEM32/kernel32.dll");
        assert_protected("C:\\WINDOWS\\system32");
        assert_protected("\\\\?\\C:\\Windows\\System32");
        assert_protected("C:\\Windows\\\\System32\\");
        assert_protected("  C:\\Windows  ");
    }

    #[test]
    fn path_tricks_are_refused_outright() {
        for path in [
            "C:\\Users\\Public\\..\\..\\Windows\\System32",
            "C:\\Temp\\.\\x",
            "Windows\\System32",
            "..\\x",
            "\\\\server\\share\\x",
            "\\\\?\\UNC\\server\\share\\x",
            "C:\\Temp\\*",
            "C:\\Temp\\a?.txt",
            "C:\\Temp\\file.txt:stream",
            "C:\\Windows.\\System32",
            "C:\\Windows \\System32",
            "",
            "C:",
        ] {
            assert!(
                matches!(check_deletable(path), Err(Refusal::Invalid(_)) | Err(Refusal::Protected(_))),
                "{path:?} must be refused, got {:?}",
                check_deletable(path)
            );
        }
    }

    #[test]
    fn cleanable_exceptions_allow_contents_but_not_the_folder() {
        let root = windows().to_lowercase();
        assert!(protected_reason(&format!("{root}\\Temp")).is_some());
        assert!(protected_reason(&format!("{root}\\Temp\\junk.tmp")).is_none());
        assert!(protected_reason(&format!("{root}\\SoftwareDistribution\\Download\\abc")).is_none());
        assert!(protected_reason(&format!("{root}\\SoftwareDistribution\\Download")).is_some());
        assert!(protected_reason(&format!("{root}\\SoftwareDistribution\\DataStore")).is_some());
        // A hive name stays protected even inside an exception folder.
        assert!(protected_reason(&format!("{root}\\Temp\\NTUSER.DAT")).is_some());
    }

    #[test]
    fn short_names_resolve_to_the_protected_folder() {
        // PROGRA~1 is the 8.3 name of Program Files on most systems. Whether
        // or not short names are enabled, this must never come back Ok.
        assert!(check_deletable("C:\\PROGRA~1\\Common Files").is_err());
    }

    #[test]
    fn ordinary_user_files_are_allowed() {
        let temp = tempfile::tempdir().unwrap();
        let real = std::fs::canonicalize(temp.path()).unwrap();
        let file = real.join("ordinary.txt");
        std::fs::write(&file, b"x").unwrap();
        let text = file.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        assert!(check_deletable(&text).is_ok(), "{:?}", check_deletable(&text));
        assert_eq!(check_deletable(&format!("{text}.missing")), Err(Refusal::Missing));
    }

    #[test]
    fn links_and_paths_through_links_are_refused() {
        let temp = tempfile::tempdir().unwrap();
        let real = std::fs::canonicalize(temp.path()).unwrap();
        let real = real.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        let target = format!("{real}\\target");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(format!("{target}\\keep.txt"), b"x").unwrap();
        let link = format!("{real}\\link");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J", &link, &target])
            .output()
            .unwrap();
        assert!(made.status.success());

        assert!(matches!(check_deletable(&link), Err(Refusal::Link(_))));
        assert!(matches!(
            check_deletable(&format!("{link}\\keep.txt")),
            Err(Refusal::ThroughLink(_))
        ));
        assert!(check_deletable(&format!("{target}\\keep.txt")).is_ok());
    }
}
