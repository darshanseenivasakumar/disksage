import { useMemo, useState } from "react";
import { api, type DupeGroup, type DupeProgress } from "../lib/api";
import { formatBytes, formatCount, formatDate, splitPath } from "../lib/format";
import { Button, EmptyState } from "../components/ui";
import { useStore } from "../store";

const PAGE = 100;

export function Duplicates() {
  const { overview, settings, setMessage, requestDelete, openMenu } = useStore();
  const [groups, setGroups] = useState<DupeGroup[] | null>(null);
  const [progress, setProgress] = useState<DupeProgress | null>(null);
  const [running, setRunning] = useState(false);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [shown, setShown] = useState(PAGE);

  const find = async () => {
    setRunning(true);
    setProgress(null);
    try {
      const found = await api.findDuplicates(setProgress);
      setGroups(found);
      setShown(PAGE);
      // Pre-select every copy except the newest in each group.
      setSelected(new Set(found.flatMap((group) => group.files.filter((file) => !file.keep).map((file) => file.path))));
    } catch (error) {
      setMessage(String(error));
    } finally {
      setRunning(false);
    }
  };

  const sizeByPath = useMemo(() => {
    const map = new Map<string, number>();
    for (const group of groups ?? []) for (const file of group.files) map.set(file.path, group.size);
    return map;
  }, [groups]);

  const selectedBytes = [...selected].reduce((sum, path) => sum + (sizeByPath.get(path) ?? 0), 0);
  const totalWasted = (groups ?? []).reduce((sum, group) => sum + group.wasted, 0);

  const toggle = (group: DupeGroup, path: string) =>
    setSelected((current) => {
      const next = new Set(current);
      if (next.has(path)) next.delete(path);
      else {
        // Never let every copy of a file be selected: one must survive.
        const others = group.files.filter((file) => file.path !== path);
        if (others.every((file) => next.has(file.path))) {
          setMessage("At least one copy in each group is kept.");
          return current;
        }
        next.add(path);
      }
      return next;
    });

  if (!overview) return <EmptyState>Scan a drive or folder first, then look for duplicates here.</EmptyState>;

  return (
    <div className="flex h-full min-h-0 flex-col gap-3 p-4">
      <div className="flex shrink-0 items-center gap-4">
        {running ? (
          <Button kind="danger" onClick={() => void api.cancelDuplicates()}>
            Cancel
          </Button>
        ) : (
          <Button kind="primary" onClick={() => void find()}>
            {groups ? "Search again" : "Find duplicates"}
          </Button>
        )}
        <span className="text-zinc-400">
          {running
            ? progress
              ? `${progress.stage}: ${formatCount(progress.done)} of ${formatCount(progress.total)}`
              : "Grouping files by size…"
            : groups
              ? `${formatCount(groups.length)} groups, ${formatBytes(totalWasted)} taken by extra copies`
              : `Compares files of ${settings?.minDuplicateMb ?? 1} MB and larger in ${overview.summary.rootPath} by content.`}
        </span>
        {selected.size > 0 && !running && (
          <span className="ml-auto flex items-center gap-3 text-zinc-400">
            {formatCount(selected.size)} selected, {formatBytes(selectedBytes)}
            <Button kind="danger" onClick={() => void requestDelete({ paths: [...selected], source: "duplicates" })}>
              Delete selected…
            </Button>
          </span>
        )}
      </div>

      {running && (
        <div className="h-1.5 shrink-0 overflow-hidden rounded-full bg-zinc-800">
          <div
            className="h-full rounded-full bg-teal-500 transition-all"
            style={{ width: `${progress && progress.total ? (progress.done / progress.total) * 100 : 2}%` }}
          />
        </div>
      )}

      {groups && groups.length === 0 && !running && <EmptyState>No duplicate files were found.</EmptyState>}

      <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-auto">
        {(groups ?? []).slice(0, shown).map((group) => (
          <div key={group.hash + group.files[0].path} className="rounded-lg border border-zinc-800 bg-zinc-900 p-3">
            <div className="mb-2 flex items-baseline gap-3 text-zinc-400">
              <span className="font-semibold text-zinc-100">{formatBytes(group.size)}</span>
              <span>× {group.files.length} copies</span>
              <span className="text-emerald-300">{formatBytes(group.wasted)} reclaimable</span>
            </div>
            {/* Copies side by side: the newest (kept) one first. */}
            <div className="grid gap-2" style={{ gridTemplateColumns: "repeat(auto-fill, minmax(280px, 1fr))" }}>
              {group.files.map((file) => {
                const [folder, name] = splitPath(file.path);
                const checked = selected.has(file.path);
                return (
                  <label
                    key={file.path}
                    className={`flex cursor-pointer gap-2 rounded-md border p-2 ${
                      checked ? "border-rose-500/50 bg-rose-500/10" : "border-zinc-800 bg-zinc-950"
                    }`}
                    onContextMenu={(event) => {
                      event.preventDefault();
                      openMenu({ x: event.clientX, y: event.clientY, path: file.path, name, canDelete: true });
                    }}
                  >
                    <input
                      type="checkbox"
                      className="mt-0.5 accent-rose-500"
                      checked={checked}
                      onChange={() => toggle(group, file.path)}
                    />
                    <span className="min-w-0">
                      <span className="block truncate text-zinc-100" title={name}>
                        {name}
                      </span>
                      <span className="block truncate font-mono text-[11px] text-zinc-500" title={folder}>
                        {folder}
                      </span>
                      <span className="text-[11px] text-zinc-400">
                        {formatDate(file.modifiedMs)}
                        {file.keep && <span className="ml-2 text-teal-300">newest</span>}
                        {checked && <span className="ml-2 text-rose-300">will be deleted</span>}
                      </span>
                    </span>
                  </label>
                );
              })}
            </div>
          </div>
        ))}
        {groups && groups.length > shown && (
          <Button className="self-center" onClick={() => setShown(shown + PAGE)}>
            Show {Math.min(PAGE, groups.length - shown)} more groups
          </Button>
        )}
      </div>
    </div>
  );
}
