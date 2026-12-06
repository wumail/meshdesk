import { useCallback, useEffect, useRef, useState } from "react";
import type { Update } from "@tauri-apps/plugin-updater";
import { isTauri } from "./ipc";

export const APP_VERSION = "0.1.13";
export const RELEASES_URL = "https://github.com/wumail/meshdesk/releases";

export function useAppVersion(): string {
  const [version, setVersion] = useState(APP_VERSION);
  useEffect(() => {
    if (!isTauri) return;
    let cancelled = false;
    void import("@tauri-apps/api/app")
      .then(({ getVersion }) => getVersion())
      .then((v) => {
        if (!cancelled && v) setVersion(v);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, []);
  return version;
}

export type UpdaterStatus =
  | "idle"
  | "checking"
  | "up_to_date"
  | "available"
  | "downloading"
  | "installing"
  | "ready_to_restart"
  | "error";

export interface UpdaterSnapshot {
  status: UpdaterStatus;
  currentVersion: string;
  latestVersion: string | null;
  notes: string | null;
  pubDate: string | null;
  downloadedBytes: number;
  totalBytes: number | null;
  progressPct: number;
  error: string | null;
  checkedAt: string | null;
  isPreview: boolean;
}

export interface UseAppUpdaterResult {
  state: UpdaterSnapshot;
  checkForUpdate: (options?: { silent?: boolean }) => Promise<boolean>;
  installUpdate: () => Promise<void>;
  relaunchNow: () => Promise<void>;
}

function formatUpdaterError(err: unknown): string {
  const msg = err instanceof Error ? err.message : String(err);
  const lower = msg.toLowerCase();
  if (lower.includes("404") || lower.includes("could not fetch") || lower.includes("latest.json")) {
    return "未找到已签名的更新清单 (latest.json)。请确认最新 Release 已启用签名构建，或前往 GitHub Releases 手动下载。";
  }
  if (lower.includes("network") || lower.includes("timeout") || lower.includes("dns") || lower.includes("connect")) {
    return `网络连接更新服务器失败：${msg}`;
  }
  if (lower.includes("signature") || lower.includes("pubkey") || lower.includes("minisign")) {
    return `更新包签名校验失败，已中止安装：${msg}`;
  }
  return msg;
}

export function useAppUpdater({
  onAvailable,
  onError,
}: {
  onAvailable?: (version: string) => void;
  onError?: (message: string) => void;
} = {}): UseAppUpdaterResult {
  const liveVersion = useAppVersion();
  const [state, setState] = useState<UpdaterSnapshot>({
    status: "idle",
    currentVersion: APP_VERSION,
    latestVersion: null,
    notes: null,
    pubDate: null,
    downloadedBytes: 0,
    totalBytes: null,
    progressPct: 0,
    error: null,
    checkedAt: null,
    isPreview: !isTauri,
  });

  useEffect(() => {
    setState((prev) =>
      prev.currentVersion === liveVersion ? prev : { ...prev, currentVersion: liveVersion },
    );
  }, [liveVersion]);

  const pendingUpdate = useRef<Update | null>(null);
  const checkingRef = useRef(false);

  useEffect(() => {
    if (!isTauri) return;
    let cancelled = false;
    void import("@tauri-apps/api/app")
      .then(({ getVersion }) => getVersion())
      .then((version) => {
        if (!cancelled && version) {
          setState((prev) => ({ ...prev, currentVersion: version }));
        }
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    return () => {
      const stale = pendingUpdate.current;
      pendingUpdate.current = null;
      if (stale) void stale.close().catch(() => {});
    };
  }, []);

  const checkForUpdate = useCallback(
    async (options?: { silent?: boolean }): Promise<boolean> => {
      if (checkingRef.current) return false;
      checkingRef.current = true;
      setState((prev) => ({
        ...prev,
        status: "checking",
        error: null,
      }));

      try {
        if (!isTauri) {
          await new Promise((resolve) => window.setTimeout(resolve, 420));
          setState((prev) => ({
            ...prev,
            status: "up_to_date",
            latestVersion: null,
            notes: null,
            pubDate: null,
            error: null,
            checkedAt: new Date().toISOString(),
            isPreview: true,
          }));
          return false;
        }

        const { check } = await import("@tauri-apps/plugin-updater");
        const update = await check({ timeout: 15_000 });
        const previous = pendingUpdate.current;
        if (previous && previous !== update) {
          void previous.close().catch(() => {});
        }
        pendingUpdate.current = update;

        if (update) {
          setState((prev) => ({
            ...prev,
            status: "available",
            currentVersion: update.currentVersion || prev.currentVersion,
            latestVersion: update.version,
            notes: update.body ?? null,
            pubDate: update.date ?? null,
            downloadedBytes: 0,
            totalBytes: null,
            progressPct: 0,
            error: null,
            checkedAt: new Date().toISOString(),
          }));
          onAvailable?.(update.version);
          return true;
        }

        setState((prev) => ({
          ...prev,
          status: "up_to_date",
          latestVersion: null,
          notes: null,
          pubDate: null,
          error: null,
          checkedAt: new Date().toISOString(),
        }));
        return false;
      } catch (err) {
        const message = formatUpdaterError(err);
        setState((prev) => ({
          ...prev,
          status: options?.silent ? "idle" : "error",
          error: options?.silent ? null : message,
          checkedAt: new Date().toISOString(),
        }));
        if (!options?.silent) onError?.(message);
        return false;
      } finally {
        checkingRef.current = false;
      }
    },
    [onAvailable, onError],
  );

  const relaunchNow = useCallback(async () => {
    if (!isTauri) return;
    try {
      const { invoke } = await import("@tauri-apps/api/core");
      await invoke("relaunch_app");
    } catch {
      const { relaunch } = await import("@tauri-apps/plugin-process");
      await relaunch();
    }
  }, []);

  const installUpdate = useCallback(async () => {
    const update = pendingUpdate.current;
    if (!isTauri || !update) return;

    setState((prev) => ({
      ...prev,
      status: "downloading",
      downloadedBytes: 0,
      totalBytes: null,
      progressPct: 0,
      error: null,
    }));

    let downloaded = 0;
    let total: number | null = null;

    try {
      await update.downloadAndInstall((event) => {
        if (event.event === "Started") {
          downloaded = 0;
          total = event.data.contentLength ?? null;
          setState((prev) => ({
            ...prev,
            status: "downloading",
            downloadedBytes: 0,
            totalBytes: total,
            progressPct: 0,
          }));
        } else if (event.event === "Progress") {
          downloaded += event.data.chunkLength;
          const pct =
            total && total > 0 ? Math.min(100, Math.round((downloaded / total) * 100)) : 0;
          setState((prev) => ({
            ...prev,
            status: "downloading",
            downloadedBytes: downloaded,
            totalBytes: total,
            progressPct: pct,
          }));
        } else if (event.event === "Finished") {
          setState((prev) => ({
            ...prev,
            status: "installing",
            downloadedBytes: total ?? downloaded,
            totalBytes: total,
            progressPct: 100,
          }));
        }
      });

      pendingUpdate.current = null;
      setState((prev) => ({
        ...prev,
        status: "ready_to_restart",
        progressPct: 100,
      }));
      await relaunchNow();
    } catch (err) {
      const message = formatUpdaterError(err);
      setState((prev) => ({
        ...prev,
        status: "error",
        error: message,
      }));
      onError?.(message);
    }
  }, [onError, relaunchNow]);

  return { state, checkForUpdate, installUpdate, relaunchNow };
}
