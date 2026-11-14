import { CleanupDialog, ContextMenu, WhyDialog } from "./components/Overlays";
import { Cleanup } from "./pages/Cleanup";
import { Dashboard } from "./pages/Dashboard";
import { Duplicates } from "./pages/Duplicates";
import { Explorer } from "./pages/Explorer";
import { Settings } from "./pages/Settings";
import { StoreProvider, useStore, type Page } from "./store";

const NAV: { page: Page; label: string }[] = [
  { page: "dashboard", label: "Dashboard" },
  { page: "explorer", label: "Explorer" },
  { page: "cleanup", label: "Cleanup" },
  { page: "duplicates", label: "Duplicates" },
  { page: "settings", label: "Settings" },
];

function Shell() {
  const { page, setPage, message, setMessage, info, settings } = useStore();
  return (
    <div className="flex h-full">
      <nav className="flex w-44 shrink-0 flex-col border-r border-zinc-800 bg-zinc-950 p-3">
        <div className="mb-4 px-2 text-base font-semibold tracking-tight text-zinc-100">
          Disk<span className="text-teal-400">Sage</span>
        </div>
        {NAV.map((item) => (
          <button
            key={item.page}
            type="button"
            onClick={() => setPage(item.page)}
            className={`mb-0.5 rounded-md px-2 py-1.5 text-left ${
              page === item.page ? "bg-zinc-800 text-zinc-100" : "text-zinc-400 hover:bg-zinc-900 hover:text-zinc-100"
            }`}
          >
            {item.label}
          </button>
        ))}
        <div className="mt-auto flex flex-col gap-1 px-2 text-[11px] leading-snug text-zinc-500">
          {settings?.dryRun && <span className="text-sky-300">Dry-run mode is on</span>}
          <span>{info?.elevated ? "Running as administrator" : "Running as normal user"}</span>
        </div>
      </nav>

      <main className="flex min-w-0 flex-1 flex-col">
        {message && (
          <div className="m-4 mb-0 flex shrink-0 items-start gap-3 rounded-md border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-amber-100">
            <span className="min-w-0 flex-1 select-text break-words">{message}</span>
            <button type="button" className="text-amber-300 hover:text-amber-100" onClick={() => setMessage("")} aria-label="Dismiss">
              ✕
            </button>
          </div>
        )}
        <div className="min-h-0 flex-1">
          {page === "dashboard" && <Dashboard />}
          {page === "explorer" && <Explorer />}
          {page === "cleanup" && <Cleanup />}
          {page === "duplicates" && <Duplicates />}
          {page === "settings" && <Settings />}
        </div>
      </main>

      <ContextMenu />
      <WhyDialog />
      <CleanupDialog />
    </div>
  );
}

export default function App() {
  return (
    <StoreProvider>
      <Shell />
    </StoreProvider>
  );
}
