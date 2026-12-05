import { useCallback, useEffect, useRef, useState, type ComponentType } from "react";
import { Loader2, ShieldAlert } from "lucide-react";
import { BrandMark } from "./components/BrandMark";
import { CommandPalette } from "./components/CommandPalette";
import { DeviceSidebar } from "./components/DeviceSidebar";
import { PairingModal } from "./components/PairingModal";
import { StatusBar } from "./components/StatusBar";
import { TopToolbar } from "./components/TopToolbar";
import { UpdateModal } from "./components/UpdateModal";
import { ToastStack } from "./components/ui";
import { api, isTauri, type RuntimeStats } from "./lib/ipc";
import { useAppUpdater } from "./lib/updater";
import { VIEWS, type DesktopPageProps, type TerminalRequest, type ViewKey } from "./lib/views";
import { MeshProvider, useMesh } from "./store/MeshProvider";
import { TopologyCanvasPage } from "./pages/TopologyCanvasPage";
import { KeymapStudioPage } from "./pages/KeymapStudioPage";
import { ClipboardTransferPage } from "./pages/ClipboardTransferPage";
import { TerminalTasksPage } from "./pages/TerminalTasksPage";
import { AuditFleetPage } from "./pages/AuditFleetPage";
import type { DiscoveredPeer } from "./types/mesh";

const PAGES: Record<ViewKey, ComponentType<DesktopPageProps>> = {
  topology: TopologyCanvasPage,
  keymap: KeymapStudioPage,
  clipboard: ClipboardTransferPage,
  terminal: TerminalTasksPage,
  audit: AuditFleetPage,
};

function AppContent() {
  const { snapshot, loading, error, refresh, execute, toast, setSelectedNodeId } = useMesh();
  const [view, setView] = useState<ViewKey>("topology");
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [pairingOpen, setPairingOpen] = useState(false);
  const [updateOpen, setUpdateOpen] = useState(false);
  const [pairingPeer, setPairingPeer] = useState<DiscoveredPeer | null>(null);
  const [terminalRequest, setTerminalRequest] = useState<TerminalRequest | null>(null);
  const [runtimeStats, setRuntimeStats] = useState<RuntimeStats | null>(null);
  const [lightweightHidden, setLightweightHidden] = useState(false);
  const requestSeq = useRef(0);

  const updater = useAppUpdater({
    onAvailable: (version) => toast(`发现 MeshDesk 新版本 v${version}，点击右下角版本号即可升级`, "info"),
    onError: (msg) => toast(`检查更新失败：${msg}`, "error"),
  });

  const goView = useCallback((next: ViewKey) => setView(next), []);

  const openTerminal = useCallback(
    (nodeId: string) => {
      setSelectedNodeId(nodeId);
      requestSeq.current += 1;
      setTerminalRequest({ nodeId, nonce: requestSeq.current });
      setView("terminal");
    },
    [setSelectedNodeId],
  );

  const openPairing = useCallback((peer?: DiscoveredPeer) => {
    setPairingPeer(peer ?? null);
    setPairingOpen(true);
  }, []);

  const openUpdates = useCallback(() => {
    setUpdateOpen(true);
    if (
      updater.state.status === "idle" ||
      updater.state.status === "up_to_date" ||
      updater.state.status === "error"
    ) {
      void updater.checkForUpdate();
    }
  }, [updater]);

  const enterLightweight = useCallback(() => {
    if (!isTauri) {
      toast("提示：在桌面端点击将销毁主窗口 WebView 并弹出轻量化 Mini 控制台（预览模式可访问 ?mode=mini 查看）", "info");
      return;
    }
    void api.enterLightweightMode(true).catch((err) => {
      toast(`进入轻量模式失败：${String(err)}`, "error");
    });
  }, [toast]);

  useEffect(() => {
    if (typeof window === "undefined") return;
    const params = new URLSearchParams(window.location.search);
    const paramView = params.get("view") as ViewKey | null;
    const paramNode = params.get("node");
    const paramAction = params.get("action");
    if (paramNode) setSelectedNodeId(paramNode);
    if (paramView && VIEWS.some((item) => item.key === paramView)) {
      setView(paramView);
    }
    if (paramAction === "pairing") {
      setPairingPeer(null);
      setPairingOpen(true);
    } else if (paramAction === "updates") {
      setUpdateOpen(true);
      void updater.checkForUpdate();
    } else if (paramAction === "terminal" && paramNode) {
      openTerminal(paramNode);
    }
  }, []);

  useEffect(() => {
    if (!isTauri) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen<{ view?: string | null; nodeId?: string | null; action?: string | null }>(
          "mesh:navigate",
          (event) => {
            const payload = event.payload ?? {};
            if (payload.nodeId) setSelectedNodeId(payload.nodeId);
            if (payload.view && VIEWS.some((item) => item.key === payload.view)) {
              setView(payload.view as ViewKey);
            }
            if (payload.action === "pairing") {
              openPairing();
            } else if (payload.action === "updates") {
              openUpdates();
            } else if (payload.action === "terminal" && payload.nodeId) {
              openTerminal(payload.nodeId);
            }
          },
        ),
      )
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [openPairing, openTerminal, openUpdates, setSelectedNodeId]);

  const toggleCloseToLightweight = useCallback(() => {
    const next = !(runtimeStats?.closeToLightweight ?? true);
    void api
      .setCloseToLightweight(next)
      .then((saved) => {
        setRuntimeStats((prev) => (prev ? { ...prev, closeToLightweight: saved } : prev));
        toast(
          saved ? "关闭窗口时将自动转入后台轻量模式" : "关闭窗口时将直接退出 MeshDesk",
          "info",
        );
      })
      .catch((err) => {
        toast(`切换设置失败：${String(err)}`, "error");
      });
  }, [runtimeStats?.closeToLightweight, toast]);

  const toggleAutostart = useCallback(() => {
    const next = !(runtimeStats?.autostartEnabled ?? false);
    void api
      .setAutostartEnabled(next)
      .then((saved) => {
        setRuntimeStats((prev) => (prev ? { ...prev, autostartEnabled: saved } : prev));
        toast(
          saved ? "已开启开机静默自启（后台轻量）" : "已关闭开机自启",
          "info",
        );
      })
      .catch((err) => {
        toast(`设置开机自启失败：${String(err)}`, "error");
      });
  }, [runtimeStats?.autostartEnabled, toast]);

  useEffect(() => {
    if (!isTauri) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen<boolean>("mesh:lightweight", (event) => {
          if (cancelled) return;
          const hidden = Boolean(event.payload);
          setLightweightHidden(hidden);
          if (!hidden) {
            void refresh();
          }
        }),
      )
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [refresh]);

  useEffect(() => {
    if (lightweightHidden) return;
    let cancelled = false;
    const poll = () => {
      void api
        .getRuntimeStats()
        .then((stats) => {
          if (!cancelled) setRuntimeStats(stats);
        })
        .catch(() => {});
    };
    poll();
    const timer = window.setInterval(poll, 10_000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [lightweightHidden]);

  useEffect(() => {
    if (!isTauri) return;
    const timer = window.setTimeout(() => {
      void updater.checkForUpdate({ silent: true });
    }, 5_000);
    return () => window.clearTimeout(timer);
  }, []);

  useEffect(() => {
    if (!isTauri) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen("mesh:check-update", () => {
          setUpdateOpen(true);
          void updater.checkForUpdate();
        }),
      )
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [openUpdates]);

  useEffect(() => {
    const current = VIEWS.find((item) => item.key === view);
    document.title = current ? `MeshDesk · ${current.hint}` : "MeshDesk";
  }, [view]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const modifier = event.metaKey || event.ctrlKey;
      if (event.ctrlKey && event.altKey && event.shiftKey && event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        void execute(() => api.triggerPanicRelease(), {
          success: "Panic 已触发：已释放全部按键并停止 KVM",
        });
        return;
      }
      if (modifier && !event.altKey && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setPaletteOpen((prev) => !prev);
        return;
      }
      if (modifier && !event.altKey && !event.shiftKey && /^[1-5]$/.test(event.key)) {
        const next = VIEWS[Number(event.key) - 1];
        if (next) {
          event.preventDefault();
          setView(next.key);
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [execute]);

  if (lightweightHidden) {
    return <div className="h-screen w-screen bg-transparent" />;
  }

  if (!snapshot && loading) {
    return (
      <div className="window-shell flex h-screen w-screen flex-col items-center justify-center">
        <BrandMark size={52} />
        <p className="mt-4 text-[14px] font-semibold tracking-wide text-slate-200">MeshDesk</p>
        <div className="mt-2 flex items-center gap-2 text-[#7d8696]">
          <Loader2 size={13} className="spin" />
          <span className="mono text-[11.5px]">正在连接本地控制平面…</span>
        </div>
      </div>
    );
  }

  if (!snapshot) {
    return (
      <div className="window-shell flex h-screen w-screen flex-col items-center justify-center px-6 text-center">
        <div className="flex h-12 w-12 items-center justify-center rounded-2xl border border-red-400/25 bg-red-500/10 text-red-400">
          <ShieldAlert size={22} />
        </div>
        <p className="mt-4 text-[14px] font-semibold text-slate-200">无法连接 MeshDesk 控制平面</p>
        <p className="mono mt-1.5 max-w-md break-words text-[12px] leading-relaxed text-[#7d8696]">
          {error}
        </p>
        <button
          type="button"
          className="native-btn native-btn-primary mt-4"
          onClick={() => {
            void refresh();
            toast("正在重新连接…", "info");
          }}
        >
          重试连接
        </button>
      </div>
    );
  }

  const Page = PAGES[view];

  return (
    <div className="window-shell flex h-screen w-screen flex-col overflow-hidden">
      <TopToolbar
        view={view}
        onChangeView={goView}
        onOpenPalette={() => setPaletteOpen(true)}
        onOpenPairing={() => openPairing()}
        onEnterLightweight={enterLightweight}
      />
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <DeviceSidebar onOpenPairing={openPairing} onOpenTerminal={openTerminal} />
        <main className="min-w-0 flex-1 overflow-hidden bg-window">
          <Page onOpenTerminal={openTerminal} terminalRequest={terminalRequest} />
        </main>
      </div>
      <StatusBar
        updater={updater.state}
        runtimeStats={runtimeStats}
        onOpenUpdates={openUpdates}
        onToggleCloseToLightweight={toggleCloseToLightweight}
        onToggleAutostart={toggleAutostart}
      />
      <ToastStack />
      <CommandPalette
        open={paletteOpen}
        onClose={() => setPaletteOpen(false)}
        onSelectView={goView}
        onOpenTerminal={openTerminal}
        onOpenPairing={() => openPairing()}
        onOpenUpdates={openUpdates}
        onEnterLightweight={enterLightweight}
      />
      <PairingModal open={pairingOpen} onClose={() => setPairingOpen(false)} initialPeer={pairingPeer} />
      <UpdateModal
        open={updateOpen}
        onClose={() => setUpdateOpen(false)}
        updater={updater.state}
        onCheck={() => void updater.checkForUpdate()}
        onInstall={() => void updater.installUpdate()}
        onRelaunch={() => void updater.relaunchNow()}
      />
    </div>
  );
}

export default function App() {
  return (
    <MeshProvider>
      <AppContent />
    </MeshProvider>
  );
}
