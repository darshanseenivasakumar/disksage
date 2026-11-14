// Sortable, filterable list of every file in the scan.
import { useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { api, type Category, type FileQuery, type FileRow, type QueryResult, type Tier } from "../lib/api";
import { CATEGORY_LABEL, formatBytes, formatCount, formatDate, splitPath, TIER_INFO, TIERS } from "../lib/format";
import { useStore } from "../store";
import { Button, TierBadge } from "./ui";

const ROW_HEIGHT = 30;
const COLUMNS = "28px minmax(0,1.1fr) minmax(0,1.4fr) 84px 130px 92px 100px";
const MB = 1024 * 1024;

const AGE_OPTIONS = [
  { label: "Any age", value: "" },
  { label: "Changed in last 7 days", value: "n7" },
  { label: "Changed in last 30 days", value: "n30" },
  { label: "Older than 30 days", value: "o30" },
  { label: "Older than 6 months", value: "o180" },
  { label: "Older than 1 year", value: "o365" },
  { label: "Older than 3 years", value: "o1095" },
];

const SIZE_OPTIONS = [
  { label: "Any size", min: 0, max: 0 },
  { label: "Under 1 MB", min: 0, max: MB },
  { label: "1 MB – 100 MB", min: MB, max: 100 * MB },
  { label: "100 MB – 1 GB", min: 100 * MB, max: 1024 * MB },
  { label: "Over 500 MB", min: 500 * MB, max: 0 },
  { label: "Over 1 GB", min: 1024 * MB, max: 0 },
];

const inputClass =
  "rounded-md border border-zinc-800 bg-zinc-900 px-2 py-1.5 text-zinc-200 outline-none focus:border-teal-500/60";

type SortKey = NonNullable<FileQuery["sort"]>;

export function FileTable({ onContext }: { onContext: (row: FileRow, event: React.MouseEvent) => void }) {
  const { version, setMessage, requestDelete } = useStore();
  const [tiers, setTiers] = useState<Tier[]>([]);
  const [category, setCategory] = useState<Category | "">("");
  const [sizeIndex, setSizeIndex] = useState(0);
  const [age, setAge] = useState("");
  const [extensions, setExtensions] = useState("");
  const [name, setName] = useState("");
  const [sort, setSort] = useState<SortKey>("size");
  const [ascending, setAscending] = useState(false);
  const [result, setResult] = useState<QueryResult | null>(null);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [loading, setLoading] = useState(false);
  const scrollRef = useRef<HTMLDivElement>(null);

  const query = useMemo<FileQuery>(() => {
    const size = SIZE_OPTIONS[sizeIndex];
    const days = Number(age.slice(1)) || undefined;
    return {
      tiers,
      categories: category ? [category] : [],
      minSize: size.min || undefined,
      maxSize: size.max || undefined,
      olderThanDays: age.startsWith("o") ? days : undefined,
      newerThanDays: age.startsWith("n") ? days : undefined,
      extensions: extensions.split(/[\s,;]+/).filter(Boolean),
      nameContains: name,
      sort,
      ascending,
      limit: 2000,
    };
  }, [tiers, category, sizeIndex, age, extensions, name, sort, ascending]);

  // Debounced so typing in a filter box does not fire a query per keystroke.
  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    const timer = setTimeout(() => {
      api
        .queryFiles(query)
        .then((next) => {
          if (cancelled) return;
          setResult(next);
          setSelected(new Set());
        })
        .catch((error) => setMessage(String(error)))
        .finally(() => !cancelled && setLoading(false));
    }, 200);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [query, version, setMessage]);

  const rows = result?.rows ?? [];
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 12,
  });

  const toggleTier = (tier: Tier) =>
    setTiers((current) => (current.includes(tier) ? current.filter((item) => item !== tier) : [...current, tier]));

  const toggleRow = (id: number) =>
    setSelected((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  const header = (label: string, key: SortKey, align = "") => (
    <button
      type="button"
      className={`flex items-center gap-1 uppercase tracking-wide hover:text-zinc-200 ${align} ${
        sort === key ? "text-teal-300" : ""
      }`}
      onClick={() => {
        if (sort === key) setAscending(!ascending);
        else {
          setSort(key);
          setAscending(false);
        }
      }}
    >
      {label}
      {sort === key && <span>{ascending ? "↑" : "↓"}</span>}
    </button>
  );

  const selectedBytes = rows.filter((row) => selected.has(row.id)).reduce((sum, row) => sum + row.size, 0);

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-2">
      <div className="flex shrink-0 flex-wrap items-center gap-2">
        <div className="flex gap-1">
          {TIERS.map((tier) => {
            const active = tiers.includes(tier);
            return (
              <button
                key={tier}
                type="button"
                onClick={() => toggleTier(tier)}
                className={`rounded-md border px-2 py-1.5 text-[11px] font-semibold uppercase tracking-wide ${
                  active ? `${TIER_INFO[tier].soft} ${TIER_INFO[tier].text}` : "border-zinc-800 text-zinc-500 hover:text-zinc-300"
                }`}
              >
                {TIER_INFO[tier].label}
              </button>
            );
          })}
        </div>
        <select className={inputClass} value={category} onChange={(event) => setCategory(event.target.value as Category | "")}>
          <option value="">All categories</option>
          {(Object.keys(CATEGORY_LABEL) as Category[])
            .filter((key) => key !== "duplicates")
            .map((key) => (
              <option key={key} value={key}>
                {CATEGORY_LABEL[key]}
              </option>
            ))}
        </select>
        <select className={inputClass} value={sizeIndex} onChange={(event) => setSizeIndex(Number(event.target.value))}>
          {SIZE_OPTIONS.map((option, index) => (
            <option key={option.label} value={index}>
              {option.label}
            </option>
          ))}
        </select>
        <select className={inputClass} value={age} onChange={(event) => setAge(event.target.value)}>
          {AGE_OPTIONS.map((option) => (
            <option key={option.value} value={option.value}>
              {option.label}
            </option>
          ))}
        </select>
        <input
          className={`${inputClass} w-36`}
          placeholder="Extensions: mp4, zip"
          value={extensions}
          onChange={(event) => setExtensions(event.target.value)}
        />
        <input
          className={`${inputClass} w-40`}
          placeholder="Name contains…"
          value={name}
          onChange={(event) => setName(event.target.value)}
        />
      </div>

      <div className="flex shrink-0 items-center gap-4 text-zinc-400">
        <span>
          {result ? (
            <>
              <span className="font-semibold text-zinc-100">{formatCount(result.totalCount)}</span> files,{" "}
              <span className="font-semibold text-zinc-100">{formatBytes(result.totalBytes)}</span>
              {result.totalCount > rows.length && ` (showing the first ${formatCount(rows.length)})`}
            </>
          ) : (
            "Loading…"
          )}
          {loading && result && <span className="ml-2 text-zinc-600">updating…</span>}
        </span>
        {selected.size > 0 && (
          <span className="ml-auto flex items-center gap-3">
            {formatCount(selected.size)} selected, {formatBytes(selectedBytes)}
            <Button kind="danger" onClick={() => void requestDelete({ ids: [...selected], source: "manual" })}>
              Delete selected…
            </Button>
          </span>
        )}
      </div>

      <div className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-lg border border-zinc-800 bg-zinc-900">
        <div
          className="grid shrink-0 items-center gap-3 border-b border-zinc-800 px-3 py-2 text-[11px] text-zinc-500"
          style={{ gridTemplateColumns: COLUMNS }}
        >
          <div />
          {header("Name", "name")}
          <div className="uppercase tracking-wide">Folder</div>
          <div className="uppercase tracking-wide">Tier</div>
          <div className="uppercase tracking-wide">Category</div>
          {header("Size", "size", "justify-end")}
          {header("Modified", "modified", "justify-end")}
        </div>
        <div ref={scrollRef} className="min-h-0 flex-1 overflow-auto">
          <div className="relative" style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((item) => {
              const row = rows[item.index];
              const [folder] = splitPath(row.path);
              const blocked = row.tier === "critical";
              return (
                <div
                  key={row.id}
                  className="absolute left-0 grid w-full items-center gap-3 px-3 hover:bg-zinc-800/60"
                  style={{ gridTemplateColumns: COLUMNS, height: ROW_HEIGHT, transform: `translateY(${item.start}px)` }}
                  onContextMenu={(event) => {
                    event.preventDefault();
                    onContext(row, event);
                  }}
                >
                  <input
                    type="checkbox"
                    className="accent-teal-500 disabled:opacity-30"
                    disabled={blocked}
                    title={blocked ? "Critical files cannot be deleted" : undefined}
                    checked={selected.has(row.id)}
                    onChange={() => toggleRow(row.id)}
                  />
                  <div className="truncate text-zinc-100" title={row.name}>
                    {row.name}
                  </div>
                  <div className="truncate font-mono text-[11px] text-zinc-500" title={folder}>
                    {folder}
                  </div>
                  <div>
                    <TierBadge tier={row.tier} />
                  </div>
                  <div className="truncate text-zinc-400">{CATEGORY_LABEL[row.category]}</div>
                  <div className="text-right font-medium tabular-nums text-zinc-100">{formatBytes(row.size)}</div>
                  <div className="text-right tabular-nums text-zinc-500">{formatDate(row.modifiedMs)}</div>
                </div>
              );
            })}
          </div>
          {result && rows.length === 0 && (
            <div className="p-8 text-center text-zinc-600">No files match these filters.</div>
          )}
        </div>
      </div>
    </div>
  );
}
