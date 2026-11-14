// Interactive treemap: each tile is a file or folder sized by space on disk
// and coloured by importance tier. Click a folder to drill in.
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { api, type NodeRow } from "../lib/api";
import { formatBytes, TIER_INFO } from "../lib/format";
import { useStore } from "../store";

const MAX_TILES = 140;

interface Tile {
  row: NodeRow;
  x: number;
  y: number;
  w: number;
  h: number;
}

/**
 * Squarified treemap layout (Bruls, Huizing, van Wijk). Items must be
 * sorted biggest first. Rows are filled along the shorter side and closed
 * as soon as adding another item would make the tiles less square.
 */
export function layoutTreemap(rows: NodeRow[], width: number, height: number): Tile[] {
  const items = rows.filter((row) => row.size > 0);
  const total = items.reduce((sum, row) => sum + row.size, 0);
  if (!total || width <= 0 || height <= 0) return [];
  const scale = (width * height) / total;

  const tiles: Tile[] = [];
  let x = 0;
  let y = 0;
  let w = width;
  let h = height;
  let pending: { row: NodeRow; area: number }[] = [];

  const worst = (group: { area: number }[], side: number) => {
    const sum = group.reduce((acc, item) => acc + item.area, 0);
    const max = Math.max(...group.map((item) => item.area));
    const min = Math.min(...group.map((item) => item.area));
    return Math.max((side * side * max) / (sum * sum), (sum * sum) / (side * side * min));
  };

  const flush = () => {
    if (!pending.length) return;
    const sum = pending.reduce((acc, item) => acc + item.area, 0);
    if (w >= h) {
      const stripWidth = sum / h;
      let cursor = y;
      for (const item of pending) {
        const tileHeight = item.area / stripWidth;
        tiles.push({ row: item.row, x, y: cursor, w: stripWidth, h: tileHeight });
        cursor += tileHeight;
      }
      x += stripWidth;
      w -= stripWidth;
    } else {
      const stripHeight = sum / w;
      let cursor = x;
      for (const item of pending) {
        const tileWidth = item.area / stripHeight;
        tiles.push({ row: item.row, x: cursor, y, w: tileWidth, h: stripHeight });
        cursor += tileWidth;
      }
      y += stripHeight;
      h -= stripHeight;
    }
    pending = [];
  };

  for (const row of items) {
    const next = { row, area: row.size * scale };
    const side = Math.min(w, h);
    if (pending.length && worst([...pending, next], side) > worst(pending, side)) flush();
    pending.push(next);
  }
  flush();
  return tiles;
}

/** Keeps the biggest tiles and folds the long tail into one "other" tile. */
function limitTiles(rows: NodeRow[]): NodeRow[] {
  if (rows.length <= MAX_TILES) return rows;
  const head = rows.slice(0, MAX_TILES - 1);
  const tail = rows.slice(MAX_TILES - 1);
  const size = tail.reduce((sum, row) => sum + row.size, 0);
  const parentPercent = tail.reduce((sum, row) => sum + row.percent, 0);
  return [
    ...head,
    {
      id: -1,
      name: `${tail.length} smaller items`,
      kind: "more",
      size,
      logicalSize: size,
      files: tail.reduce((sum, row) => sum + row.files, 0),
      percent: parentPercent,
      hasChildren: false,
      modifiedMs: 0,
      tier: null,
      category: null,
    },
  ];
}

export function Treemap({ onContext }: { onContext: (row: NodeRow, event: React.MouseEvent) => void }) {
  const { overview, version, setMessage } = useStore();
  const [trail, setTrail] = useState<{ id: number; name: string }[]>([]);
  const [rows, setRows] = useState<NodeRow[]>([]);
  const [box, setBox] = useState({ width: 0, height: 0 });
  const boxRef = useRef<HTMLDivElement>(null);

  const rootName = overview?.summary.rootPath ?? "";
  // A new scan or re-classification starts again from the top.
  useEffect(() => setTrail([{ id: 0, name: rootName }]), [version, rootName]);

  const current = trail[trail.length - 1];
  useEffect(() => {
    if (!current) return;
    let cancelled = false;
    api
      .getChildren(current.id)
      .then((list) => !cancelled && setRows(list))
      .catch((error) => setMessage(String(error)));
    return () => {
      cancelled = true;
    };
  }, [current, setMessage]);

  useLayoutEffect(() => {
    const element = boxRef.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) =>
      setBox({ width: entry.contentRect.width, height: entry.contentRect.height }),
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const tiles = useMemo(
    () => layoutTreemap(limitTiles(rows), box.width, box.height),
    [rows, box.width, box.height],
  );

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-2">
      <div className="flex shrink-0 flex-wrap items-center gap-1 text-xs">
        {trail.map((crumb, index) => (
          <span key={crumb.id} className="flex items-center gap-1">
            {index > 0 && <span className="text-zinc-600">›</span>}
            <button
              type="button"
              disabled={index === trail.length - 1}
              onClick={() => setTrail(trail.slice(0, index + 1))}
              className="rounded px-1.5 py-0.5 text-zinc-300 enabled:hover:bg-zinc-800 disabled:font-semibold disabled:text-zinc-100"
            >
              {crumb.name}
            </button>
          </span>
        ))}
        <span className="ml-auto flex items-center gap-3 text-[11px] text-zinc-500">
          {(["critical", "important", "review", "safe"] as const).map((tier) => (
            <span key={tier} className="flex items-center gap-1">
              <span className={`h-2 w-2 rounded-sm ${TIER_INFO[tier].bg}`} />
              {TIER_INFO[tier].label}
            </span>
          ))}
        </span>
      </div>

      <div ref={boxRef} className="relative min-h-0 flex-1 overflow-hidden rounded-lg border border-zinc-800 bg-zinc-950">
        {tiles.map((tile) => {
          const { row } = tile;
          const color = row.tier ? TIER_INFO[row.tier].hex : "#52525b";
          const isDir = row.kind === "dir" && row.hasChildren;
          const showLabel = tile.w > 54 && tile.h > 26;
          const real = row.kind === "file" || row.kind === "dir";
          return (
            <div
              key={`${row.id}-${row.name}`}
              className={`absolute overflow-hidden border border-zinc-950 p-1 text-[11px] leading-tight transition-[filter] hover:brightness-125 ${
                isDir ? "cursor-pointer" : ""
              }`}
              style={{
                left: tile.x,
                top: tile.y,
                width: tile.w,
                height: tile.h,
                // Folders are solid, files lighter, so structure reads at a glance.
                background: `${color}${isDir ? "59" : "33"}`,
                boxShadow: `inset 0 0 0 1px ${color}66`,
              }}
              title={`${row.name}\n${formatBytes(row.size)} · ${row.percent.toFixed(1)}% of this folder${
                row.tier ? `\n${TIER_INFO[row.tier].label}` : ""
              }`}
              onClick={() => isDir && setTrail([...trail, { id: row.id, name: row.name }])}
              onContextMenu={(event) => {
                event.preventDefault();
                if (real) onContext(row, event);
              }}
            >
              {showLabel && (
                <>
                  <div className="truncate font-medium text-zinc-100">
                    {isDir ? "📁 " : ""}
                    {row.name}
                  </div>
                  {tile.h > 40 && <div className="truncate text-zinc-300/80">{formatBytes(row.size)}</div>}
                </>
              )}
            </div>
          );
        })}
        {!tiles.length && (
          <div className="flex h-full items-center justify-center text-zinc-600">Nothing to show here.</div>
        )}
      </div>
    </div>
  );
}
