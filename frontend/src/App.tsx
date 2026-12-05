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
  const { snapshot, loading, error, refresh, execute, toast, selectedNodeId, setSelectedNodeId } = useMesh();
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
        <div className="flex h-9 w-9 items-center justify-center rounded-md border border-hairline bg-elevated">
          <Network size={17} className="text-blue-400" />
        </div>
        <p className="mt-3 text-[12px] font-semibold tracking-wide text-slate-300">MeshDesk</p>
        <div className="mt-1.5 flex items-center gap-1.5">
          <Loader2 size={10} className="spin text-slate-500" />
          <span className="mono text-[11px] uppercase tracking-[0.08em] text-slate-600">
            connecting to mesh control plane
          </span>
        </div>
      </div>
    );
  }

  if (!snapshot) {
    return (
      <div className="window-shell flex h-screen w-screen flex-col items-center justify-center">
        <ShieldAlert size={20} className="text-red-400" />
        <p className="mt-2 text-[12px] font-medium text-slate-200">无法连接 MeshDesk 控制平面</p>
        <p className="mono mt-1 max-w-md break-words text-center text-[11px] leading-relaxed text-slate-600">
          {error}
        </p>
        <button
          type="button"
          className="native-btn native-btn-primary mt-3"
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
    <div className="flex h-screen w-screen flex-col overflow-hidden window-shell">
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
