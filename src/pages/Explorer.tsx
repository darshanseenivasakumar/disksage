import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, type NodeRow, type ScanIssues } from "../lib/api";
import { formatCount } from "../lib/format";
import { FileTable } from "../components/FileTable";
import { ScanBar } from "../components/ScanBar";
import { TreeTable } from "../components/TreeTable";
import { Treemap } from "../components/Treemap";
import { EmptyState } from "../components/ui";
import { useStore } from "../store";

type View = "tree" | "treemap" | "files";

const VIEWS: { key: View; label: string }[] = [
  { key: "tree", label: "Folder tree" },
  { key: "treemap", label: "Treemap" },
  { key: "files", label: "Files and filters" },
];

export function Explorer() {
  const { overview, version, status, setMessage, openMenu, info } = useStore();
  const [view, setView] = useState<View>(() => {
    const wanted = info?.startPage?.split(":")[1];
    return VIEWS.some((item) => item.key === wanted) ? (wanted as View) : "tree";
  });
  const [childrenById, setChildrenById] = useState<Map<number, NodeRow[]>>(new Map());
  const [expanded, setExpanded] = useState<Set<number>>(new Set());
  const [issues, setIssues] = useState<ScanIssues | null>(null);
  const [showIssues, setShowIssues] = useState(false);

  const summary = overview?.summary;

  // Reload the tree when a new scan lands or tiers change. Node ids only
  // mean something within one scan, so a different scan starts collapsed;
  // a re-classification of the same scan keeps what was expanded.
  const scanKey = summary ? `${summary.rootPath}|${summary.elapsedMs}|${summary.files}` : "";
  const loadedKey = useRef("");
  useEffect(() => {
    if (!scanKey) return;
    let cancelled = false;
    const sameScan = loadedKey.current === scanKey;
    loadedKey.current = scanKey;
    (async () => {
      try {
        const open = sameScan && expanded.size ? [...expanded] : [0];
        const loaded = await Promise.all(open.map((id) => api.getChildren(id).catch(() => null)));
        if (cancelled) return;
        const next = new Map<number, NodeRow[]>();
        const stillOpen = new Set<number>();
        open.forEach((id, index) => {
          const rows = loaded[index];
          if (rows) {
            next.set(id, rows);
            stillOpen.add(id);
          }
        });
        setChildrenById(next);
        setExpanded(stillOpen.size ? stillOpen : new Set([0]));
        setIssues(await api.getScanIssues());
      } catch (error) {
        setMessage(String(error));
      }
    })();
    return () => {
      cancelled = true;
    };
    // `expanded` is read, not watched: this runs per scan version only.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [version, scanKey]);

  const toggle = useCallback(
    async (row: NodeRow) => {
      if (!childrenById.has(row.id)) {
        try {
          const rows = await api.getChildren(row.id);
          setChildrenById((current) => new Map(current).set(row.id, rows));
        } catch (error) {
          setMessage(String(error));
          return;
        }
      }
      setExpanded((current) => {
        const next = new Set(current);
        if (next.has(row.id)) next.delete(row.id);
        else next.add(row.id);
        return next;
      });
    },
    [childrenById, setMessage],
  );

  const rootRow = useMemo<NodeRow | null>(
    () =>
      summary
        ? {
            id: 0,
            name: summary.rootPath,
            kind: "dir",
            size: summary.size,
            logicalSize: summary.logicalSize,
            files: summary.files,
            percent: 100,
            hasChildren: true,
            modifiedMs: 0,
            tier: null,
            category: null,
          }
        : null,
    [summary],
  );

  const onContext = (row: { id: number; name: string; tier: string | null }, event: React.MouseEvent) =>
    openMenu({
      x: event.clientX,
      y: event.clientY,
      id: row.id,
      name: row.name,
      canDelete: row.tier !== "critical" && row.id !== 0,
    });

  const issueCount = (summary?.deniedCount ?? 0) + (summary?.skippedLinks ?? 0);

  return (
    <div className="flex h-full min-h-0 flex-col gap-3 p-4">
      <ScanBar />

      {!summary || !rootRow ? (
        status !== "scanning" && <EmptyState>Scan a drive or folder to explore it.</EmptyState>
      ) : (
        <>
          <div className="flex shrink-0 items-center gap-1">
            {VIEWS.map((item) => (
              <button
                key={item.key}
                type="button"
                onClick={() => setView(item.key)}
                className={`rounded-md px-3 py-1.5 ${
                  view === item.key ? "bg-zinc-800 text-zinc-100" : "text-zinc-500 hover:text-zinc-200"
                }`}
              >
                {item.label}
              </button>
            ))}
            <span className="ml-3 text-[11px] text-zinc-600">Right-click any item for actions.</span>
            {issueCount > 0 && (
              <button
                type="button"
                onClick={() => setShowIssues((shown) => !shown)}
                className="ml-auto text-amber-300 underline decoration-dotted underline-offset-2 hover:text-amber-200"
              >
                {formatCount(summary.deniedCount)} unreadable, {formatCount(summary.skippedLinks)} links skipped
              </button>
            )}
          </div>

          {showIssues && issues && (
            <div className="max-h-44 shrink-0 select-text overflow-auto rounded-lg border border-zinc-800 bg-zinc-900 p-3 font-mono text-[11px]">
              {issues.denied.length > 0 && (
                <div className="mb-1 font-sans text-xs font-semibold text-amber-300">
                  Could not read (Restart as Admin in Settings to see more)
                </div>
              )}
              {issues.denied.map((entry) => (
                <div key={entry.path} className="truncate text-zinc-300" title={entry.reason}>
                  {entry.path} <span className="text-zinc-500">· {entry.reason}</span>
                </div>
              ))}
              {issues.skippedLinks.length > 0 && (
                <div className="mb-1 mt-2 font-sans text-xs font-semibold text-zinc-300">
                  Links not followed (their contents are counted at the real location)
                </div>
              )}
              {issues.skippedLinks.map((path) => (
                <div key={path} className="truncate text-zinc-400">
                  {path}
                </div>
              ))}
            </div>
          )}

          {view === "tree" && (
            <TreeTable
              root={rootRow}
              childrenById={childrenById}
              expanded={expanded}
              onToggle={toggle}
              onContext={onContext}
            />
          )}
          {view === "treemap" && <Treemap onContext={onContext} />}
          {view === "files" && <FileTable onContext={onContext} />}
        </>
      )}
    </div>
  );
}
