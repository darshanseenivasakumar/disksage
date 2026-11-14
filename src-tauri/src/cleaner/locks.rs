//! Detects files held open by running programs and names those programs.

use std::path::Path;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SHARING_VIOLATION};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, DELETE, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::RestartManager::{
    RmEndSession, RmGetList, RmRegisterResources, RmStartSession, CCH_RM_SESSION_KEY,
    RM_PROCESS_INFO,
};

use crate::scanner::winfs::{to_wide, to_wide_verbatim};

/// True when another process holds the file open in a way that blocks
/// deleting it. Asks for delete access without changing anything; other
/// programs can still read and write the file during the check.
pub fn is_locked(path: &Path) -> bool {
    let wide = to_wide_verbatim(path);
    // SAFETY: valid NUL-terminated path; the handle is closed immediately.
    let opened = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            DELETE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    };
    match opened {
        Ok(handle) => {
            // SAFETY: handle from a successful CreateFileW.
            unsafe {
                let _ = CloseHandle(handle);
            }
            false
        }
        Err(error) => error.code() == ERROR_SHARING_VIOLATION.to_hresult(),
    }
}

/// Names of the programs that have `path` open, via the Windows Restart
/// Manager (the same service installers use for "close these apps").
pub fn lock_owners(path: &Path) -> Vec<String> {
    let mut owners = Vec::new();
    let mut session = 0u32;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: `key` is a writable buffer of the documented size.
    if unsafe { RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())) }.is_err() {
        return owners;
    }

    let wide = to_wide(&path.to_string_lossy());
    let files = [PCWSTR(wide.as_ptr())];
    // SAFETY: `files` holds one valid NUL-terminated string for the call.
    let registered = unsafe { RmRegisterResources(session, Some(&files), None, None) };
    if registered.is_ok() {
        let mut needed = 0u32;
        let mut count = 16u32;
        let mut infos = vec![RM_PROCESS_INFO::default(); count as usize];
        let mut reasons = 0u32;
        // SAFETY: `infos` has room for `count` entries.
        let listed = unsafe {
            RmGetList(session, &mut needed, &mut count, Some(infos.as_mut_ptr()), &mut reasons)
        };
        if listed.is_ok() {
            for info in infos.iter().take(count as usize) {
                let end = info
                    .strAppName
                    .iter()
                    .position(|&unit| unit == 0)
                    .unwrap_or(info.strAppName.len());
                let name = String::from_utf16_lossy(&info.strAppName[..end]);
                let label = format!("{} (pid {})", name, info.Process.dwProcessId);
                if !owners.contains(&label) {
                    owners.push(label);
                }
            }
        }
    }
    // SAFETY: session came from RmStartSession.
    unsafe {
        let _ = RmEndSession(session);
    }
    owners
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn detects_a_file_held_open_without_delete_sharing() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("held.bin");
        std::fs::write(&path, b"data").unwrap();
        assert!(!is_locked(&path));

        // share_mode(3) = read + write, but not delete.
        let holder = std::fs::OpenOptions::new().read(true).share_mode(3).open(&path).unwrap();
        assert!(is_locked(&path));
        let owners = lock_owners(&path);
        assert!(!owners.is_empty(), "the test process should be listed as owner");
        drop(holder);
        assert!(!is_locked(&path));
    }
}
