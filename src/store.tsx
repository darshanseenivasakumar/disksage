// App-wide state: the current scan, settings, and the dialogs any page can open.
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import {
  api,
  type AppInfo,
  type DriveInfo,
  type Overview,
  type Plan,
  type ScanProgressData,
  type Settings,
} from "./lib/api";

export type Page = "dashboard" | "explorer" | "cleanup" | "duplicates" | "settings";
export type ScanStatus = "idle" | "loading" | "scanning" | "ready";

export interface MenuTarget {
  x: number;
  y: number;
  /** Scan node id, when the item comes from the scan tree. */
  id?: number;
  path?: string;
  name: string;
  canDelete: boolean;
}

interface Store {
  page: Page;
  setPage: (page: Page) => void;
  info: AppInfo | null;
  drives: DriveInfo[];
  target: string;
  setTarget: (path: string) => void;
  status: ScanStatus;
  progress: ScanProgressData | null;
  overview: Overview | null;
  /** Changes whenever tree data or classification changes; caches key on it. */
  version: number;
  message: string;
  setMessage: (message: string) => void;
  settings: Settings | null;
  updateSettings: (settings: Settings) => Promise<void>;
  refresh: () => Promise<void>;
  scan: () => Promise<void>;
  cancelScan: () => void;

  menu: MenuTarget | null;
  openMenu: (target: MenuTarget) => void;
  closeMenu: () => void;
  whyId: number | null;
  showWhy: (id: number | null) => void;
  plan: Plan | null;
  /** Builds a preview and opens the confirm dialog. Nothing is deleted yet. */
  requestDelete: (request: { ids?: number[]; paths?: string[]; source: string }) => Promise<void>;
  openPlan: (plan: Plan | null) => void;
  exclude: (path: string) => Promise<void>;
}

const StoreContext = createContext<Store | null>(null);

export function useStore(): Store {
  const store = useContext(StoreContext);
  if (!store) throw new Error("useStore must be used inside StoreProvider");
  return store;
}

export function StoreProvider({ children }: { children: ReactNode }) {
  const [page, setPage] = useState<Page>("dashboard");
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [drives, setDrives] = useState<DriveInfo[]>([]);
  const [target, setTarget] = useState("");
  const [status, setStatus] = useState<ScanStatus>("loading");
  const [progress, setProgress] = useState<ScanProgressData | null>(null);
  const [overview, setOverview] = useState<Overview | null>(null);
  const [version, setVersion] = useState(0);
  const [message, setMessage] = useState("");
  const [settings, setSettings] = useState<Settings | null>(null);
  const [menu, setMenu] = useState<MenuTarget | null>(null);
  const [whyId, setWhyId] = useState<number | null>(null);
  const [plan, setPlan] = useState<Plan | null>(null);
  const started = useRef(false);

  const fail = useCallback((error: unknown) => setMessage(String(error)), []);

  const refreshDrives = useCallback(async () => {
    const list = await api.listDrives();
    setDrives(list);
    setTarget((current) => current || list[0]?.path || "");
  }, []);

  /** Re-reads the overview after anything that changes classification. */
  const refresh = useCallback(async () => {
    try {
      setOverview(await api.getOverview());
      setVersion((current) => current + 1);
    } catch (error) {
      fail(error);
    }
  }, [fail]);

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    (async () => {
      try {
        const [appInfo, loadedSettings] = await Promise.all([api.appInfo(), api.getSettings()]);
        setInfo(appInfo);
        // Developer aid: DISKSAGE_PAGE=cleanup opens straight on that page.
        const startPage = appInfo.startPage?.split(":")[0];
        if (startPage && ["dashboard", "explorer", "cleanup", "duplicates", "settings"].includes(startPage)) {
          setPage(startPage as Page);
        }
        setSettings(loadedSettings);
        if (appInfo.rulesError) setMessage(appInfo.rulesError);
        await refreshDrives();
        // Show the last scan straight away if one is cached.
        const cached = await api.loadCachedScan();
        if (cached) {
          setTarget(cached.rootPath);
          setOverview(await api.getOverview());
          setVersion((current) => current + 1);
          setStatus("ready");
        } else {
          setStatus("idle");
        }
      } catch (error) {
        fail(error);
        setStatus("idle");
      }
    })();
  }, [fail, refreshDrives]);

  const scan = useCallback(async () => {
    if (!target || status === "scanning") return;
    const before = overview;
    setStatus("scanning");
    setProgress(null);
    setMessage("");
    let finished = false;
    try {
      await api.startScan(target, (event) => {
        if (event.event === "progress") setProgress(event.data);
        else if (event.event === "finished") finished = true;
        else if (event.event === "cancelled") setMessage("Scan cancelled.");
        else if (event.event === "failed") setMessage(event.data.message);
      });
      if (finished) {
        setOverview(await api.getOverview());
        setVersion((current) => current + 1);
        setStatus("ready");
        void refreshDrives();
        return;
      }
    } catch (error) {
      fail(error);
    }
    setStatus(before ? "ready" : "idle");
  }, [target, status, overview, fail, refreshDrives]);

  const updateSettings = useCallback(
    async (next: Settings) => {
      try {
        const saved = await api.saveSettings(next);
        const exclusionsChanged = JSON.stringify(saved.exclusions) !== JSON.stringify(settings?.exclusions);
        setSettings(saved);
        if (exclusionsChanged && overview) await refresh();
      } catch (error) {
        fail(error);
      }
    },
    [settings, overview, refresh, fail],
  );

  const requestDelete = useCallback(
    async (request: { ids?: number[]; paths?: string[]; source: string }) => {
      try {
        setPlan(await api.previewCleanup(request.ids ?? [], request.paths ?? [], request.source));
      } catch (error) {
        fail(error);
      }
    },
    [fail],
  );

  const exclude = useCallback(
    async (path: string) => {
      try {
        setSettings(await api.addExclusion(path));
        if (overview) await refresh();
        setMessage(`Excluded from cleanup: ${path}`);
      } catch (error) {
        fail(error);
      }
    },
    [overview, refresh, fail],
  );

  const store = useMemo<Store>(
    () => ({
      page,
      setPage,
      info,
      drives,
      target,
      setTarget,
      status,
      progress,
      overview,
      version,
      message,
      setMessage,
      settings,
      updateSettings,
      refresh,
      scan,
      cancelScan: () => void api.cancelScan(),
      menu,
      openMenu: setMenu,
      closeMenu: () => setMenu(null),
      whyId,
      showWhy: setWhyId,
      plan,
      requestDelete,
      openPlan: setPlan,
      exclude,
    }),
    [page, info, drives, target, status, progress, overview, version, message, settings, updateSettings,
      refresh, scan, menu, whyId, plan, requestDelete, exclude],
  );

  return <StoreContext.Provider value={store}>{children}</StoreContext.Provider>;
}
