//! Things that need (or grant) administrator rights: elevation, DISM
//! component cleanup, Windows.old, and the weekly scheduled task.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde::Serialize;
use windows::core::{w, PCWSTR};
use windows::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::scanner::winfs::to_wide;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const TASK_NAME: &str = "DiskSage Weekly Safe Clean";
pub const AUTO_CLEAN_FLAG: &str = "--auto-clean";

pub fn is_elevated() -> bool {
    // SAFETY: no arguments.
    unsafe { IsUserAnAdmin() }.as_bool()
}

/// Starts a second copy of DiskSage through the UAC prompt. The caller
/// exits this copy once the new one has been launched.
pub fn restart_as_admin() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let wide = to_wide(&exe.to_string_lossy());
    // SAFETY: valid NUL-terminated strings; "runas" asks Windows to elevate.
    let result = unsafe {
        ShellExecuteW(None, w!("runas"), PCWSTR(wide.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL)
    };
    // ShellExecute reports success as a value greater than 32.
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err("Windows did not start the elevated copy (the prompt was probably declined).".into())
    }
}

fn system_tool(name: &str) -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    PathBuf::from(root).join("System32").join(name)
}

/// Runs DISM with the given arguments, passing each output line to
/// `on_line`. DISM draws its progress bar with carriage returns, so both
/// `\r` and `\n` end a line.
pub fn run_dism(args: &[&str], on_line: &(dyn Fn(&str) + Sync)) -> Result<i32, String> {
    if !is_elevated() {
        return Err("DISM needs administrator rights. Use 'Restart as Admin' first.".into());
    }
    let mut child = Command::new(system_tool("dism.exe"))
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| format!("Could not start DISM: {error}"))?;

    let mut stdout = child.stdout.take().ok_or("DISM produced no output stream")?;
    let mut pending = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        let read = stdout.read(&mut buffer).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        for &byte in &buffer[..read] {
            if byte == b'\r' || byte == b'\n' {
                let line = String::from_utf8_lossy(&pending).trim().to_string();
                if !line.is_empty() {
                    on_line(&line);
                }
                pending.clear();
            } else {
                pending.push(byte);
            }
        }
    }
    let line = String::from_utf8_lossy(&pending).trim().to_string();
    if !line.is_empty() {
        on_line(&line);
    }
    let status = child.wait().map_err(|error| error.to_string())?;
    Ok(status.code().unwrap_or(-1))
}

pub const DISM_ANALYZE: [&str; 3] = ["/Online", "/Cleanup-Image", "/AnalyzeComponentStore"];
pub const DISM_CLEANUP: [&str; 3] = ["/Online", "/Cleanup-Image", "/StartComponentCleanup"];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowsOldInfo {
    pub path: String,
    pub exists: bool,
}

pub fn windows_old() -> WindowsOldInfo {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let path = format!("{drive}\\Windows.old");
    WindowsOldInfo {
        exists: std::path::Path::new(&path).is_dir(),
        path,
    }
}

/// Opens Windows' own Disk Cleanup for the system drive. Windows.old is
/// owned by the system and full of old junctions; the built-in tool is the
/// supported way to remove it ("Previous Windows installation(s)").
pub fn open_disk_cleanup() -> Result<(), String> {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    Command::new(system_tool("cleanmgr.exe"))
        .arg(format!("/d{}", &drive[..1]))
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("Could not start Disk Cleanup: {error}"))
}

/// Shows a file or folder selected in File Explorer.
pub fn reveal_in_explorer(path: &str) -> Result<(), String> {
    Command::new("explorer.exe")
        .arg(format!("/select,{path}"))
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn schtasks(args: &[&str]) -> Result<std::process::Output, String> {
    Command::new(system_tool("schtasks.exe"))
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("Could not run schtasks: {error}"))
}

pub fn schedule_enabled() -> bool {
    schtasks(&["/Query", "/TN", TASK_NAME]).is_ok_and(|output| output.status.success())
}

/// Creates or removes the weekly task (Sundays 12:00, current user, not
/// elevated). The task runs this program with `--auto-clean`.
pub fn set_schedule(enabled: bool) -> Result<(), String> {
    let output = if enabled {
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let action = format!("\"{}\" {AUTO_CLEAN_FLAG}", exe.display());
        schtasks(&[
            "/Create", "/F", "/SC", "WEEKLY", "/D", "SUN", "/ST", "12:00", "/TN", TASK_NAME, "/TR",
            &action,
        ])?
    } else {
        if !schedule_enabled() {
            return Ok(());
        }
        schtasks(&["/Delete", "/F", "/TN", TASK_NAME])?
    };
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dism_refuses_to_run_without_elevation() {
        // The test suite runs as a normal user; if it is ever run elevated,
        // this test must not start a real component cleanup.
        if is_elevated() {
            return;
        }
        let result = run_dism(&DISM_CLEANUP, &|_| {});
        assert!(result.unwrap_err().contains("administrator"));
    }

    #[test]
    fn windows_old_points_at_the_system_drive() {
        let info = windows_old();
        assert!(info.path.to_lowercase().ends_with(":\\windows.old"));
    }
}
