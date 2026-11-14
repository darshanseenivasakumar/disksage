import type { ScanProgressData } from "../lib/api";
import { formatBytes, formatCount, formatDuration } from "../lib/format";

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div className="min-w-24">
      <div className="text-[11px] uppercase tracking-wide text-zinc-500">{label}</div>
      <div className="text-base font-semibold tabular-nums text-zinc-100">{value}</div>
    </div>
  );
}

export function ScanProgress({ progress }: { progress: ScanProgressData | null }) {
  return (
    <div className="rounded-lg border border-zinc-800 bg-zinc-900 px-4 py-3">
      <div className="flex items-center gap-8">
        <div className="h-4 w-4 animate-spin rounded-full border-2 border-zinc-700 border-t-teal-400" />
        <Stat label="Files" value={formatCount(progress?.files ?? 0)} />
        <Stat label="Folders" value={formatCount(progress?.dirs ?? 0)} />
        <Stat label="Files / sec" value={formatCount(progress?.filesPerSec ?? 0)} />
        <Stat label="Scanned" value={formatBytes(progress?.bytes ?? 0)} />
        <Stat label="Elapsed" value={formatDuration(progress?.elapsedMs ?? 0)} />
      </div>
      <div className="mt-2 truncate font-mono text-[11px] text-zinc-500">
        {progress?.currentPath || "Starting…"}
      </div>
    </div>
  );
}
