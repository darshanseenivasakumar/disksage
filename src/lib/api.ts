// Typed wrappers around the Rust commands in src-tauri/src/commands.rs.
import { Channel, invoke } from "@tauri-apps/api/core";

export type Tier = "critical" | "important" | "review" | "safe";
export type Category =
  | "system" | "programFiles" | "userDocs" | "media" | "archives" | "installers" | "devJunk"
  | "caches" | "temp" | "logs" | "crashDumps" | "recycleBin" | "duplicates" | "other";

export interface AppInfo {
  version: string;
  elevated: boolean;
  dataDir: string;
  rulesPath: string;
  logsDir: string;
  rulesError: string | null;
  hasScan: boolean;
  startPage: string | null;
}

export interface DriveInfo {
  path: string;
  label: string;
  total: number;
  free: number;
  used: number;
  removable: boolean;
}

export interface ScanSummary {
  rootPath: string;
  size: number;
  logicalSize: number;
  files: number;
  dirs: number;
  deniedCount: number;
  skippedLinks: number;
  elapsedMs: number;
  driveUsed: number | null;
  unaccounted: number | null;
}

export interface ScanProgressData {
  files: number;
  dirs: number;
  bytes: number;
  filesPerSec: number;
  elapsedMs: number;
  currentPath: string;
}

export type ScanEvent =
  | { event: "progress"; data: ScanProgressData }
  | { event: "finished"; data: { summary: ScanSummary } }
  | { event: "cancelled" }
  | { event: "failed"; data: { message: string } };

export type RowKind = "file" | "dir" | "link" | "denied" | "unaccounted" | "more";

export interface NodeRow {
  id: number;
  name: string;
  kind: RowKind;
  size: number;
  logicalSize: number;
  files: number;
  percent: number;
  hasChildren: boolean;
  modifiedMs: number;
  tier: Tier | null;
  category: Category | null;
}

export interface Overview {
  summary: ScanSummary;
  cachedMs: number | null;
  tiers: { tier: Tier; bytes: number; files: number }[];
  categories: { category: Category; bytes: number; files: number; byTier: number[] }[];
  topFolders: { id: number; path: string; size: number; files: number; tier: Tier }[];
  cleanableBytes: number;
}

export interface FileQuery {
  under?: number;
  tiers?: Tier[];
  categories?: Category[];
  minSize?: number;
  maxSize?: number;
  olderThanDays?: number;
  newerThanDays?: number;
  extensions?: string[];
  nameContains?: string;
  sort?: "size" | "name" | "modified";
  ascending?: boolean;
  limit?: number;
}

export interface FileRow {
  id: number;
  name: string;
  path: string;
  size: number;
  logicalSize: number;
  modifiedMs: number;
  accessedMs: number;
  tier: Tier;
  category: Category;
}

export interface QueryResult {
  rows: FileRow[];
  totalCount: number;
  totalBytes: number;
}

export interface Explanation {
  id: number;
  path: string;
  kind: RowKind;
  tier: Tier;
  category: Category;
  reason: string;
  size: number;
  logicalSize: number;
  files: number;
  modifiedMs: number;
  accessedMs: number;
  protected: string | null;
  locked: boolean;
  lockOwners: string[];
  deletable: boolean;
}

export interface ScanIssues {
  denied: { path: string; reason: string }[];
  skippedLinks: string[];
}

export interface Settings {
  dryRun: boolean;
  exclusions: string[];
  minDuplicateMb: number;
  autoCleanTarget: string;
}

export type ItemStatus = "ready" | "protected" | "locked" | "link" | "missing" | "excluded";

export interface PlanItem {
  path: string;
  size: number;
  files: number;
  isDir: boolean;
  category: string;
  reason: string;
  status: ItemStatus;
  detail: string;
}

export interface Plan {
  id: string;
  source: string;
  createdMs: number;
  items: PlanItem[];
  readyBytes: number;
  readyFiles: number;
  readyCount: number;
  blockedCount: number;
}

export type Mode = "recycle" | "permanent";
export type Outcome = "deleted" | "wouldDelete" | "skipped" | "failed";

export interface Report {
  planId: string;
  source: string;
  mode: Mode;
  dryRun: boolean;
  startedMs: number;
  finishedMs: number;
  freedBytes: number;
  deletedCount: number;
  skippedCount: number;
  failedCount: number;
  cancelled: boolean;
  undone: boolean;
  logPath: string;
  entries: { path: string; size: number; outcome: Outcome; detail: string }[];
}

export interface ReportSummary {
  startedMs: number;
  source: string;
  mode: Mode;
  dryRun: boolean;
  freedBytes: number;
  deletedCount: number;
  failedCount: number;
  skippedCount: number;
  undone: boolean;
  undoable: boolean;
  logPath: string;
}

export interface UndoReport {
  restored: number;
  expected: number;
  messages: string[];
}

export interface DupeGroup {
  hash: string;
  size: number;
  wasted: number;
  files: { path: string; modifiedMs: number; keep: boolean }[];
}

export interface DupeProgress {
  stage: string;
  done: number;
  total: number;
}

function channel<T>(onMessage: (message: T) => void) {
  const created = new Channel<T>();
  created.onmessage = onMessage;
  return created;
}

export const api = {
  appInfo: () => invoke<AppInfo>("app_info"),
  listDrives: () => invoke<DriveInfo[]>("list_drives"),
  reveal: (path: string) => invoke<void>("reveal", { path }),

  /** Resolves once the scan has finished, failed, or been cancelled. */
  startScan: (path: string, onEvent: (event: ScanEvent) => void) =>
    invoke<void>("start_scan", { path, onEvent: channel(onEvent) }),
  cancelScan: () => invoke<void>("cancel_scan"),
  loadCachedScan: () => invoke<ScanSummary | null>("load_cached_scan"),
  getOverview: () => invoke<Overview>("get_overview"),
  getChildren: (id: number) => invoke<NodeRow[]>("get_children", { id }),
  getScanIssues: () => invoke<ScanIssues>("get_scan_issues"),
  queryFiles: (query: FileQuery) => invoke<QueryResult>("query_files", { query }),
  explain: (id: number) => invoke<Explanation>("explain", { id }),

  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  addExclusion: (path: string) => invoke<Settings>("add_exclusion", { path }),
  reloadRules: () => invoke<string | null>("reload_rules"),
  openRulesFile: () => invoke<void>("open_rules_file"),

  planSafeCleanup: (categories: Category[]) => invoke<Plan>("plan_safe_cleanup", { categories }),
  previewCleanup: (ids: number[], paths: string[], source: string) =>
    invoke<Plan>("preview_cleanup", { ids, paths, source }),
  executeCleanup: (
    planId: string,
    mode: Mode,
    confirmation: string,
    onEvent: (progress: { done: number; total: number; currentPath: string }) => void,
  ) => invoke<Report>("execute_cleanup", { planId, mode, confirmation, onEvent: channel(onEvent) }),
  cancelCleanup: () => invoke<void>("cancel_cleanup"),
  listCleanups: () => invoke<ReportSummary[]>("list_cleanups"),
  undoLastCleanup: () => invoke<UndoReport>("undo_last_cleanup"),
  recycleBinInfo: () => invoke<{ bytes: number; items: number }>("recycle_bin_info"),
  emptyRecycleBin: (confirmation: string) =>
    invoke<{ bytes: number; items: number }>("empty_recycle_bin", { confirmation }),

  findDuplicates: (onEvent: (progress: DupeProgress) => void) =>
    invoke<DupeGroup[]>("find_duplicates", { onEvent: channel(onEvent) }),
  cancelDuplicates: () => invoke<void>("cancel_duplicates"),

  restartAsAdmin: () => invoke<void>("restart_as_admin"),
  dismAnalyze: (onLine: (line: string) => void) =>
    invoke<number>("dism_analyze", { onLine: channel(onLine) }),
  dismCleanup: (onLine: (line: string) => void) =>
    invoke<number>("dism_cleanup", { onLine: channel(onLine) }),
  windowsOldInfo: () => invoke<{ path: string; exists: boolean }>("windows_old_info"),
  openDiskCleanup: () => invoke<void>("open_disk_cleanup"),
  getSchedule: () => invoke<boolean>("get_schedule"),
  setSchedule: (enabled: boolean) => invoke<boolean>("set_schedule", { enabled }),
};
