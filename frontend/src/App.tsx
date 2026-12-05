import { useEffect, useState, type ComponentType } from "react";
import { Loader2, Network, ShieldAlert } from "lucide-react";
import { NavRail, type PageKey } from "./components/NavRail";
import { StatusBar } from "./components/StatusBar";
import { ToastStack } from "./components/ui";
import { api } from "./lib/ipc";
import { MeshProvider, useMesh } from "./store/MeshProvider";
import { TopologyCanvasPage } from "./pages/TopologyCanvasPage";
import { KeymapStudioPage } from "./pages/KeymapStudioPage";
import { ClipboardTransferPage } from "./pages/ClipboardTransferPage";
import { TerminalTasksPage } from "./pages/TerminalTasksPage";
import { AuditFleetPage } from "./pages/AuditFleetPage";

const PAGES: Record<PageKey, ComponentType> = {
  topology: TopologyCanvasPage,
  keymap: KeymapStudioPage,
  clipboard: ClipboardTransferPage,
  terminal: TerminalTasksPage,
  audit: AuditFleetPage,
};

const PAGE_TITLES: Record<PageKey, string> = {
  topology: "多机拓扑与键鼠画布",
  keymap: "键位映射工作室",
  clipboard: "多机剪贴板 & 文件直传",
  terminal: "远程终端 & 自定义任务",
  audit: "全局审计 & 设备监控",
};

function readPageFromHash(): PageKey {
  const raw = window.location.hash.replace(/^#\/?/, "");
  return raw in PAGES ? (raw as PageKey) : "topology";
}

function AppContent() {
  const { snapshot, loading, error, refresh, execute, toast } = useMesh();
  const [page, setPage] = useState<PageKey>(() => readPageFromHash());

  useEffect(() => {
    const onHashChange = () => setPage(readPageFromHash());
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, []);

  useEffect(() => {
    document.title = `MeshDesk · ${PAGE_TITLES[page]}`;
  }, [page]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.ctrlKey && event.altKey && event.shiftKey && event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        void execute(() => api.triggerPanicRelease(), {
          success: "Panic escape 已触发：释放全部按键并停止 KVM",
        });
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [execute]);

  const navigate = (next: PageKey) => {
    setPage(next);
    if (window.location.hash !== `#${next}`) window.location.hash = next;
  };

  if (!snapshot && loading) {
    return (
      <div className="app-shell flex h-screen w-screen items-center justify-center">
        <div className="flex flex-col items-center">
          <div className="relative flex h-14 w-14 items-center justify-center rounded-2xl border border-teal-300/25 bg-gradient-to-br from-teal-400/20 to-indigo-400/10 shadow-[0_0_50px_-12px_rgba(94,234,212,0.7)]">
            <Network size={24} className="text-teal-200" />
            <span className="absolute -bottom-1 -right-1 h-3 w-3 rounded-full border-2 border-[#090d16] bg-teal-300" />
          </div>
          <p className="mt-4 text-[13px] font-medium tracking-[0.18em] text-slate-200">MESHDESK</p>
          <div className="mt-2 flex items-center gap-2 font-mono text-[9px] uppercase tracking-[0.16em] text-slate-500">
            <Loader2 size={11} className="spin text-teal-300" />
            connecting to mesh control plane
          </div>
        </div>
      </div>
    );
  }

  if (!snapshot) {
    return (
      <div className="app-shell flex h-screen w-screen items-center justify-center p-6">
        <div className="glass-strong max-w-md rounded-2xl p-6 text-center">
          <ShieldAlert size={24} className="mx-auto text-rose-300" />
          <h1 className="mt-3 text-[15px] font-semibold text-slate-100">无法连接 MeshDesk 控制平面</h1>
          <p className="mt-2 break-words font-mono text-[10px] leading-relaxed text-slate-500">{error}</p>
          <button
            type="button"
            className="btn btn-primary mt-4"
            onClick={() => {
              void refresh();
              toast("正在重新连接…", "info");
            }}
          >
            重试连接
          </button>
        </div>
      </div>
    );
  }

  const Page = PAGES[page];

  return (
    <div className="app-shell relative flex h-screen w-screen overflow-hidden">
      <div className="noise-overlay" />
      <NavRail active={page} onChange={navigate} />
      <div className="relative z-10 flex min-w-0 flex-1 flex-col">
        <StatusBar />
        <main className="min-h-0 flex-1 overflow-y-auto scroll-thin px-3 py-4 lg:px-5 lg:py-5">
          <div className="mx-auto w-full max-w-[1680px]">
            <Page />
          </div>
        </main>
      </div>
      <ToastStack />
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
