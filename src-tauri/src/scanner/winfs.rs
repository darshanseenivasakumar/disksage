//! Thin wrappers over the Win32 file-system calls the scanner needs.
//!
//! Everything `unsafe` in the scanner lives in this file.

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use serde::Serialize;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FileIdBothDirectoryInfo, FileIdBothDirectoryRestartInfo, GetDiskFreeSpaceExW,
    GetDriveTypeW, GetFileInformationByHandleEx, GetLogicalDrives, GetVolumeInformationW,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_BOTH_DIR_INFO, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;

/// Junction (`mklink /J`) and volume mount point.
pub const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
/// Symbolic link (`mklink /D`).
pub const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
/// One of the OneDrive "Files On-Demand" tags (0x9000_001A ..= 0x9000_F01A).
pub const IO_REPARSE_TAG_CLOUD_6: u32 = 0x9000_601A;

/// Microsoft's `IsReparseTagNameSurrogate` macro: bit 29 is set when the
/// reparse point stands in for *another* location (junction, symlink).
/// Tags without it (OneDrive, dedup, WSL...) describe the item itself.
pub fn is_name_surrogate(reparse_tag: u32) -> bool {
    reparse_tag & 0x2000_0000 != 0
}

/// Decides whether the scanner may enter a directory.
///
/// `attributes` is the entry's FILE_ATTRIBUTE_* bit mask and `reparse_tag`
/// is its IO_REPARSE_TAG_* value (0 when the entry is not a reparse point).
/// Returning `false` makes the scanner list the entry as a link and never
/// look inside it.
pub fn should_descend(attributes: u32, reparse_tag: u32) -> bool {
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
        return true;
    }
    // A reparse point that names another location (junction, symlink) is
    // never entered: that is what makes loops impossible. Reparse points
    // that describe the folder itself (OneDrive, dedup) are ordinary folders.
    !is_name_surrogate(reparse_tag)
}

/// One directory entry as Windows reported it.
#[derive(Debug, Clone)]
pub struct RawEntry {
    pub name: String,
    pub attributes: u32,
    pub reparse_tag: u32,
    /// Size Explorer shows in its "Size" column.
    pub logical: u64,
    /// Space actually allocated on the volume ("Size on disk").
    pub allocated: u64,
    /// Last write time, milliseconds since the Unix epoch.
    pub modified_ms: i64,
    /// Last access time, milliseconds since the Unix epoch.
    pub accessed_ms: i64,
}

impl RawEntry {
    pub fn is_dir(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0
    }
}

struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful CreateFileW and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Converts a path to a NUL-terminated UTF-16 string with the `\\?\` prefix,
/// which lifts the 260-character MAX_PATH limit.
pub(crate) fn to_wide_verbatim(path: &Path) -> Vec<u16> {
    let raw = path.as_os_str().to_string_lossy().replace('/', "\\");
    let prefixed = if raw.starts_with(r"\\?\") {
        raw
    } else if let Some(unc) = raw.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{unc}")
    } else {
        format!(r"\\?\{raw}")
    };
    std::ffi::OsStr::new(&prefixed)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub(crate) fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Windows FILETIME (100 ns ticks since 1601) to Unix milliseconds.
fn filetime_to_unix_ms(ticks: i64) -> i64 {
    const EPOCH_DIFFERENCE: i64 = 116_444_736_000_000_000;
    (ticks - EPOCH_DIFFERENCE) / 10_000
}

/// Lists one directory with a single handle. Each call to
/// `GetFileInformationByHandleEx` fills the buffer with many entries, so a
/// folder of thousands of files costs a handful of system calls.
pub fn read_dir(path: &Path) -> io::Result<Vec<RawEntry>> {
    const BUFFER_BYTES: usize = 64 * 1024;

    let wide = to_wide_verbatim(path);
    // SAFETY: `wide` is a valid NUL-terminated string that outlives the call.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }
    .map_err(io::Error::from)?;
    let _guard = HandleGuard(handle);

    // u64 elements keep the buffer aligned for FILE_ID_BOTH_DIR_INFO.
    let mut buffer = vec![0u64; BUFFER_BYTES / 8];
    let mut entries = Vec::new();
    let mut class = FileIdBothDirectoryRestartInfo;

    loop {
        // SAFETY: the buffer is writable for BUFFER_BYTES bytes.
        let filled = unsafe {
            GetFileInformationByHandleEx(
                handle,
                class,
                buffer.as_mut_ptr().cast(),
                BUFFER_BYTES as u32,
            )
        };
        match filled {
            Ok(()) => {}
            Err(error) if error.code() == ERROR_NO_MORE_FILES.to_hresult() => break,
            Err(error) => return Err(error.into()),
        }
        class = FileIdBothDirectoryInfo;

        let base = buffer.as_ptr().cast::<u8>();
        let mut offset = 0usize;
        loop {
            // SAFETY: Windows wrote a chain of FILE_ID_BOTH_DIR_INFO records
            // into the buffer; each NextEntryOffset stays inside it.
            let info = unsafe { &*base.add(offset).cast::<FILE_ID_BOTH_DIR_INFO>() };
            let name_units = info.FileNameLength as usize / 2;
            // SAFETY: FileName is a flexible array of `name_units` UTF-16 units.
            let name_slice = unsafe {
                std::slice::from_raw_parts(std::ptr::addr_of!(info.FileName).cast::<u16>(), name_units)
            };
            let name = String::from_utf16_lossy(name_slice);

            if name != "." && name != ".." {
                let attributes = info.FileAttributes;
                let is_reparse = attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0;
                entries.push(RawEntry {
                    name,
                    attributes,
                    // For reparse points Windows reuses EaSize to carry the tag.
                    reparse_tag: if is_reparse { info.EaSize } else { 0 },
                    logical: info.EndOfFile.max(0) as u64,
                    allocated: info.AllocationSize.max(0) as u64,
                    modified_ms: filetime_to_unix_ms(info.LastWriteTime),
                    accessed_ms: filetime_to_unix_ms(info.LastAccessTime),
                });
            }

            if info.NextEntryOffset == 0 {
                break;
            }
            offset += info.NextEntryOffset as usize;
        }
    }

    Ok(entries)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveInfo {
    /// Root path such as `C:\`.
    pub path: String,
    pub label: String,
    pub total: u64,
    pub free: u64,
    pub used: u64,
    pub removable: bool,
}

/// Total and free bytes of the volume holding `root`.
pub fn disk_space(root: &str) -> Option<(u64, u64)> {
    let wide = to_wide(root);
    let mut total = 0u64;
    let mut free = 0u64;
    // SAFETY: valid NUL-terminated string and valid out pointers.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), None, Some(&mut total), Some(&mut free)) }
        .ok()?;
    Some((total, free))
}

/// True for paths like `C:\` (a drive root, where "unaccounted" makes sense).
pub fn is_drive_root(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\'
}

/// Fixed and removable drives that currently have a readable volume.
pub fn list_drives() -> Vec<DriveInfo> {
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;

    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    for index in 0..26u8 {
        if mask & (1 << index) == 0 {
            continue;
        }
        let path = format!("{}:\\", (b'A' + index) as char);
        let wide = to_wide(&path);
        // SAFETY: valid NUL-terminated string.
        let kind = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
            continue;
        }
        let Some((total, free)) = disk_space(&path) else {
            continue; // e.g. an empty card reader
        };
        let mut label_buffer = [0u16; 261];
        // SAFETY: valid string and a writable label buffer.
        let label = unsafe {
            GetVolumeInformationW(
                PCWSTR(wide.as_ptr()),
                Some(&mut label_buffer),
                None,
                None,
                None,
                None,
            )
        }
        .ok()
        .map(|()| {
            let end = label_buffer.iter().position(|&unit| unit == 0).unwrap_or(0);
            String::from_utf16_lossy(&label_buffer[..end])
        })
        .unwrap_or_default();

        drives.push(DriveInfo {
            path,
            label,
            total,
            free,
            used: total.saturating_sub(free),
            removable: kind == DRIVE_REMOVABLE,
        });
    }
    drives
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_directories_are_entered() {
        assert!(should_descend(FILE_ATTRIBUTE_DIRECTORY, 0));
    }

    #[test]
    fn junctions_and_symlinks_are_never_entered() {
        let attributes = FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT;
        assert!(!should_descend(attributes, IO_REPARSE_TAG_MOUNT_POINT));
        assert!(!should_descend(attributes, IO_REPARSE_TAG_SYMLINK));
    }

    #[test]
    fn onedrive_folders_are_entered() {
        let attributes = FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT;
        assert!(should_descend(attributes, IO_REPARSE_TAG_CLOUD_6));
    }

    #[test]
    fn read_dir_reports_sizes_and_the_junction_tag() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("data.bin"), vec![7u8; 12_345]).unwrap();
        std::fs::create_dir(temp.path().join("folder")).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(temp.path().join("link"))
            .arg(temp.path().join("folder"))
            .output()
            .unwrap();
        assert!(made.status.success());

        let entries = read_dir(temp.path()).unwrap();
        let find = |name: &str| entries.iter().find(|entry| entry.name == name).unwrap();

        assert_eq!(entries.len(), 3);
        assert_eq!(find("data.bin").logical, 12_345);
        assert!(find("data.bin").allocated >= 12_345);
        assert!(!find("data.bin").is_dir());
        assert!(find("folder").is_dir());
        assert_eq!(find("folder").reparse_tag, 0);
        assert!(find("link").is_dir());
        assert_eq!(find("link").reparse_tag, IO_REPARSE_TAG_MOUNT_POINT);
        assert!(is_name_surrogate(find("link").reparse_tag));
        // Modified time should be "now", not 1601 or 1970.
        assert!(find("data.bin").modified_ms > 1_700_000_000_000);
    }

    #[test]
    fn drive_root_detection() {
        assert!(is_drive_root("C:\\"));
        assert!(!is_drive_root("C:\\Users"));
        assert!(!is_drive_root("C:"));
    }

    #[test]
    fn verbatim_prefix_is_added_once() {
        let once = String::from_utf16_lossy(&to_wide_verbatim(Path::new(r"C:\a")));
        let twice = String::from_utf16_lossy(&to_wide_verbatim(Path::new(r"\\?\C:\a")));
        assert_eq!(once, "\\\\?\\C:\\a\0");
        assert_eq!(twice, "\\\\?\\C:\\a\0");
    }
}
