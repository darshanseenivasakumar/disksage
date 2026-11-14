import { useCallback, useEffect, useState } from "react";
import { api, type Category, type ReportSummary } from "../lib/api";
import { CATEGORY_LABEL, formatBytes, formatCount, formatDateTime } from "../lib/format";
import { Button, Card, Modal } from "../components/ui";
import { useStore } from "../store";

const CONFIRM_WORD = "DELETE";

function SystemCleanup() {
  const { info, settings, setMessage } = useStore();
  const [lines, setLines] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [windowsOld, setWindowsOld] = useState<{ path: string; exists: boolean } | null>(null);

  useEffect(() => {
    api.windowsOldInfo().then(setWindowsOld).catch(() => undefined);
  }, []);

  const run = async (action: (onLine: (line: string) => void) => Promise<number>, label: string) => {
    setBusy(true);
    setLines([`${label}…`]);
    try {
      const code = await action((line) =>
        // DISM redraws its progress bar; keep only the latest percentage line.
        setLines((current) =>
          /^\[=* *\d/.test(line) && /^\[=* *\d/.test(current[current.length - 1] ?? "")
            ? [...current.slice(0, -1), line]
            : [...current, line],
        ),
      );
      setLines((current) => [...current, code === 0 ? "Finished." : `DISM exited with code ${code}.`]);
    } catch (error) {
      setMessage(String(error));
    } finally {
      setBusy(false);
    }
  };

  const elevated = info?.elevated ?? false;
  return (
    <Card title="Windows component cleanup (administrator)">
      <div className="flex flex-col gap-3 text-zinc-300">
        <p className="text-zinc-400">
          Windows keeps old versions of updated system files in WinSxS. DiskSage never touches that folder itself;
          it asks Windows' own servicing tool (DISM) to remove what is no longer needed. This cannot be undone,
          and afterwards installed updates can no longer be uninstalled.
        </p>
        {!elevated ? (
          <div className="flex items-center gap-3">
            <span className="text-amber-300">Needs administrator rights.</span>
            <Button onClick={() => void api.restartAsAdmin().catch((error) => setMessage(String(error)))}>
              Restart as Admin
            </Button>
          </div>
        ) : (
          <div className="flex gap-2">
            <Button disabled={busy} onClick={() => void run(api.dismAnalyze, "Analyzing the component store")}>
              Analyze (changes nothing)
            </Button>
            <Button kind="danger" disabled={busy || settings?.dryRun} onClick={() => setConfirming(true)}>
              Run component cleanup…
            </Button>
          </div>
        )}
        {lines.length > 0 && (
          <pre className="max-h-56 select-text overflow-auto rounded-md border border-zinc-800 bg-zinc-950 p-3 font-mono text-[11px] text-zinc-300">
            {lines.join("\n")}
          </pre>
        )}
        {windowsOld?.exists && (
          <div className="flex items-center gap-3 border-t border-zinc-800 pt-3">
            <span className="min-w-0 flex-1">
              A previous Windows installation exists at <span className="font-mono text-xs">{windowsOld.path}</span>.
              It is owned by the system, so the supported way to remove it is Windows Disk Cleanup → "Clean up system
              files" → "Previous Windows installation(s)".
            </span>
            <Button onClick={() => void api.openDiskCleanup().catch((error) => setMessage(String(error)))}>
              Open Disk Cleanup
            </Button>
          </div>
        )}
      </div>
      {confirming && (
        <Modal title="Run component cleanup?" onClose={() => setConfirming(false)}>
          <p className="text-zinc-300">
            This runs <span className="font-mono text-xs">DISM /Online /Cleanup-Image /StartComponentCleanup</span>.
            It can take several minutes and cannot be undone.
          </p>
          <div className="mt-4 flex justify-end gap-2">
            <Button onClick={() => setConfirming(false)}>Cancel</Button>
            <Button
              kind="danger"
              onClick={() => {
                setConfirming(false);
                void run(api.dismCleanup, "Running component cleanup");
              }}
            >
              Run cleanup
            </Button>
          </div>
        </Modal>
      )}
    </Card>
  );
}

export function Cleanup() {
  const { overview, openPlan, plan, settings, setMessage, setPage } = useStore();
  const [skipped, setSkipped] = useState<Set<Category>>(new Set());
  const [history, setHistory] = useState<ReportSummary[]>([]);
  const [bin, setBin] = useState<{ bytes: number; items: number } | null>(null);
  const [emptying, setEmptying] = useState(false);
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);

  const reload = useCallback(() => {
    api.listCleanups().then(setHistory).catch((error) => setMessage(String(error)));
    api.recycleBinInfo().then(setBin).catch(() => undefined);
  }, [setMessage]);

  // Refresh when the page opens and whenever the confirm dialog closes.
  useEffect(() => {
    if (!plan) reload();
  }, [plan, reload]);

  const safeCategories = (overview?.categories ?? []).filter(
    (category) => category.byTier[3] > 0 && category.category !== "recycleBin",
  );

  const preview = async () => {
    setBusy(true);
    try {
      const chosen = safeCategories.map((item) => item.category).filter((category) => !skipped.has(category));
      openPlan(await api.planSafeCleanup(chosen));
    } catch (error) {
      setMessage(String(error));
    } finally {
      setBusy(false);
    }
  };

  const undo = async () => {
    setBusy(true);
    try {
      const result = await api.undoLastCleanup();
      setMessage(
        `Restored ${formatCount(result.restored)} of ${formatCount(result.expected)} items.` +
          (result.messages.length ? ` ${result.messages.slice(0, 3).join(" ")}` : ""),
      );
      reload();
    } catch (error) {
      setMessage(String(error));
    } finally {
      setBusy(false);
    }
  };

  const emptyBin = async () => {
    try {
      const before = await api.emptyRecycleBin(typed);
      setMessage(
        settings?.dryRun
          ? `Dry run: the Recycle Bin (${formatBytes(before.bytes)}) was not emptied.`
          : `Recycle Bin emptied: ${formatBytes(before.bytes)} freed.`,
      );
      setEmptying(false);
      setTyped("");
      reload();
    } catch (error) {
      setMessage(String(error));
    }
  };

  return (
    <div className="flex h-full min-h-0 flex-col gap-4 overflow-auto p-4">
      <Card
        title="Clean safe junk"
        right={
          <Button kind="primary" disabled={!overview || busy || safeCategories.length === skipped.size} onClick={() => void preview()}>
            Preview…
          </Button>
        }
      >
        {!overview ? (
          <div className="text-zinc-400">
            Scan a drive first.{" "}
            <button type="button" className="text-teal-300 underline" onClick={() => setPage("dashboard")}>
              Go to the dashboard
            </button>
          </div>
        ) : (
          <div className="flex flex-col gap-3">
            <p className="text-zinc-400">
              Temporary files and caches that programs recreate when needed. Preview shows every item first;
              nothing is deleted until you confirm, and the default is the Recycle Bin.
            </p>
            {safeCategories.length === 0 && <div className="text-zinc-500">No safe junk was found in this scan.</div>}
            <div className="flex flex-wrap gap-2">
              {safeCategories.map((category) => {
                const on = !skipped.has(category.category);
                return (
                  <label
                    key={category.category}
                    className={`flex cursor-pointer items-center gap-2 rounded-md border px-3 py-2 ${
                      on ? "border-emerald-400/40 bg-emerald-400/10" : "border-zinc-800"
                    }`}
                  >
                    <input
                      type="checkbox"
                      className="accent-emerald-400"
                      checked={on}
                      onChange={() =>
                        setSkipped((current) => {
                          const next = new Set(current);
                          if (on) next.add(category.category);
                          else next.delete(category.category);
                          return next;
                        })
                      }
                    />
                    <span className="text-zinc-200">{CATEGORY_LABEL[category.category]}</span>
                    <span className="tabular-nums text-zinc-400">{formatBytes(category.byTier[3])}</span>
                  </label>
                );
              })}
            </div>
            <div className="text-[12px] text-zinc-500">
              The totals above count every safe file. The preview can be smaller: folders Windows needs are kept,
              and files in use are skipped.
            </div>
          </div>
        )}
      </Card>

      <div className="grid grid-cols-2 gap-4">
        <Card
          title="Recycle Bin"
          right={
            <Button kind="danger" disabled={!bin || bin.items === 0} onClick={() => setEmptying(true)}>
              Empty…
            </Button>
          }
        >
          <div className="text-zinc-300">
            {bin ? (
              <>
                <span className="text-lg font-semibold text-zinc-100">{formatBytes(bin.bytes)}</span> in{" "}
                {formatCount(bin.items)} items.
              </>
            ) : (
              "Checking…"
            )}
            <div className="mt-1 text-[12px] text-zinc-500">
              Emptying is permanent, and earlier cleanups can no longer be undone afterwards.
            </div>
          </div>
        </Card>

        <Card
          title="Undo"
          right={
            <Button disabled={busy || !history.some((entry) => entry.undoable)} onClick={() => void undo()}>
              Undo last cleanup
            </Button>
          }
        >
          <div className="text-zinc-400">
            Restores what the most recent cleanup moved to the Recycle Bin, back to where it was.
          </div>
        </Card>
      </div>

      <Card title="Cleanup history">
        {history.length === 0 ? (
          <div className="text-zinc-500">No cleanups yet.</div>
        ) : (
          <div className="flex flex-col">
            {history.map((entry) => (
              <div key={entry.startedMs} className="flex items-center gap-4 border-b border-zinc-800/60 py-1.5 last:border-0">
                <div className="w-40 shrink-0 text-zinc-400">{formatDateTime(entry.startedMs)}</div>
                <div className="w-24 shrink-0 text-right font-medium tabular-nums text-zinc-100">
                  {formatBytes(entry.freedBytes)}
                </div>
                <div className="min-w-0 flex-1 truncate text-zinc-400">
                  {formatCount(entry.deletedCount)} items · {entry.source} ·{" "}
                  {entry.dryRun ? "dry run" : entry.mode === "recycle" ? "Recycle Bin" : "permanent"}
                  {entry.failedCount > 0 && ` · ${formatCount(entry.failedCount)} failed`}
                  {entry.undone && " · undone"}
                </div>
                <button
                  type="button"
                  className="shrink-0 text-[12px] text-teal-300 underline decoration-dotted"
                  onClick={() => void api.reveal(entry.logPath).catch((error) => setMessage(String(error)))}
                >
                  Show log
                </button>
              </div>
            ))}
          </div>
        )}
      </Card>

      <SystemCleanup />

      {emptying && (
        <Modal title="Empty the Recycle Bin?" onClose={() => setEmptying(false)}>
          <p className="text-zinc-300">
            This permanently deletes {bin ? formatBytes(bin.bytes) : "everything"} in the Recycle Bin on all drives.
            It cannot be undone.
          </p>
          <input
            autoFocus
            className="mt-3 w-64 rounded-md border border-rose-500/50 bg-zinc-950 px-2 py-1.5 text-zinc-100 outline-none"
            placeholder={`Type ${CONFIRM_WORD} to confirm`}
            value={typed}
            onChange={(event) => setTyped(event.target.value)}
          />
          <div className="mt-4 flex justify-end gap-2">
            <Button onClick={() => setEmptying(false)}>Cancel</Button>
            <Button kind="danger" disabled={typed !== CONFIRM_WORD} onClick={() => void emptyBin()}>
              Empty Recycle Bin
            </Button>
          </div>
        </Modal>
      )}
    </div>
  );
}
