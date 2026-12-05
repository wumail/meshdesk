import { useCallback, useEffect, useRef, useState, type ComponentType } from "react";
import { Loader2, Network, ShieldAlert } from "lucide-react";
import { CommandPalette } from "./components/CommandPalette";
import { DeviceSidebar } from "./components/DeviceSidebar";
import { PairingModal } from "./components/PairingModal";
import { StatusBar } from "./components/StatusBar";
import { TopToolbar } from "./components/TopToolbar";
import { ToastStack } from "./components/ui";
import { api } from "./lib/ipc";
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
  const [pairingPeer, setPairingPeer] = useState<DiscoveredPeer | null>(null);
  const [terminalRequest, setTerminalRequest] = useState<TerminalRequest | null>(null);
  const requestSeq = useRef(0);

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

  if (!snapshot && loading) {
    return (
      <div className="window-shell flex h-screen w-screen flex-col items-center justify-center">
        <div className="flex h-12 w-12 items-center justify-center rounded-2xl border border-white/12 bg-[#171b23] shadow-[inset_0_1px_0_rgba(255,255,255,0.08)]">
          <Network size={22} className="text-blue-400" />
        </div>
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
      />
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <DeviceSidebar onOpenPairing={openPairing} onOpenTerminal={openTerminal} />
        <main className="min-w-0 flex-1 overflow-hidden bg-window">
          <Page onOpenTerminal={openTerminal} terminalRequest={terminalRequest} />
        </main>
      </div>
      <StatusBar />
      <ToastStack />
      <CommandPalette
        open={paletteOpen}
        onClose={() => setPaletteOpen(false)}
        onSelectView={goView}
        onOpenTerminal={openTerminal}
        onOpenPairing={() => openPairing()}
      />
      <PairingModal open={pairingOpen} onClose={() => setPairingOpen(false)} initialPeer={pairingPeer} />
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
