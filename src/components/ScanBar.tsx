// Drive picker, scan controls and live progress. Shown on Dashboard and Explorer.
import { open } from "@tauri-apps/plugin-dialog";
import type { DriveInfo } from "../lib/api";
import { formatBytes, formatDateTime } from "../lib/format";
import { useStore } from "../store";
import { ScanProgress } from "./ScanProgress";
import { Button } from "./ui";

function DriveCard({
  drive,
  selected,
  disabled,
  onSelect,
}: {
  drive: DriveInfo;
  selected: boolean;
  disabled: boolean;
  onSelect: () => void;
}) {
  const usedPercent = drive.total > 0 ? (drive.used / drive.total) * 100 : 0;
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onSelect}
      className={`w-56 rounded-lg border px-3 py-2 text-left transition-colors disabled:opacity-50 ${
        selected ? "border-teal-500/70 bg-teal-500/10" : "border-zinc-800 bg-zinc-900 hover:border-zinc-600"
      }`}
    >
      <div className="flex items-baseline justify-between">
        <span className="font-semibold text-zinc-100">
          {drive.path.slice(0, 2)}{" "}
          {drive.label && <span className="font-normal text-zinc-400">{drive.label}</span>}
        </span>
        <span className="text-[11px] text-zinc-500">{usedPercent.toFixed(0)}% used</span>
      </div>
      <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-zinc-800">
        <div
          className={`h-full rounded-full ${usedPercent > 90 ? "bg-rose-500" : "bg-teal-500"}`}
          style={{ width: `${usedPercent}%` }}
        />
      </div>
      <div className="mt-1.5 text-[11px] text-zinc-400">
        {formatBytes(drive.free)} free of {formatBytes(drive.total)}
      </div>
    </button>
  );
}

export function ScanBar() {
  const { drives, target, setTarget, status, progress, overview, scan, cancelScan } = useStore();
  const scanning = status === "scanning";

  const chooseFolder = async () => {
    const picked = await open({ directory: true, title: "Choose a folder to scan" });
    if (typeof picked === "string") setTarget(picked);
  };

  const scanned = overview?.summary.rootPath;
  const stale = overview?.cachedMs;

  return (
    <div className="flex shrink-0 flex-col gap-3">
      <div className="flex flex-wrap items-stretch gap-3">
        {drives.map((drive) => (
          <DriveCard
            key={drive.path}
            drive={drive}
            selected={target === drive.path}
            disabled={scanning}
            onSelect={() => setTarget(drive.path)}
          />
        ))}
      </div>
      <div className="flex items-center gap-2">
        <div className="min-w-0 flex-1 truncate rounded-md border border-zinc-800 bg-zinc-900 px-3 py-2 font-mono text-xs text-zinc-300">
          {target || "No drive or folder selected"}
        </div>
        <Button onClick={chooseFolder} disabled={scanning} className="py-2">
          Choose folder…
        </Button>
        {scanning ? (
          <Button kind="danger" onClick={cancelScan} className="px-4 py-2">
            Cancel
          </Button>
        ) : (
          <Button kind="primary" onClick={() => void scan()} disabled={!target || status === "loading"} className="px-5 py-2">
            {scanned && scanned === target ? "Rescan" : "Scan"}
          </Button>
        )}
      </div>
      {scanning && <ScanProgress progress={progress} />}
      {!scanning && stale && scanned && (
        <div className="text-[12px] text-zinc-500">
          Showing the saved scan of <span className="text-zinc-300">{scanned}</span> from{" "}
          {formatDateTime(stale)}. Press Rescan for current numbers.
        </div>
      )}
    </div>
  );
}
