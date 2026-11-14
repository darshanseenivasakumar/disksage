import { ScanBar } from "../components/ScanBar";
import { Button, Card, EmptyState, TierBadge } from "../components/ui";
import { CATEGORY_LABEL, formatBytes, formatCount, formatDuration, TIER_INFO, TIERS } from "../lib/format";
import { useStore } from "../store";

export function Dashboard() {
  const { overview, status, setPage, openMenu } = useStore();

  return (
    <div className="flex h-full min-h-0 flex-col gap-4 overflow-auto p-4">
      <ScanBar />

      {!overview && status !== "scanning" && (
        <EmptyState>
          {status === "loading"
            ? "Loading the last scan…"
            : "Pick a drive or folder and press Scan. Scanning only reads; nothing is changed or deleted."}
        </EmptyState>
      )}

      {overview && (
        <>
          <div className="flex flex-wrap items-center gap-x-6 gap-y-1 text-zinc-400">
            <span>
              <span className="font-semibold text-zinc-100">{formatBytes(overview.summary.size)}</span> scanned in{" "}
              {overview.summary.rootPath}
            </span>
            <span>{formatCount(overview.summary.files)} files</span>
            <span>{formatCount(overview.summary.dirs)} folders</span>
            <span>{formatDuration(overview.summary.elapsedMs)}</span>
            {!!overview.summary.unaccounted && (
              <span className="text-amber-300" title="Drive used space minus what the scan could read. Mostly restore points and other users' folders.">
                {formatBytes(overview.summary.unaccounted)} unaccounted
              </span>
            )}
          </div>

          <div className="grid shrink-0 grid-cols-4 gap-3">
            {TIERS.map((tier) => {
              const total = overview.tiers.find((item) => item.tier === tier);
              const info = TIER_INFO[tier];
              return (
                <div key={tier} className={`rounded-lg border p-3 ${info.soft}`}>
                  <div className={`text-[11px] font-semibold uppercase tracking-wide ${info.text}`}>{info.label}</div>
                  <div className="mt-1 text-2xl font-semibold tabular-nums text-zinc-100">
                    {formatBytes(total?.bytes ?? 0)}
                  </div>
                  <div className="text-[12px] text-zinc-400">{formatCount(total?.files ?? 0)} files</div>
                  <div className="mt-2 text-[11px] leading-snug text-zinc-400">{info.hint}</div>
                </div>
              );
            })}
          </div>

          <Card
            title="Reclaimable right now"
            right={
              <Button kind="primary" onClick={() => setPage("cleanup")}>
                Review and clean…
              </Button>
            }
          >
            <div className="text-zinc-300">
              <span className="text-2xl font-semibold text-emerald-300">{formatBytes(overview.cleanableBytes)}</span>{" "}
              of safe junk can be cleaned after you review the list. Another{" "}
              <span className="font-semibold text-yellow-200">
                {formatBytes(overview.tiers.find((item) => item.tier === "review")?.bytes ?? 0)}
              </span>{" "}
              is worth a look by hand (Explorer → Files → Review).
            </div>
          </Card>

          <div className="grid grid-cols-2 gap-4">
            <Card title="Space by category">
              <div className="flex flex-col gap-2">
                {overview.categories.map((category) => {
                  const max = overview.categories[0]?.bytes || 1;
                  return (
                    <div key={category.category} className="grid grid-cols-[150px_1fr_80px] items-center gap-3">
                      <div className="truncate text-zinc-300">{CATEGORY_LABEL[category.category]}</div>
                      <div className="flex h-2 overflow-hidden rounded-full bg-zinc-800" style={{ width: `${Math.max((category.bytes / max) * 100, 1)}%` }}>
                        {TIERS.map((tier, index) =>
                          category.byTier[index] > 0 ? (
                            <div
                              key={tier}
                              className={TIER_INFO[tier].bg}
                              style={{ width: `${(category.byTier[index] / category.bytes) * 100}%` }}
                              title={`${TIER_INFO[tier].label}: ${formatBytes(category.byTier[index])}`}
                            />
                          ) : null,
                        )}
                      </div>
                      <div className="text-right tabular-nums text-zinc-200">{formatBytes(category.bytes)}</div>
                    </div>
                  );
                })}
              </div>
            </Card>

            <Card title="Biggest folders">
              <div className="flex flex-col">
                {overview.topFolders.map((folder) => (
                  <div
                    key={folder.id}
                    className="flex items-center gap-3 rounded px-1 py-1.5 hover:bg-zinc-800/60"
                    onContextMenu={(event) => {
                      event.preventDefault();
                      openMenu({
                        x: event.clientX,
                        y: event.clientY,
                        id: folder.id,
                        path: folder.path,
                        name: folder.path,
                        canDelete: folder.tier !== "critical",
                      });
                    }}
                    title="Right-click for actions"
                  >
                    <div className="w-20 shrink-0 text-right font-medium tabular-nums text-zinc-100">
                      {formatBytes(folder.size)}
                    </div>
                    <TierBadge tier={folder.tier} />
                    <div className="min-w-0 flex-1 truncate font-mono text-[11px] text-zinc-400" title={folder.path}>
                      {folder.path}
                    </div>
                  </div>
                ))}
              </div>
            </Card>
          </div>
        </>
      )}
    </div>
  );
}
