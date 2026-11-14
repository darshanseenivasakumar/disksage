import { useMemo, useRef } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import type { NodeRow, RowKind } from "../lib/api";
import { formatBytes, formatCount, formatDate, TIER_INFO } from "../lib/format";
import { TierBadge } from "./ui";

const ROW_HEIGHT = 30;
const COLUMNS = "minmax(0,1fr) 84px 150px 96px 80px 104px";

interface VisibleRow {
  row: NodeRow;
  depth: number;
}

interface Props {
  root: NodeRow;
  childrenById: Map<number, NodeRow[]>;
  expanded: Set<number>;
  onToggle: (row: NodeRow) => void;
  onContext: (row: NodeRow, event: React.MouseEvent) => void;
}

const KIND_NOTE: Partial<Record<RowKind, string>> = {
  link: "link, not followed",
  denied: "access denied",
  unaccounted: "space the scan could not see",
};

/** Depth-first list of the rows currently visible (expanded folders only). */
function flatten(
  row: NodeRow,
  depth: number,
  childrenById: Map<number, NodeRow[]>,
  expanded: Set<number>,
  out: VisibleRow[],
) {
  out.push({ row, depth });
  if (!expanded.has(row.id)) return;
  for (const child of childrenById.get(row.id) ?? []) {
    flatten(child, depth + 1, childrenById, expanded, out);
  }
}

export function TreeTable({ root, childrenById, expanded, onToggle, onContext }: Props) {
  const scrollRef = useRef<HTMLDivElement>(null);

  const rows = useMemo(() => {
    const out: VisibleRow[] = [];
    flatten(root, 0, childrenById, expanded, out);
    return out;
  }, [root, childrenById, expanded]);

  // Only the rows on screen are in the DOM, so a folder with thousands of
  // entries scrolls as smoothly as one with ten.
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 12,
  });

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-lg border border-zinc-800 bg-zinc-900">
      <div
        className="grid shrink-0 gap-3 border-b border-zinc-800 px-3 py-2 text-[11px] uppercase tracking-wide text-zinc-500"
        style={{ gridTemplateColumns: COLUMNS }}
      >
        <div>Name</div>
        <div>Tier</div>
        <div>Share of parent</div>
        <div className="text-right">Size on disk</div>
        <div className="text-right">Files</div>
        <div className="text-right">Modified</div>
      </div>

      <div ref={scrollRef} className="min-h-0 flex-1 overflow-auto">
        <div className="relative" style={{ height: virtualizer.getTotalSize() }}>
          {virtualizer.getVirtualItems().map((item) => {
            const { row, depth } = rows[item.index];
            const isOpen = expanded.has(row.id);
            const note = KIND_NOTE[row.kind];
            const real = row.kind === "file" || row.kind === "dir";
            return (
              <div
                key={item.key}
                className={`absolute left-0 grid w-full items-center gap-3 px-3 hover:bg-zinc-800/60 ${
                  row.hasChildren ? "cursor-pointer" : ""
                }`}
                style={{
                  gridTemplateColumns: COLUMNS,
                  height: ROW_HEIGHT,
                  transform: `translateY(${item.start}px)`,
                }}
                onClick={() => row.hasChildren && onToggle(row)}
                onContextMenu={(event) => {
                  event.preventDefault();
                  if (real) onContext(row, event);
                }}
              >
                <div className="flex min-w-0 items-center gap-2" style={{ paddingLeft: depth * 16 }}>
                  <span className="w-3 shrink-0 text-center text-[10px] text-zinc-500">
                    {row.hasChildren ? (isOpen ? "▼" : "▶") : ""}
                  </span>
                  <span className="shrink-0 text-[11px] text-zinc-500">{row.kind === "dir" ? "📁" : ""}</span>
                  <span
                    className={`truncate ${row.kind === "dir" ? "text-zinc-100" : "text-zinc-300"} ${
                      row.kind === "unaccounted" || row.kind === "more" ? "italic" : ""
                    }`}
                    title={row.name}
                  >
                    {row.name}
                  </span>
                  {note && <span className="shrink-0 text-[11px] text-zinc-500">{note}</span>}
                </div>

                <div>
                  <TierBadge tier={row.tier} />
                </div>

                <div className="flex items-center gap-2">
                  <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-zinc-800">
                    <div
                      className={`h-full rounded-full ${row.tier ? TIER_INFO[row.tier].bg : "bg-zinc-500"} opacity-80`}
                      style={{ width: `${Math.min(row.percent, 100)}%` }}
                    />
                  </div>
                  <span className="w-11 text-right tabular-nums text-zinc-400">{row.percent.toFixed(1)}%</span>
                </div>

                <div className="text-right font-medium tabular-nums text-zinc-100">{formatBytes(row.size)}</div>
                <div className="text-right tabular-nums text-zinc-500">
                  {row.kind === "file" || row.files === 0 ? "" : formatCount(row.files)}
                </div>
                <div className="text-right tabular-nums text-zinc-500">{formatDate(row.modifiedMs)}</div>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
