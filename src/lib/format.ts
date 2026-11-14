import type { Category, Tier } from "./api";

const UNITS = ["B", "KB", "MB", "GB", "TB"];

/** 1536 -> "1.5 KB". Uses 1024 steps, the same as Windows Explorer. */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const unit = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), UNITS.length - 1);
  const value = bytes / 1024 ** unit;
  const digits = unit === 0 || value >= 100 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(digits)} ${UNITS[unit]}`;
}

const numberFormat = new Intl.NumberFormat();

export function formatCount(value: number): string {
  return numberFormat.format(value);
}

const dateFormat = new Intl.DateTimeFormat(undefined, {
  year: "numeric",
  month: "short",
  day: "numeric",
});
const dateTimeFormat = new Intl.DateTimeFormat(undefined, {
  year: "numeric",
  month: "short",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
});

export function formatDate(unixMs: number): string {
  return unixMs > 0 ? dateFormat.format(unixMs) : "";
}

export function formatDateTime(unixMs: number): string {
  return unixMs > 0 ? dateTimeFormat.format(unixMs) : "";
}

export function formatDuration(ms: number): string {
  if (ms < 1000) return `${ms} ms`;
  const seconds = ms / 1000;
  if (seconds < 60) return `${seconds.toFixed(1)} s`;
  return `${Math.floor(seconds / 60)} min ${Math.round(seconds % 60)} s`;
}

export const TIERS: Tier[] = ["critical", "important", "review", "safe"];

export const TIER_INFO: Record<
  Tier,
  { label: string; hint: string; text: string; bg: string; soft: string; hex: string }
> = {
  critical: {
    label: "Critical",
    hint: "Windows and installed programs. Cannot be deleted here.",
    text: "text-rose-300",
    bg: "bg-rose-500",
    soft: "bg-rose-500/15 border-rose-500/40",
    hex: "#f43f5e",
  },
  important: {
    label: "Important",
    hint: "Your data and app data. Deleted only by hand, with a confirmation.",
    text: "text-orange-300",
    bg: "bg-orange-400",
    soft: "bg-orange-400/15 border-orange-400/40",
    hex: "#fb923c",
  },
  review: {
    label: "Review",
    hint: "Probably safe, but needs a human look first.",
    text: "text-yellow-200",
    bg: "bg-yellow-300",
    soft: "bg-yellow-300/15 border-yellow-300/40",
    hex: "#fde047",
  },
  safe: {
    label: "Safe",
    hint: "Junk that can be cleaned: temp files and caches.",
    text: "text-emerald-300",
    bg: "bg-emerald-400",
    soft: "bg-emerald-400/15 border-emerald-400/40",
    hex: "#34d399",
  },
};

export const CATEGORY_LABEL: Record<Category, string> = {
  system: "System",
  programFiles: "Programs & app data",
  userDocs: "User documents",
  media: "Media",
  archives: "Archives",
  installers: "Installers",
  devJunk: "Dev junk",
  caches: "Caches",
  temp: "Temp",
  logs: "Logs",
  crashDumps: "Crash dumps",
  recycleBin: "Recycle Bin",
  duplicates: "Duplicates",
  other: "Other",
};

export function categoryLabel(key: string): string {
  return (CATEGORY_LABEL as Record<string, string>)[key] ?? key;
}

/** "C:\a\b\c.txt" -> ["C:\a\b", "c.txt"] */
export function splitPath(path: string): [string, string] {
  const index = path.lastIndexOf("\\");
  return index < 0 ? ["", path] : [path.slice(0, index), path.slice(index + 1)];
}
