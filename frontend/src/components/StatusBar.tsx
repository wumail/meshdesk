import { useEffect, useState } from "react";
import { Clock3, Crosshair, Power, ShieldAlert, Wifi } from "lucide-react";
import { api } from "../lib/ipc";
import { cn } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { NodeGlyph } from "./NodeVisuals";
import { Switch } from "./ui";

export function StatusBar() {
  const { snapshot, execute } = useMesh();
  const [clock, setClock] = useState(() => new Date());

  useEffect(() => {
    const timer = window.setInterval(() => setClock(new Date()), 1_000);
    return () => window.clearInterval(timer);
  }, []);

  if (!snapshot) return null;

  const local = snapshot.nodes.find((node) => node.node_id === snapshot.local_node_id);
  const focused = snapshot.nodes.find((node) => node.node_id === snapshot.focused_node_id);
  const online = snapshot.nodes.filter((node) => node.status === "online").length;
  const slot = focused
    ? Object.entries(snapshot.topology.hotkey_slots).find(([, id]) => id === focused.node_id)?.[0]
    : null;

  return (
    <header className="relative z-20 flex h-[62px] shrink-0 items-center justify-between gap-4 border-b border-white/[0.06] bg-[#080c15]/70 px-4 backdrop-blur-xl lg:px-6">
      <div className="flex min-w-0 items-center gap-3">
        <div className="flex items-center gap-2.5 rounded-xl border border-white/[0.07] bg-white/[0.025] py-1.5 pl-1.5 pr-3">
          <NodeGlyph os={local?.os ?? "mac_os"} local size="sm" />
          <div className="min-w-0">
            <div className="flex items-center gap-1.5">
              <span className="max-w-[160px] truncate text-[12px] font-medium text-slate-200">
                {local?.name ?? "Local Node"}
              </span>
              <span className="badge h-[16px] border-teal-300/20 bg-teal-400/10 px-1.5 text-[8px] text-teal-200">
                LOCAL
              </span>
            </div>
            <div className="mt-0.5 flex items-center gap-1 font-mono text-[8.5px] uppercase tracking-[0.1em] text-slate-600">
              <Wifi size={8} className="text-teal-400/80" />
              {online}/{snapshot.nodes.length} nodes online
            </div>
          </div>
        </div>

        <div className="hidden h-7 w-px bg-white/[0.07] sm:block" />

        <div
          className={cn(
            "hidden items-center gap-2 rounded-lg border px-2.5 py-1.5 sm:flex",
            snapshot.kvm_enabled && focused
              ? "border-teal-300/20 bg-teal-400/[0.06]"
              : "border-white/[0.07] bg-white/[0.02]",
          )}
        >
          <Crosshair
            size={12}
            className={snapshot.kvm_enabled ? "text-teal-300" : "text-slate-600"}
          />
          <span className="font-mono text-[8.5px] uppercase tracking-[0.14em] text-slate-500">
            KVM Focus
          </span>
          <span
            className={cn(
              "max-w-[150px] truncate text-[11px] font-medium",
              snapshot.kvm_enabled ? "text-slate-200" : "text-slate-500",
            )}
          >
            {focused?.name ?? "—"}
          </span>
          {slot ? (
            <span className="badge h-[17px] border-white/10 px-1.5 text-[8.5px] text-slate-400">
              Opt+{slot}
            </span>
          ) : null}
        </div>
      </div>

      <div className="flex shrink-0 items-center gap-2.5">
        <div className="hidden items-center gap-2 font-mono text-[10px] tabular-nums text-slate-500 md:flex">
          <Clock3 size={11} className="text-slate-600" />
          {clock.toLocaleTimeString("zh-CN", { hour12: false })}
        </div>

        <div className="flex items-center gap-2 rounded-lg border border-white/[0.07] bg-white/[0.025] px-2.5 py-1.5">
          <Power size={12} className={snapshot.kvm_enabled ? "text-teal-300" : "text-slate-500"} />
          <span className="font-mono text-[8.5px] uppercase tracking-[0.13em] text-slate-500">
            Global KVM
          </span>
          <span
            className={cn(
              "font-mono text-[9px] font-semibold tracking-wider",
              snapshot.kvm_enabled ? "text-teal-200" : "text-slate-500",
            )}
          >
            {snapshot.kvm_enabled ? "ON" : "OFF"}
          </span>
          <Switch
            checked={snapshot.kvm_enabled}
            label="Global KVM toggle"
            onChange={(next) =>
              void execute(() => api.toggleKvmEnabled(next), {
                success: next ? "Global KVM 已启用" : "Global KVM 已暂停",
              })
            }
          />
        </div>

        <button
          type="button"
          className="group relative flex h-[34px] items-center gap-2 rounded-lg border border-rose-400/35 bg-gradient-to-b from-rose-500/20 to-rose-700/10 px-3 text-rose-100 shadow-[0_0_24px_-10px_rgba(251,113,133,0.75)] transition hover:border-rose-300/60 hover:from-rose-500/30 hover:to-rose-700/20"
          onClick={() =>
            void execute(() => api.triggerPanicRelease(), {
              success: "Panic escape 已触发：释放全部按键并停止 KVM",
            })
          }
          title="Panic Escape — 立即释放所有输入 (Ctrl+Alt+Shift+Esc)"
        >
          <ShieldAlert size={14} className="text-rose-300" />
          <span className="hidden text-[11.5px] font-semibold tracking-wide sm:inline">Panic Escape</span>
          <span className="hidden rounded border border-rose-300/20 bg-black/20 px-1.5 py-0.5 font-mono text-[8px] tracking-wider text-rose-200/80 lg:inline">
            Ctrl+Alt+Shift+Esc
          </span>
        </button>
      </div>
    </header>
  );
}
