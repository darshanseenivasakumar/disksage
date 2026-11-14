//! Gives every file and folder of a scan a category, an importance tier and
//! a one-line reason. Pure computation over the scan tree: it reads no files.

pub mod rules;

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::cleaner::guard;
use crate::scanner::tree::{Node, NodeKind, ScanTree};
pub use rules::{Category, CompiledRules, Tier};

/// The folder itself must stay; only its contents may be cleaned.
pub const FLAG_KEEP: u8 = 1;
/// At or below a path rule whose tier is SAFE.
pub const FLAG_UNDER_SAFE_RULE: u8 = 2;
/// Handled by a dedicated tool (Recycle Bin, Windows.old), never by a plain delete.
pub const FLAG_MANAGED: u8 = 4;
/// On the compiled-in protected list.
pub const FLAG_GUARDED: u8 = 8;

const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bucket {
    pub bytes: u64,
    pub files: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Totals {
    pub by_tier: [Bucket; 4],
    /// `[category][tier]`
    pub by_category: [[Bucket; 4]; Category::COUNT],
}

pub struct Classification {
    pub tier: Vec<Tier>,
    pub category: Vec<Category>,
    pub reason: Vec<u16>,
    pub flags: Vec<u8>,
    pub reasons: Vec<String>,
    pub totals: Totals,
}

impl Classification {
    pub fn reason_of(&self, id: u32) -> &str {
        self.reason
            .get(id as usize)
            .and_then(|&index| self.reasons.get(index as usize))
            .map(String::as_str)
            .unwrap_or("")
    }

    pub fn has_flag(&self, id: u32, flag: u8) -> bool {
        self.flags.get(id as usize).is_some_and(|flags| flags & flag != 0)
    }
}

/// What a folder passes down to its contents.
#[derive(Clone, Default)]
struct Context {
    /// Patterns still partially matching: (pattern index, next segment).
    active: Vec<(u32, u16)>,
    /// Path rules matched so far, shallowest first. The deepest wins.
    matched: Vec<u16>,
    /// Inside a dev-junk folder: when the surrounding project last changed.
    junk_project_ms: Option<i64>,
    in_repo: bool,
    guarded: Option<&'static str>,
    excluded: bool,
}

struct Decision {
    tier: Tier,
    category: Category,
    reason: u16,
    flags: u8,
}

struct Classifier<'a> {
    tree: &'a ScanTree,
    rules: &'a CompiledRules,
    exclusions: HashSet<String>,
    exclusion_parents: HashSet<String>,
    now_ms: i64,
    out: Classification,
    interned: HashMap<String, u16>,
}

pub fn classify(
    tree: &ScanTree,
    rules: &CompiledRules,
    exclusions: &[String],
    now_ms: i64,
) -> Classification {
    let len = tree.len();
    let exclusions: HashSet<String> = exclusions
        .iter()
        .map(|path| path.trim_end_matches('\\').to_lowercase())
        .collect();
    let exclusion_parents = exclusions
        .iter()
        .filter_map(|path| path.rsplit_once('\\').map(|(parent, _)| parent.to_string()))
        .collect();

    let mut classifier = Classifier {
        tree,
        rules,
        exclusions,
        exclusion_parents,
        now_ms,
        out: Classification {
            tier: vec![Tier::Important; len],
            category: vec![Category::Other; len],
            reason: vec![0; len],
            flags: vec![0; len],
            reasons: Vec::new(),
            totals: Totals::default(),
        },
        interned: HashMap::new(),
    };

    // Feed the root path through the pattern matcher segment by segment.
    let root_path = tree.root().name.trim_end_matches('\\').to_string();
    let mut context = Context {
        active: (0..rules.patterns.len() as u32).map(|index| (index, 0)).collect(),
        ..Context::default()
    };
    for segment in rules::split_segments(&root_path) {
        let (active, completed) = classifier.advance(&context.active, &segment);
        context.active = active;
        context.matched.extend(completed);
    }
    let lower_root = root_path.to_lowercase();
    context.guarded = guard::protected_reason(&tree.root().name).filter(|&reason| {
        ![
            guard::REASON_DRIVE,
            guard::REASON_CONTAINS,
            guard::REASON_KEEP_FOLDER,
            guard::REASON_PROFILE,
        ]
        .contains(&reason)
    });
    context.excluded = classifier.is_excluded_dir(&lower_root);

    let mut path = lower_root;
    classifier.visit_dir(0, &context, &mut path);
    classifier.out
}

impl Classifier<'_> {
    fn intern(&mut self, reason: &str) -> u16 {
        if let Some(&index) = self.interned.get(reason) {
            return index;
        }
        let index = self.out.reasons.len() as u16;
        self.out.reasons.push(reason.to_string());
        self.interned.insert(reason.to_string(), index);
        index
    }

    /// Moves every partially matched pattern one segment forward.
    fn advance(&self, active: &[(u32, u16)], name_lower: &str) -> (Vec<(u32, u16)>, Vec<u16>) {
        let mut next = Vec::new();
        let mut completed = Vec::new();
        for &(pattern_index, position) in active {
            let pattern = &self.rules.patterns[pattern_index as usize];
            if rules::glob_match(&pattern.segments[position as usize], name_lower) {
                if position as usize + 1 == pattern.segments.len() {
                    if !completed.contains(&pattern.rule) {
                        completed.push(pattern.rule);
                    }
                } else {
                    next.push((pattern_index, position + 1));
                }
            }
        }
        (next, completed)
    }

    fn is_excluded_dir(&self, lower_path: &str) -> bool {
        !self.exclusions.is_empty() && self.exclusions.contains(lower_path)
    }

    fn age_days(&self, node: &Node) -> i64 {
        (self.now_ms - node.modified_ms) / DAY_MS
    }

    /// Deepest matched rule whose age condition this node satisfies.
    fn applicable_rule(&self, matched: &[u16], extra: &[u16], node: &Node) -> Option<u16> {
        let age = self.age_days(node);
        extra
            .iter()
            .rev()
            .chain(matched.iter().rev())
            .copied()
            .find(|&index| {
                let rule = &self.rules.rules[index as usize];
                // Age limits are about files; a folder inherits the rule as is.
                node.kind != NodeKind::File || rule.min_age_days.is_none_or(|days| age >= days)
            })
    }

    fn decide(
        &mut self,
        node: &Node,
        context: &Context,
        completed: &[u16],
        guarded: Option<&'static str>,
        excluded: bool,
    ) -> Decision {
        let rule_index = self.applicable_rule(&context.matched, completed, node);
        let rules = self.rules;
        let rule = rule_index.map(|index| &rules.rules[index as usize]);
        let thresholds = &rules.thresholds;
        let mut flags = 0u8;

        if let Some(rule) = rule {
            if rule.managed {
                let reason = self.intern(&rule.reason);
                return Decision {
                    tier: rule.tier,
                    category: rule.category,
                    reason,
                    flags: FLAG_MANAGED,
                };
            }
            if rule.tier == Tier::Safe {
                flags |= FLAG_UNDER_SAFE_RULE;
            }
        }

        // The Recycle Bin exists on every drive; it is junk, but emptied
        // through its own tool rather than deleted as files.
        if guarded == Some(guard::REASON_RECYCLE_BIN) {
            return Decision {
                tier: Tier::Safe,
                category: Category::RecycleBin,
                reason: self.intern(guard::REASON_RECYCLE_BIN),
                flags: FLAG_MANAGED,
            };
        }
        if let Some(why) = guarded {
            let category = rule
                .filter(|rule| rule.tier == Tier::Critical)
                .map(|rule| rule.category)
                .unwrap_or(Category::System);
            return Decision {
                tier: Tier::Critical,
                category,
                reason: self.intern(why),
                flags: FLAG_GUARDED,
            };
        }
        if excluded {
            return Decision {
                tier: Tier::Important,
                category: rule.map(|rule| rule.category).unwrap_or(Category::Other),
                reason: self.intern("You excluded this from cleanup."),
                flags: 0,
            };
        }

        // A decisive path rule settles it.
        if let Some(rule) = rule.filter(|rule| !rule.soft) {
            return Decision {
                tier: rule.tier,
                category: rule.category,
                reason: self.intern(&rule.reason),
                flags,
            };
        }

        if let Some(project_ms) = context.junk_project_ms {
            let idle_days = (self.now_ms - project_ms) / DAY_MS;
            let (tier, reason) = if idle_days >= thresholds.dev_inactive_days {
                (
                    Tier::Review,
                    format!(
                        "Build output or dependencies of a project untouched for {}+ days. It can be regenerated.",
                        thresholds.dev_inactive_days
                    ),
                )
            } else {
                (
                    Tier::Important,
                    "Build output or dependencies of a project you worked on recently.".to_string(),
                )
            };
            return Decision {
                tier,
                category: Category::DevJunk,
                reason: self.intern(&reason),
                flags,
            };
        }

        // From here on: ordinary files, judged by type, age and size.
        let extension = node
            .name
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_lowercase())
            .unwrap_or_default();
        let by_extension = self.rules.extensions.get(&extension).copied();
        let installers_here = rule.is_some_and(|rule| rule.installers_here);
        let category = match by_extension {
            Some(Category::Installers) if !installers_here => Category::Other,
            Some(category) => category,
            None => rule.map(|rule| rule.category).unwrap_or(Category::Other),
        };
        let age = self.age_days(node);
        let untouched = (self.now_ms - node.modified_ms.max(node.accessed_ms)) / DAY_MS;
        let is_file = node.kind == NodeKind::File;

        let (tier, reason): (Tier, String) = if is_file && category == Category::CrashDumps {
            (Tier::Review, "Crash dump outside the usual dump folders.".into())
        } else if context.in_repo {
            (Tier::Important, "Inside a git repository (source code).".into())
        } else if is_file && age < thresholds.recent_days {
            (
                Tier::Important,
                format!("Changed in the last {} days.", thresholds.recent_days),
            )
        } else if is_file && category == Category::Installers && age >= thresholds.old_installer_days {
            (
                Tier::Review,
                "Old installer in Downloads. You have probably already run it.".into(),
            )
        } else if is_file
            && node.size >= thresholds.large_file_mb * 1024 * 1024
            && untouched >= thresholds.stale_days
        {
            (
                Tier::Review,
                format!(
                    "Over {} MB and not touched for {}+ days.",
                    thresholds.large_file_mb, thresholds.stale_days
                ),
            )
        } else if is_file && category == Category::Logs && age >= thresholds.old_log_days {
            (Tier::Review, "Old log file.".into())
        } else if let Some(rule) = rule {
            (rule.tier, rule.reason.clone())
        } else {
            (
                Tier::Important,
                "No rule marks this as junk, so it is treated as yours.".into(),
            )
        };

        Decision {
            tier,
            category,
            reason: self.intern(&reason),
            flags,
        }
    }

    fn store(&mut self, id: u32, decision: &Decision) {
        let index = id as usize;
        self.out.tier[index] = decision.tier;
        self.out.category[index] = decision.category;
        self.out.reason[index] = decision.reason;
        self.out.flags[index] = decision.flags;
    }

    /// Classifies everything inside the folder `id` and returns the most
    /// protective tier found, plus whether a keep-this-folder flag lies below.
    fn visit_dir(&mut self, id: u32, context: &Context, path: &mut String) -> (Option<Tier>, bool) {
        let tree = self.tree;
        let children: Vec<(u32, &Node)> = tree.children(id).collect();

        // Facts about this folder that its children need.
        let mut has_git = context.in_repo;
        let mut newest_ms = 0i64;
        let mut junk_candidates = false;
        for (_, child) in &children {
            if child.kind == NodeKind::Dir || child.kind == NodeKind::Link {
                if child.name.eq_ignore_ascii_case(".git") {
                    has_git = true;
                }
                if self.rules.dev_junk.contains_key(&child.name.to_lowercase()) {
                    junk_candidates = true;
                    continue;
                }
            } else if child.name.eq_ignore_ascii_case(".git") {
                has_git = true;
            }
            newest_ms = newest_ms.max(child.modified_ms);
        }
        let sibling_names: HashSet<String> = if junk_candidates {
            children.iter().map(|(_, child)| child.name.to_lowercase()).collect()
        } else {
            HashSet::new()
        };
        let parent_is_drive_root = path.len() <= 3;
        let check_file_exclusions = self.exclusion_parents.contains(path.as_str());

        let mut own = context.clone();
        own.in_repo = has_git;
        let context = &own;

        let mut most_protective: Option<Tier> = None;
        let mut keep_below = false;

        for (child_id, child) in children {
            let name_lower = child.name.to_lowercase();
            let (active, completed) = if context.active.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                self.advance(&context.active, &name_lower)
            };

            let base_len = path.len();
            if !path.ends_with('\\') {
                path.push('\\');
            }
            path.push_str(&name_lower);

            let tier = match child.kind {
                NodeKind::File => {
                    let guarded = context.guarded.or_else(|| {
                        (parent_is_drive_root
                            || name_lower.starts_with("ntuser.dat")
                            || name_lower.starts_with("usrclass.dat"))
                        .then(|| guard::protected_reason_lower(path))
                        .flatten()
                    });
                    let excluded = context.excluded
                        || (check_file_exclusions && self.exclusions.contains(path.as_str()));
                    let decision = self.decide(child, context, &completed, guarded, excluded);
                    self.store(child_id, &decision);
                    let bucket = &mut self.out.totals.by_tier[decision.tier as usize];
                    bucket.bytes += child.size;
                    bucket.files += 1;
                    let bucket = &mut self.out.totals.by_category[decision.category as usize]
                        [decision.tier as usize];
                    bucket.bytes += child.size;
                    bucket.files += 1;
                    decision.tier
                }
                NodeKind::Link => {
                    let reason = self.intern("A link to another location. DiskSage never follows or deletes links.");
                    self.store(
                        child_id,
                        &Decision { tier: Tier::Important, category: Category::Other, reason, flags: 0 },
                    );
                    Tier::Important
                }
                NodeKind::Denied => {
                    let reason = self.intern("Windows did not allow DiskSage to read this folder.");
                    self.store(
                        child_id,
                        &Decision { tier: Tier::Critical, category: Category::System, reason, flags: FLAG_GUARDED },
                    );
                    Tier::Critical
                }
                NodeKind::Dir => {
                    let raw_guard = guard::protected_reason_lower(path)
                        .filter(|&reason| reason != guard::REASON_CONTAINS);
                    // "Keep this folder" protects the folder, not its contents.
                    let keep_only = raw_guard.is_some_and(|reason| {
                        reason == guard::REASON_KEEP_FOLDER || reason == guard::REASON_PROFILE
                    });
                    let guarded = raw_guard.filter(|_| !keep_only);
                    let mut child_context = Context {
                        active,
                        matched: context.matched.clone(),
                        junk_project_ms: context.junk_project_ms,
                        in_repo: has_git,
                        guarded,
                        excluded: context.excluded || self.is_excluded_dir(path),
                    };
                    child_context.matched.extend(completed.iter().copied());

                    let decisive_rule = self
                        .applicable_rule(&child_context.matched, &[], child)
                        .map(|index| &self.rules.rules[index as usize])
                        .is_some_and(|rule| !rule.soft);
                    if child_context.junk_project_ms.is_none()
                        && !decisive_rule
                        && let Some(markers) = self.rules.dev_junk.get(&name_lower)
                        && (markers.is_empty() || markers.iter().any(|m| sibling_names.contains(m)))
                    {
                        child_context.junk_project_ms = Some(newest_ms);
                    }

                    let mut decision =
                        self.decide(child, &child_context, &[], guarded, child_context.excluded);
                    let keep_self = keep_only
                        || completed
                            .iter()
                            .any(|&index| self.rules.rules[index as usize].contents_only);
                    let (inner, inner_keep) = self.visit_dir(child_id, &child_context, path);
                    if let Some(inner) = inner
                        && decision.flags & (FLAG_MANAGED | FLAG_GUARDED) == 0
                        && inner != decision.tier
                    {
                        decision.tier = inner;
                        let text = match decision.tier {
                            Tier::Critical => "Contains items that must never be deleted.",
                            Tier::Important => "Contains your data or data programs need.",
                            Tier::Review => "Contains items that need your review before deleting.",
                            Tier::Safe => "Everything inside is junk that is safe to clean.",
                        };
                        decision.reason = self.intern(text);
                    }
                    if keep_self || inner_keep {
                        decision.flags |= FLAG_KEEP;
                        keep_below = true;
                    }
                    self.store(child_id, &decision);
                    decision.tier
                }
            };

            most_protective = Some(most_protective.map_or(tier, |current| current.min(tier)));
            path.truncate(base_len);
        }

        (most_protective, keep_below)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::tree::TmpNode;

    const NOW: i64 = 1_800_000_000_000;
    const MB: u64 = 1024 * 1024;

    fn days_ago(days: i64) -> i64 {
        NOW - days * DAY_MS
    }

    fn file(name: &str, size: u64, age_days: i64) -> TmpNode {
        TmpNode::leaf(name, NodeKind::File, size, size, days_ago(age_days))
    }

    fn dir(name: &str, children: Vec<TmpNode>) -> TmpNode {
        TmpNode::dir(name, days_ago(400), children)
    }

    fn test_rules() -> CompiledRules {
        CompiledRules::from_json(
            r#"{
              "pathRules": [
                { "id": "sys", "tier": "critical", "category": "system", "reason": "system", "paths": ["Q:\\Sys"] },
                { "id": "sys-temp", "tier": "safe", "category": "temp", "reason": "temp", "contentsOnly": true, "minAgeDays": 1, "paths": ["Q:\\Sys\\Temp"] },
                { "id": "cache", "tier": "safe", "category": "caches", "reason": "cache", "contentsOnly": true, "paths": ["Q:\\Apps\\*\\Cache"] },
                { "id": "docs", "tier": "important", "category": "userDocs", "reason": "docs", "soft": true, "paths": ["Q:\\Docs"] },
                { "id": "dl", "tier": "important", "category": "userDocs", "reason": "downloads", "soft": true, "installersHere": true, "paths": ["Q:\\Downloads"] }
              ],
              "devJunk": [ { "dir": "node_modules" }, { "dir": "target", "markers": ["Cargo.toml"] } ],
              "extensions": { "media": ["mp4"], "installers": ["exe"], "logs": ["log"], "crashDumps": ["dmp"] }
            }"#,
        )
        .unwrap()
    }

    struct Fixture {
        tree: ScanTree,
        class: Classification,
    }

    impl Fixture {
        fn new(root: TmpNode, exclusions: &[String]) -> Self {
            let tree = ScanTree::from_tmp(root);
            let class = classify(&tree, &test_rules(), exclusions, NOW);
            Self { tree, class }
        }

        fn find(&self, path: &str) -> u32 {
            (0..self.tree.len() as u32)
                .find(|&id| self.tree.path_of(id).unwrap().eq_ignore_ascii_case(path))
                .unwrap_or_else(|| panic!("{path} not in tree"))
        }

        fn tier(&self, path: &str) -> Tier {
            self.class.tier[self.find(path) as usize]
        }

        fn category(&self, path: &str) -> Category {
            self.class.category[self.find(path) as usize]
        }
    }

    fn sample() -> TmpNode {
        dir(
            "Q:\\",
            vec![
                dir(
                    "Sys",
                    vec![
                        file("kernel.dll", MB, 500),
                        dir("Temp", vec![file("old.tmp", MB, 10), file("fresh.tmp", MB, 0)]),
                    ],
                ),
                dir(
                    "Apps",
                    vec![dir(
                        "Browser",
                        vec![dir("Cache", vec![dir("data", vec![file("f_0001", MB, 3)])]), file("settings.json", 10, 400)],
                    )],
                ),
                dir(
                    "Docs",
                    vec![
                        file("thesis.docx", MB, 400),
                        file("huge-old.mp4", 800 * MB, 400),
                        file("huge-new.mp4", 800 * MB, 2),
                        dir(
                            "oldproj",
                            vec![
                                TmpNode::leaf("Cargo.toml", NodeKind::File, 100, 100, days_ago(200)),
                                dir("target", vec![file("app.exe", 50 * MB, 200)]),
                                dir("node_modules", vec![file("x.js", MB, 200)]),
                            ],
                        ),
                        dir(
                            "liveproj",
                            vec![
                                TmpNode::leaf("Cargo.toml", NodeKind::File, 100, 100, days_ago(2)),
                                dir("target", vec![file("app.exe", 50 * MB, 2)]),
                            ],
                        ),
                        dir("notrust", vec![dir("target", vec![file("data.bin", MB, 400)])]),
                        dir("repo", vec![dir(".git", vec![file("HEAD", 10, 400)]), file("main.rs", 100, 400)]),
                    ],
                ),
                dir(
                    "Downloads",
                    vec![file("setup-old.exe", 90 * MB, 100), file("setup-new.exe", 90 * MB, 1)],
                ),
                dir("Misc", vec![file("crash.dmp", MB, 50), file("app.log", MB, 60), file("tool.exe", MB, 400)]),
                file("pagefile.sys", 4096 * MB, 0),
            ],
        )
    }

    #[test]
    fn deepest_path_rule_wins_and_age_limits_apply() {
        let f = Fixture::new(sample(), &[]);
        assert_eq!(f.tier("Q:\\Sys\\kernel.dll"), Tier::Critical);
        assert_eq!(f.tier("Q:\\Sys\\Temp\\old.tmp"), Tier::Safe);
        assert_eq!(f.category("Q:\\Sys\\Temp\\old.tmp"), Category::Temp);
        // Too new for the temp rule: falls back to the enclosing rule.
        assert_eq!(f.tier("Q:\\Sys\\Temp\\fresh.tmp"), Tier::Critical);
        assert_eq!(f.tier("Q:\\Apps\\Browser\\Cache\\data\\f_0001"), Tier::Safe);
        assert_eq!(f.tier("Q:\\Apps\\Browser\\settings.json"), Tier::Important);
    }

    #[test]
    fn folders_are_as_important_as_their_most_important_item() {
        let f = Fixture::new(sample(), &[]);
        assert_eq!(f.tier("Q:\\Sys"), Tier::Critical);
        assert_eq!(f.tier("Q:\\Sys\\Temp"), Tier::Critical);
        assert_eq!(f.tier("Q:\\Apps\\Browser\\Cache"), Tier::Safe);
        assert_eq!(f.tier("Q:\\Apps\\Browser\\Cache\\data"), Tier::Safe);
        assert_eq!(f.tier("Q:\\Apps\\Browser"), Tier::Important);
    }

    #[test]
    fn keep_flag_marks_rule_roots_and_their_ancestors() {
        let f = Fixture::new(sample(), &[]);
        let cache = f.find("Q:\\Apps\\Browser\\Cache");
        let data = f.find("Q:\\Apps\\Browser\\Cache\\data");
        assert!(f.class.has_flag(cache, FLAG_KEEP));
        assert!(f.class.has_flag(cache, FLAG_UNDER_SAFE_RULE));
        assert!(!f.class.has_flag(data, FLAG_KEEP));
        assert!(f.class.has_flag(data, FLAG_UNDER_SAFE_RULE));
        assert!(f.class.has_flag(f.find("Q:\\Apps\\Browser"), FLAG_KEEP));
    }

    #[test]
    fn user_files_follow_age_and_size_heuristics() {
        let f = Fixture::new(sample(), &[]);
        assert_eq!(f.tier("Q:\\Docs\\thesis.docx"), Tier::Important);
        assert_eq!(f.tier("Q:\\Docs\\huge-old.mp4"), Tier::Review);
        assert_eq!(f.category("Q:\\Docs\\huge-old.mp4"), Category::Media);
        assert_eq!(f.tier("Q:\\Docs\\huge-new.mp4"), Tier::Important);
        assert_eq!(f.tier("Q:\\Downloads\\setup-old.exe"), Tier::Review);
        assert_eq!(f.category("Q:\\Downloads\\setup-old.exe"), Category::Installers);
        assert_eq!(f.tier("Q:\\Downloads\\setup-new.exe"), Tier::Important);
        // An .exe outside Downloads is not an "installer".
        assert_eq!(f.category("Q:\\Misc\\tool.exe"), Category::Other);
        assert_eq!(f.tier("Q:\\Misc\\crash.dmp"), Tier::Review);
        assert_eq!(f.tier("Q:\\Misc\\app.log"), Tier::Review);
    }

    #[test]
    fn dev_junk_depends_on_markers_and_project_activity() {
        let f = Fixture::new(sample(), &[]);
        assert_eq!(f.category("Q:\\Docs\\oldproj\\target\\app.exe"), Category::DevJunk);
        assert_eq!(f.tier("Q:\\Docs\\oldproj\\target\\app.exe"), Tier::Review);
        assert_eq!(f.tier("Q:\\Docs\\oldproj\\node_modules\\x.js"), Tier::Review);
        assert_eq!(f.tier("Q:\\Docs\\liveproj\\target\\app.exe"), Tier::Important);
        assert_eq!(f.category("Q:\\Docs\\liveproj\\target\\app.exe"), Category::DevJunk);
        // "target" without Cargo.toml beside it is just a folder.
        assert_ne!(f.category("Q:\\Docs\\notrust\\target\\data.bin"), Category::DevJunk);
    }

    #[test]
    fn git_repositories_are_important() {
        let f = Fixture::new(sample(), &[]);
        assert_eq!(f.tier("Q:\\Docs\\repo\\main.rs"), Tier::Important);
        assert!(f.class.reason_of(f.find("Q:\\Docs\\repo\\main.rs")).contains("git"));
    }

    #[test]
    fn guard_overrides_rules_for_system_files() {
        let f = Fixture::new(sample(), &[]);
        let id = f.find("Q:\\pagefile.sys");
        assert_eq!(f.class.tier[id as usize], Tier::Critical);
        assert!(f.class.has_flag(id, FLAG_GUARDED));
    }

    #[test]
    fn exclusions_force_important() {
        let f = Fixture::new(sample(), &["Q:\\Apps\\Browser\\Cache\\data".to_string(), "Q:\\Misc\\crash.dmp".to_string()]);
        assert_eq!(f.tier("Q:\\Apps\\Browser\\Cache\\data\\f_0001"), Tier::Important);
        assert_eq!(f.tier("Q:\\Misc\\crash.dmp"), Tier::Important);
        assert_eq!(f.tier("Q:\\Misc\\app.log"), Tier::Review);
    }

    #[test]
    fn totals_add_up_to_the_tree() {
        let f = Fixture::new(sample(), &[]);
        let bytes: u64 = f.class.totals.by_tier.iter().map(|bucket| bucket.bytes).sum();
        let files: u64 = f.class.totals.by_tier.iter().map(|bucket| bucket.files).sum();
        assert_eq!(bytes, f.tree.root().size);
        assert_eq!(files, f.tree.root().files);
        let by_category: u64 = f.class.totals.by_category.iter().flatten().map(|bucket| bucket.bytes).sum();
        assert_eq!(by_category, bytes);
    }

    #[test]
    fn scanning_a_subfolder_still_matches_rules_above_it() {
        let tree = ScanTree::from_tmp(dir("Q:\\Sys\\Temp", vec![file("old.tmp", MB, 10)]));
        let class = classify(&tree, &test_rules(), &[], NOW);
        assert_eq!(class.tier[1], Tier::Safe);
    }
}
