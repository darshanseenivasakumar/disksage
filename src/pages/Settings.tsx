import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { Button, Card, Toggle } from "../components/ui";
import { useStore } from "../store";

function Row({ title, hint, children }: { title: string; hint: string; children: React.ReactNode }) {
  return (
    <div className="flex items-center gap-4 border-b border-zinc-800/60 py-3 last:border-0">
      <div className="min-w-0 flex-1">
        <div className="text-zinc-100">{title}</div>
        <div className="text-[12px] text-zinc-500">{hint}</div>
      </div>
      {children}
    </div>
  );
}

export function Settings() {
  const { info, settings, updateSettings, setMessage, refresh, overview } = useStore();
  const [schedule, setSchedule] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    api.getSchedule().then(setSchedule).catch(() => setSchedule(false));
  }, []);

  if (!settings) return null;
  const guarded = (action: () => Promise<unknown>) => async () => {
    setBusy(true);
    try {
      await action();
    } catch (error) {
      setMessage(String(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex h-full min-h-0 flex-col gap-4 overflow-auto p-4">
      <Card title="Safety">
        <Row
          title="Dry-run mode"
          hint="Cleanups run every check and write a log, but delete nothing. Use it to see what would happen."
        >
          <Toggle on={settings.dryRun} label="Dry-run mode" onChange={(dryRun) => void updateSettings({ ...settings, dryRun })} />
        </Row>
        <Row
          title="Administrator mode"
          hint={
            info?.elevated
              ? "DiskSage is running as administrator: system folders are readable and DISM cleanup is available."
              : "Running as a normal user. Restart as admin to read protected folders and use Windows component cleanup."
          }
        >
          {info?.elevated ? (
            <span className="text-emerald-300">Elevated</span>
          ) : (
            <Button onClick={guarded(api.restartAsAdmin)}>Restart as Admin</Button>
          )}
        </Row>
      </Card>

      <Card title="Rules">
        <Row
          title="rules.json"
          hint={`Tiers, categories and thresholds live in ${info?.rulesPath ?? "rules.json"}. System folders stay undeletable whatever this file says.`}
        >
          <div className="flex gap-2">
            <Button onClick={guarded(api.openRulesFile)}>Edit in Notepad</Button>
            <Button
              disabled={busy}
              onClick={guarded(async () => {
                const error = await api.reloadRules();
                if (overview) await refresh();
                setMessage(error ?? "Rules reloaded.");
              })}
            >
              Reload rules
            </Button>
          </div>
        </Row>
        <Row title="Duplicate finder minimum size" hint="Smaller files are ignored when looking for duplicates.">
          <select
            className="rounded-md border border-zinc-800 bg-zinc-900 px-2 py-1.5 text-zinc-200"
            value={settings.minDuplicateMb}
            onChange={(event) => void updateSettings({ ...settings, minDuplicateMb: Number(event.target.value) })}
          >
            {[1, 5, 10, 50, 100, 500].map((value) => (
              <option key={value} value={value}>
                {value} MB
              </option>
            ))}
          </select>
        </Row>
      </Card>

      <Card title="Weekly automatic clean">
        <Row
          title="Clean safe junk every Sunday at 12:00"
          hint={`Creates a Windows scheduled task that scans ${settings.autoCleanTarget} and moves SAFE-tier junk only to the Recycle Bin, with a log. It honours dry-run mode and your exclusions.`}
        >
          <Toggle
            on={schedule ?? false}
            label="Weekly automatic clean"
            onChange={(enabled) => void guarded(async () => setSchedule(await api.setSchedule(enabled)))()}
          />
        </Row>
      </Card>

      <Card title={`Excluded forever (${settings.exclusions.length})`}>
        {settings.exclusions.length === 0 ? (
          <div className="text-zinc-500">
            Nothing excluded. Right-click any file or folder and choose "Exclude forever" to keep it out of every cleanup.
          </div>
        ) : (
          <div className="flex flex-col">
            {settings.exclusions.map((path) => (
              <div key={path} className="flex items-center gap-3 border-b border-zinc-800/60 py-1.5 last:border-0">
                <div className="min-w-0 flex-1 select-text truncate font-mono text-xs text-zinc-300">{path}</div>
                <button
                  type="button"
                  className="text-[12px] text-zinc-400 underline decoration-dotted hover:text-zinc-100"
                  onClick={() =>
                    void updateSettings({ ...settings, exclusions: settings.exclusions.filter((item) => item !== path) })
                  }
                >
                  Remove
                </button>
              </div>
            ))}
          </div>
        )}
      </Card>

      <Card title="About">
        <div className="flex flex-col gap-1 text-zinc-400">
          <div>DiskSage {info?.version}. Measures and frees real disk space. No registry cleaning, no "boosters".</div>
          <div className="select-text font-mono text-[11px]">Data and logs: {info?.dataDir}</div>
        </div>
      </Card>
    </div>
  );
}
