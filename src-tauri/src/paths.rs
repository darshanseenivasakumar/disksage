//! Where DiskSage keeps its own files, and the user settings stored there.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// `%APPDATA%\DiskSage`, created on demand.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("DiskSage");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn rules_path() -> PathBuf {
    data_dir().join("rules.json")
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn cache_path() -> PathBuf {
    data_dir().join("scan-cache.sqlite")
}

pub fn logs_dir() -> PathBuf {
    let dir = data_dir().join("logs");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// When on, cleanups go through every step but delete nothing.
    pub dry_run: bool,
    /// Paths the user chose to "Exclude forever".
    pub exclusions: Vec<String>,
    /// Smallest file the duplicate finder looks at.
    pub min_duplicate_mb: u64,
    /// Drive or folder the weekly automatic clean scans.
    pub auto_clean_target: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dry_run: false,
            exclusions: Vec::new(),
            min_duplicate_mb: 1,
            auto_clean_target: std::env::var("SystemDrive")
                .map(|drive| format!("{drive}\\"))
                .unwrap_or_else(|_| "C:\\".to_string()),
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read_to_string(settings_path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        std::fs::write(settings_path(), text).map_err(|error| error.to_string())
    }
}
