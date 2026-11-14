//! rules.json: loading, defaults, and compilation into a form that is fast
//! to match against millions of paths.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const DEFAULT_RULES: &str = include_str!("../../rules.default.json");

/// Ordered so that a smaller value is more protective: taking the minimum
/// over a folder's contents gives "as important as its most important item".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(u8)]
pub enum Tier {
    Critical = 0,
    Important = 1,
    Review = 2,
    Safe = 3,
}

impl Tier {
    pub const ALL: [Tier; 4] = [Tier::Critical, Tier::Important, Tier::Review, Tier::Safe];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(u8)]
pub enum Category {
    System = 0,
    ProgramFiles,
    UserDocs,
    Media,
    Archives,
    Installers,
    DevJunk,
    Caches,
    Temp,
    Logs,
    CrashDumps,
    RecycleBin,
    Duplicates,
    Other,
}

impl Category {
    pub const COUNT: usize = 14;
    pub const ALL: [Category; Category::COUNT] = [
        Category::System,
        Category::ProgramFiles,
        Category::UserDocs,
        Category::Media,
        Category::Archives,
        Category::Installers,
        Category::DevJunk,
        Category::Caches,
        Category::Temp,
        Category::Logs,
        Category::CrashDumps,
        Category::RecycleBin,
        Category::Duplicates,
        Category::Other,
    ];
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Thresholds {
    pub recent_days: i64,
    pub large_file_mb: u64,
    pub stale_days: i64,
    pub dev_inactive_days: i64,
    pub old_log_days: i64,
    pub old_installer_days: i64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            recent_days: 30,
            large_file_mb: 500,
            stale_days: 180,
            dev_inactive_days: 90,
            old_log_days: 30,
            old_installer_days: 30,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PathRule {
    pub id: String,
    pub tier: Tier,
    pub category: Category,
    pub reason: String,
    pub paths: Vec<String>,
    #[serde(default)]
    pub soft: bool,
    #[serde(default)]
    pub contents_only: bool,
    #[serde(default)]
    pub managed: bool,
    #[serde(default)]
    pub installers_here: bool,
    #[serde(default)]
    pub min_age_days: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevJunkRule {
    pub dir: String,
    /// If non-empty, one of these files must sit next to the folder
    /// (e.g. `Cargo.toml` beside `target`).
    #[serde(default)]
    pub markers: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RulesFile {
    pub version: u32,
    pub thresholds: Thresholds,
    pub path_rules: Vec<PathRule>,
    pub dev_junk: Vec<DevJunkRule>,
    pub extensions: BTreeMap<String, Vec<String>>,
}

/// One `paths` entry split into lower-case segments.
pub struct Pattern {
    pub rule: u16,
    pub segments: Vec<String>,
}

pub struct CompiledRules {
    pub rules: Vec<PathRule>,
    pub patterns: Vec<Pattern>,
    pub dev_junk: HashMap<String, Vec<String>>,
    pub extensions: HashMap<String, Category>,
    pub thresholds: Thresholds,
}

/// Replaces `%NAME%` with the environment variable. Returns `None` when a
/// variable is not set, so the pattern is dropped instead of matching nonsense.
pub fn expand_env(pattern: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            break;
        };
        out.push_str(&rest[..start]);
        out.push_str(&lookup(&after[..end])?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// `*` matches any run of characters inside one path segment.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let Some((head, tail)) = pattern.split_once('*') else {
        return pattern == text;
    };
    if !text.starts_with(head) {
        return false;
    }
    let rest = &text[head.len()..];
    if tail.is_empty() {
        return true;
    }
    (0..=rest.len())
        .filter(|&index| rest.is_char_boundary(index))
        .any(|index| glob_match(tail, &rest[index..]))
}

pub fn split_segments(path: &str) -> Vec<String> {
    path.replace('/', "\\")
        .split('\\')
        .filter(|segment| !segment.is_empty())
        .map(str::to_lowercase)
        .collect()
}

impl CompiledRules {
    pub fn compile(file: RulesFile, lookup: &dyn Fn(&str) -> Option<String>) -> Self {
        let mut patterns = Vec::new();
        for (index, rule) in file.path_rules.iter().enumerate() {
            for path in &rule.paths {
                if let Some(expanded) = expand_env(path, lookup) {
                    let segments = split_segments(&expanded);
                    if !segments.is_empty() {
                        patterns.push(Pattern {
                            rule: index as u16,
                            segments,
                        });
                    }
                }
            }
        }

        let dev_junk = file
            .dev_junk
            .iter()
            .map(|rule| {
                (
                    rule.dir.to_lowercase(),
                    rule.markers.iter().map(|marker| marker.to_lowercase()).collect(),
                )
            })
            .collect();

        let mut extensions = HashMap::new();
        for (name, list) in &file.extensions {
            let parsed: Result<Category, _> =
                serde_json::from_value(serde_json::Value::String(name.clone()));
            if let Ok(category) = parsed {
                for extension in list {
                    extensions.insert(extension.trim_start_matches('.').to_lowercase(), category);
                }
            }
        }

        Self {
            rules: file.path_rules,
            patterns,
            dev_junk,
            extensions,
            thresholds: file.thresholds,
        }
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let file: RulesFile = serde_json::from_str(text).map_err(|error| error.to_string())?;
        Ok(Self::compile(file, &|name| std::env::var(name).ok()))
    }

    pub fn builtin() -> Self {
        Self::from_json(DEFAULT_RULES).expect("built-in rules.json is valid")
    }

    /// Loads `path`, writing the defaults there first if it does not exist.
    /// A file that fails to parse falls back to the built-in rules and
    /// reports the problem instead of silently classifying with nothing.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        if !path.exists() {
            let _ = std::fs::write(path, DEFAULT_RULES);
        }
        match std::fs::read_to_string(path) {
            Ok(text) => match Self::from_json(&text) {
                Ok(rules) => (rules, None),
                Err(error) => (
                    Self::builtin(),
                    Some(format!("rules.json has an error, built-in rules used: {error}")),
                ),
            },
            Err(error) => (
                Self::builtin(),
                Some(format!("rules.json could not be read, built-in rules used: {error}")),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_rules_parse_and_cover_every_tier() {
        let rules = CompiledRules::builtin();
        for tier in Tier::ALL {
            assert!(rules.rules.iter().any(|rule| rule.tier == tier), "{tier:?} missing");
        }
        assert!(rules.dev_junk.contains_key("node_modules"));
        assert_eq!(rules.extensions.get("mp4"), Some(&Category::Media));
        assert_eq!(rules.thresholds.large_file_mb, 500);
    }

    #[test]
    fn env_expansion() {
        let lookup = |name: &str| (name == "TEMP").then(|| "C:\\T".to_string());
        assert_eq!(expand_env("%TEMP%\\x", &lookup).unwrap(), "C:\\T\\x");
        assert_eq!(expand_env("plain", &lookup).unwrap(), "plain");
        assert!(expand_env("%MISSING%\\x", &lookup).is_none());
    }

    #[test]
    fn glob_matching() {
        assert!(glob_match("*", "anything"));
        assert!(glob_match("thumbcache_*.db", "thumbcache_256.db"));
        assert!(!glob_match("thumbcache_*.db", "iconcache_256.db"));
        assert!(glob_match("ntuser.dat*", "ntuser.dat.log1"));
        assert!(glob_match("cache", "cache"));
        assert!(!glob_match("cache", "cache2"));
    }

    #[test]
    fn tiers_order_from_most_to_least_protective() {
        assert!(Tier::Critical < Tier::Important);
        assert!(Tier::Review < Tier::Safe);
        assert_eq!([Tier::Safe, Tier::Critical].into_iter().min(), Some(Tier::Critical));
    }

    #[test]
    fn broken_json_is_reported() {
        assert!(CompiledRules::from_json("{ not json").is_err());
    }
}
