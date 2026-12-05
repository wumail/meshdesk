import {
  Activity,
  Clipboard,
  Keyboard,
  Network,
  SquareTerminal,
  Zap,
} from "lucide-react";
import { isTauri } from "../lib/ipc";
import { cn } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { StatusDot } from "./ui";

export type PageKey = "topology" | "keymap" | "clipboard" | "terminal" | "audit";

const NAV_ITEMS: Array<{
  key: PageKey;
  icon: typeof Network;
  zh: string;
  en: string;
}> = [
  { key: "topology", icon: Network, zh: "多机拓扑", en: "Topology Canvas" },
  { key: "keymap", icon: Keyboard, zh: "键位映射", en: "Keymap Studio" },
  { key: "clipboard", icon: Clipboard, zh: "剪贴板 & 文件", en: "Clipboard Transfer" },
  { key: "terminal", icon: SquareTerminal, zh: "远程终端", en: "Terminal & Tasks" },
  { key: "audit", icon: Activity, zh: "审计 & 监控", en: "Audit & Fleet" },
];

export function NavRail({
  active,
  onChange,
}: {
  active: PageKey;
  onChange: (page: PageKey) => void;
}) {
  const { snapshot } = useMesh();
  const local = snapshot?.nodes.find((node) => node.node_id === snapshot.local_node_id);
  const runningTasks = snapshot
    ? Object.values(snapshot.task_statuses).filter((status) => status.running).length
    : 0;
  const liveSessions = snapshot?.pty_sessions.filter((session) => session.alive).length ?? 0;
  const auditAlerts = snapshot?.audit_events.filter((event) => event.severity !== "info").length ?? 0;

  return (
    <aside className="relative z-10 flex h-full w-[232px] shrink-0 flex-col border-r border-white/[0.06] bg-[#080c15]/80 backdrop-blur-xl max-xl:w-[76px]">
      <div className="flex items-center gap-3 px-4 pb-5 pt-5 max-xl:justify-center max-xl:px-2">
        <div className="relative flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-teal-300/25 bg-gradient-to-br from-teal-400/20 via-cyan-400/10 to-indigo-400/10 shadow-[0_0_28px_-10px_rgba(94,234,212,0.65)]">
          <Network size={19} className="text-teal-200" />
          <span className="absolute -bottom-0.5 -right-0.5 h-2.5 w-2.5 rounded-full border-2 border-[#080c15] bg-teal-300" />
        </div>
        <div className="min-w-0 max-xl:hidden">
          <div className="flex items-baseline gap-1.5">
            <span className="text-[15px] font-semibold tracking-[0.08em] text-slate-100">MESHDESK</span>
            <span className="font-mono text-[8px] tracking-[0.2em] text-teal-300/70">v0.1</span>
          </div>
          <p className="mt-0.5 truncate text-[9.5px] uppercase tracking-[0.16em] text-slate-500">
            Multi-node control plane
          </p>
        </div>
      </div>

      <div className="px-2.5 max-xl:px-2">
        <div className="panel-title mb-2 px-2 max-xl:hidden">Workspace</div>
        <nav className="flex flex-col gap-1">
          {NAV_ITEMS.map((item) => {
            const Icon = item.icon;
            const isActive = item.key === active;
            const count =
              item.key === "terminal"
                ? liveSessions
                : item.key === "audit"
                  ? runningTasks
                  : 0;
            return (
              <button
                key={item.key}
                type="button"
                onClick={() => onChange(item.key)}
                className={cn("nav-item group", isActive && "nav-item-active", "max-xl:justify-center max-xl:px-2")}
                title={`${item.zh} · ${item.en}`}
              >
                <Icon
                  size={17}
                  className={cn(
                    "shrink-0 transition-colors",
                    isActive ? "text-teal-200" : "text-slate-500 group-hover:text-slate-300",
                  )}
                />
                <span className="min-w-0 flex-1 max-xl:hidden">
                  <span className="block truncate text-[12.5px] font-medium tracking-tight">{item.zh}</span>
                  <span className="mt-0.5 block truncate font-mono text-[8.5px] uppercase tracking-[0.12em] text-slate-600">
                    {item.en}
                  </span>
                </span>
                {count > 0 ? (
                  <span className="badge h-[18px] border-teal-300/20 bg-teal-400/10 px-1.5 text-[9px] text-teal-200 max-xl:absolute max-xl:right-1 max-xl:top-1">
                    {count}
                  </span>
                ) : null}
              </button>
            );
          })}
        </nav>
      </div>

      <div className="mt-5 px-2.5 max-xl:hidden">
        <div className="panel-title mb-2 px-2">Live transport</div>
        <div className="rounded-xl border border-white/[0.06] bg-white/[0.02] p-3">
          <div className="flex items-center justify-between">
            <span className="flex items-center gap-1.5 text-[10.5px] text-slate-400">
              <Zap size={11} className="text-teal-300" />
              KVM
            </span>
            <span className="font-mono text-[9.5px] uppercase tracking-wider text-teal-200">
              {snapshot?.kvm_enabled ? "Armed" : "Off"}
            </span>
          </div>
          <div className="mt-2 flex items-center justify-between">
            <span className="text-[10.5px] text-slate-400">PTY</span>
            <span className="font-mono text-[9.5px] text-slate-300">{liveSessions} sessions</span>
          </div>
          <div className="mt-2 flex items-center justify-between">
            <span className="text-[10.5px] text-slate-400">Tasks</span>
            <span className="font-mono text-[9.5px] text-slate-300">{runningTasks} running</span>
          </div>
          <div className="mt-2.5 flex items-center gap-1.5 border-t border-white/[0.06] pt-2.5">
            <StatusDot status={local?.status ?? "online"} />
            <span className="truncate text-[10px] text-slate-500">{local?.name ?? "local node"}</span>
          </div>
        </div>
      </div>

      <div className="mt-auto px-3 pb-4 pt-4 max-xl:px-2">
        <div className="rounded-xl border border-white/[0.06] bg-black/20 p-2.5 max-xl:hidden">
          <div className="flex items-center gap-2">
            <span
              className={cn(
                "flex h-6 w-6 items-center justify-center rounded-md border font-mono text-[8px] font-bold",
                isTauri
                  ? "border-teal-300/25 bg-teal-400/10 text-teal-200"
                  : "border-indigo-300/25 bg-indigo-400/10 text-indigo-200",
              )}
            >
              {isTauri ? "TA" : "MK"}
            </span>
            <div className="min-w-0">
              <p className="text-[10px] font-medium text-slate-300">
                {isTauri ? "Tauri Native" : "Preview Mock"}
              </p>
              <p className="font-mono text-[8.5px] uppercase tracking-[0.12em] text-slate-600">
                {isTauri ? "invoke + listen" : "3-node sandbox"}
              </p>
            </div>
          </div>
          <p className="mt-2 border-t border-white/[0.05] pt-2 font-mono text-[8.5px] leading-relaxed text-slate-600">
            PANIC <span className="text-rose-300/80">Ctrl+Alt+Shift+Esc</span>
          </p>
        </div>
        <p className="mt-3 px-1 text-center font-mono text-[8px] uppercase tracking-[0.16em] text-slate-700 max-xl:hidden">
          local-first · e2e encrypted
        </p>
      </div>
    </aside>
  );
}
