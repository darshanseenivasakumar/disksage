// The right-click menu, the "why this tier" dialog and the delete
// preview/confirm dialog. Mounted once in App; opened through the store.
import { useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { api, type Explanation, type ItemStatus, type Mode, type Report } from "../lib/api";
import { categoryLabel, CATEGORY_LABEL, formatBytes, formatCount, formatDate } from "../lib/format";
import { useStore } from "../store";
import { Button, Modal, TierBadge } from "./ui";

export function ContextMenu() {
  const { menu, closeMenu, showWhy, requestDelete, exclude, setMessage, overview } = useStore();

  useEffect(() => {
    if (!menu) return;
    const close = () => closeMenu();
    window.addEventListener("click", close);
    window.addEventListener("blur", close);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("click", close);
      window.removeEventListener("blur", close);
      window.removeEventListener("resize", close);
    };
  }, [menu, closeMenu]);

  if (!menu) return null;

  /** Scan rows only know their id; the path comes from the explanation. */
  const resolvePath = async () => menu.path ?? (menu.id !== undefined ? (await api.explain(menu.id)).path : "");
  const run = (action: () => Promise<unknown>) => () => void action().catch((error) => setMessage(String(error)));

  const item = "block w-full px-3 py-1.5 text-left hover:bg-zinc-800 disabled:text-zinc-600 disabled:hover:bg-transparent";
  return (
    <div
      className="fixed z-50 w-52 overflow-hidden rounded-lg border border-zinc-700 bg-zinc-900 py-1 shadow-2xl"
      style={{ left: Math.min(menu.x, window.innerWidth - 220), top: Math.min(menu.y, window.innerHeight - 170) }}
    >
      <div className="truncate border-b border-zinc-800 px-3 py-1.5 text-[11px] text-zinc-500">{menu.name}</div>
      <button type="button" className={item} onClick={run(async () => api.reveal(await resolvePath()))}>
        Open location
      </button>
      <button type="button" className={item} disabled={menu.id === undefined || !overview} onClick={() => showWhy(menu.id ?? null)}>
        Show why it has this tier
      </button>
      <button
        type="button"
        className={`${item} text-rose-300`}
        disabled={!menu.canDelete}
        title={menu.canDelete ? undefined : "Critical items cannot be deleted"}
        onClick={() =>
          void requestDelete(
            menu.id !== undefined ? { ids: [menu.id], source: "manual" } : { paths: [menu.path ?? ""], source: "manual" },
          )
        }
      >
        Delete…
      </button>
      <button type="button" className={item} onClick={run(async () => exclude(await resolvePath()))}>
        Exclude forever
      </button>
    </div>
  );
}

export function WhyDialog() {
  const { whyId, showWhy, requestDelete, exclude, setMessage, version } = useStore();
  const [data, setData] = useState<Explanation | null>(null);

  useEffect(() => {
    setData(null);
    if (whyId === null) return;
    let cancelled = false;
    api
      .explain(whyId)
      .then((next) => !cancelled && setData(next))
      .catch((error) => {
        setMessage(String(error));
        showWhy(null);
      });
    return () => {
      cancelled = true;
    };
  }, [whyId, version, setMessage, showWhy]);

  if (whyId === null) return null;
  const field = (label: string, value: string) => (
    <div className="flex gap-3">
      <div className="w-28 shrink-0 text-zinc-500">{label}</div>
      <div className="min-w-0 select-text break-words text-zinc-200">{value}</div>
    </div>
  );

  return (
    <Modal title="Why this tier" onClose={() => showWhy(null)}>
      {!data ? (
        <div className="py-6 text-center text-zinc-500">Checking…</div>
      ) : (
        <div className="flex flex-col gap-3">
          <div className="select-text break-all font-mono text-xs text-zinc-300">{data.path}</div>
          <div className="flex items-center gap-2">
            <TierBadge tier={data.tier} />
            <span className="text-zinc-400">{CATEGORY_LABEL[data.category]}</span>
          </div>
          <div className="rounded-md border border-zinc-800 bg-zinc-950 p-3 text-zinc-200">{data.reason}</div>
          <div className="flex flex-col gap-1.5">
            {field("Size on disk", formatBytes(data.size))}
            {data.kind === "dir" && field("Files inside", formatCount(data.files))}
            {field("Modified", formatDate(data.modifiedMs) || "unknown")}
            {field("Last accessed", formatDate(data.accessedMs) || "unknown")}
            {data.protected && field("Protected", data.protected)}
            {data.locked &&
              field("In use by", data.lockOwners.length ? data.lockOwners.join(", ") : "a running program")}
          </div>
          {!data.deletable && (
            <div className="rounded-md border border-rose-500/30 bg-rose-500/10 p-2 text-rose-200">
              DiskSage will not delete this.
              {data.locked ? " It is in use right now." : " It is on the protected list or managed by Windows."}
            </div>
          )}
          <div className="mt-1 flex justify-end gap-2">
            <Button onClick={() => void api.reveal(data.path).catch((error) => setMessage(String(error)))}>
              Open location
            </Button>
            <Button
              onClick={() => {
                showWhy(null);
                void exclude(data.path);
              }}
            >
              Exclude forever
            </Button>
            <Button
              kind="danger"
              disabled={!data.deletable}
              onClick={() => {
                showWhy(null);
                void requestDelete({ ids: [data.id], source: "manual" });
              }}
            >
              Delete…
            </Button>
          </div>
        </div>
      )}
    </Modal>
  );
}

const STATUS_LABEL: Record<ItemStatus, string> = {
  ready: "Will be deleted",
  protected: "Protected",
  locked: "In use",
  link: "Link",
  missing: "Already gone",
  excluded: "Excluded",
};

const CONFIRM_WORD = "DELETE";

export function CleanupDialog() {
  const { plan, openPlan, settings, setMessage } = useStore();
  const [mode, setMode] = useState<Mode>("recycle");
  const [typed, setTyped] = useState("");
  const [running, setRunning] = useState(false);
  const [progress, setProgress] = useState<{ done: number; total: number; currentPath: string } | null>(null);
  const [report, setReport] = useState<Report | null>(null);
  const [showBlocked, setShowBlocked] = useState(false);
  const scrollRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setMode("recycle");
    setTyped("");
    setRunning(false);
    setProgress(null);
    setReport(null);
    setShowBlocked(false);
  }, [plan?.id]);

  const items = useMemo(() => {
    if (!plan) return [];
    return plan.items.filter((item) => (showBlocked ? item.status !== "ready" : item.status === "ready"));
  }, [plan, showBlocked]);

  const virtualizer = useVirtualizer({
    count: report ? 0 : items.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 28,
    overscan: 10,
  });

  if (!plan) return null;
  const dryRun = settings?.dryRun ?? false;
  const canConfirm = plan.readyCount > 0 && !running && (mode === "recycle" || typed === CONFIRM_WORD);

  const confirm = async () => {
    setRunning(true);
    try {
      setReport(await api.executeCleanup(plan.id, mode, mode === "permanent" ? typed : "", setProgress));
    } catch (error) {
      setMessage(String(error));
      openPlan(null);
    } finally {
      setRunning(false);
    }
  };

  if (report) {
    const problems = report.entries.filter((entry) => entry.outcome === "failed" || entry.outcome === "skipped");
    return (
      <Modal title={report.dryRun ? "Dry run finished" : "Cleanup finished"} onClose={() => openPlan(null)} wide>
        <div className="flex flex-col gap-3">
          <div className="text-zinc-200">
            {report.dryRun ? "Would free " : "Freed "}
            <span className="text-lg font-semibold text-emerald-300">{formatBytes(report.freedBytes)}</span> from{" "}
            {formatCount(report.deletedCount)} items
            {report.dryRun
              ? ". Dry-run mode is on, so nothing was deleted."
              : report.mode === "recycle"
                ? ", now in the Recycle Bin. Undo is on the Cleanup page."
                : ", permanently."}
            {report.cancelled && " The run was cancelled part-way."}
          </div>
          {problems.length > 0 && (
            <>
              <div className="text-amber-300">
                {formatCount(report.failedCount)} could not be deleted, {formatCount(report.skippedCount)} skipped:
              </div>
              <div className="max-h-64 select-text overflow-auto rounded-md border border-zinc-800 bg-zinc-950 p-2 font-mono text-[11px]">
                {problems.slice(0, 500).map((entry) => (
                  <div key={entry.path} className="truncate text-zinc-300" title={`${entry.path}\n${entry.detail}`}>
                    {entry.path} <span className="text-zinc-500">· {entry.detail}</span>
                  </div>
                ))}
              </div>
            </>
          )}
          <div className="select-text text-[11px] text-zinc-500">Log: {report.logPath}</div>
          {!report.dryRun && (
            <div className="text-[12px] text-zinc-500">Rescan to see the updated sizes.</div>
          )}
          <div className="flex justify-end">
            <Button kind="primary" onClick={() => openPlan(null)}>
              Done
            </Button>
          </div>
        </div>
      </Modal>
    );
  }

  return (
    <Modal title="Review before deleting" onClose={() => !running && openPlan(null)} wide>
      <div className="flex min-h-0 flex-1 flex-col gap-3">
        <div className="flex flex-wrap items-baseline gap-x-6 gap-y-1">
          <span className="text-zinc-200">
            <span className="text-lg font-semibold text-emerald-300">{formatBytes(plan.readyBytes)}</span> in{" "}
            {formatCount(plan.readyCount)} items will be deleted
          </span>
          {plan.blockedCount > 0 && (
            <button
              type="button"
              className="text-amber-300 underline decoration-dotted underline-offset-2"
              onClick={() => setShowBlocked(!showBlocked)}
            >
              {showBlocked
                ? "Show what will be deleted"
                : `${formatCount(plan.blockedCount)} will be left alone (protected, in use, or links)`}
            </button>
          )}
        </div>
        {dryRun && (
          <div className="rounded-md border border-sky-500/30 bg-sky-500/10 px-3 py-2 text-sky-200">
            Dry-run mode is on (Settings). Confirming runs every check and writes a log, but deletes nothing.
          </div>
        )}

        <div ref={scrollRef} className="h-72 shrink-0 overflow-auto rounded-md border border-zinc-800 bg-zinc-950">
          <div className="relative" style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((row) => {
              const item = items[row.index];
              return (
                <div
                  key={item.path}
                  className="absolute left-0 flex w-full items-center gap-3 px-3 text-[12px]"
                  style={{ height: 28, transform: `translateY(${row.start}px)` }}
                  title={`${item.path}\n${item.reason}${item.detail ? `\n${item.detail}` : ""}`}
                >
                  <span className="w-20 shrink-0 text-right tabular-nums text-zinc-300">{formatBytes(item.size)}</span>
                  <span className="w-28 shrink-0 truncate text-zinc-500">{categoryLabel(item.category)}</span>
                  <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-zinc-300">
                    {item.isDir ? "📁 " : ""}
                    {item.path}
                  </span>
                  {item.status !== "ready" && (
                    <span className="shrink-0 text-amber-300">
                      {STATUS_LABEL[item.status]}
                      {item.detail ? `: ${item.detail}` : ""}
                    </span>
                  )}
                </div>
              );
            })}
          </div>
          {items.length === 0 && <div className="p-6 text-center text-zinc-600">Nothing in this list.</div>}
        </div>

        {running ? (
          <div className="flex items-center gap-3">
            <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-zinc-800">
              <div
                className="h-full rounded-full bg-teal-500 transition-all"
                style={{ width: `${progress && progress.total ? (progress.done / progress.total) * 100 : 3}%` }}
              />
            </div>
            <span className="w-40 truncate text-right text-[11px] text-zinc-500">
              {progress ? `${formatCount(progress.done)} / ${formatCount(progress.total)}` : "Starting…"}
            </span>
            <Button kind="danger" onClick={() => void api.cancelCleanup()}>
              Stop
            </Button>
          </div>
        ) : (
          <>
            <div className="flex flex-col gap-2">
              <label className="flex cursor-pointer items-start gap-2">
                <input type="radio" className="mt-0.5 accent-teal-500" checked={mode === "recycle"} onChange={() => setMode("recycle")} />
                <span>
                  <span className="text-zinc-100">Move to the Recycle Bin</span>
                  <span className="block text-[12px] text-zinc-500">Can be undone from the Cleanup page until the bin is emptied.</span>
                </span>
              </label>
              <label className="flex cursor-pointer items-start gap-2">
                <input type="radio" className="mt-0.5 accent-rose-500" checked={mode === "permanent"} onChange={() => setMode("permanent")} />
                <span>
                  <span className="text-zinc-100">Delete permanently</span>
                  <span className="block text-[12px] text-zinc-500">Cannot be undone. Frees the space immediately.</span>
                </span>
              </label>
              {mode === "permanent" && (
                <input
                  autoFocus
                  className="w-64 rounded-md border border-rose-500/50 bg-zinc-950 px-2 py-1.5 text-zinc-100 outline-none"
                  placeholder={`Type ${CONFIRM_WORD} to confirm`}
                  value={typed}
                  onChange={(event) => setTyped(event.target.value)}
                />
              )}
            </div>
            <div className="flex justify-end gap-2">
              <Button onClick={() => openPlan(null)}>Cancel</Button>
              <Button kind={mode === "permanent" ? "danger" : "primary"} disabled={!canConfirm} onClick={() => void confirm()}>
                {dryRun
                  ? "Run dry run"
                  : mode === "permanent"
                    ? `Delete ${formatBytes(plan.readyBytes)} permanently`
                    : `Move ${formatBytes(plan.readyBytes)} to Recycle Bin`}
              </Button>
            </div>
          </>
        )}
      </div>
    </Modal>
  );
}
