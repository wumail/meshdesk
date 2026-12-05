import { ShieldAlert, ShieldCheck, Wifi } from "lucide-react";
import type { DiscoveredPeer } from "../types/mesh";
import { cn, pct } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { NodeGlyph } from "./NodeVisuals";
import { StatusDot } from "./ui";

export function DeviceSidebar({
  onOpenPairing,
  onOpenTerminal,
}: {
  onOpenPairing: (peer?: DiscoveredPeer) => void;
  onOpenTerminal: (nodeId: string) => void;
}) {
  const { snapshot, selectedNodeId, setSelectedNodeId } = useMesh();
  if (!snapshot) return null;

  const nodes = snapshot.nodes;
  const online = nodes.filter((node) => node.status === "online").length;
  const local = nodes.find((node) => node.node_id === snapshot.local_node_id);
  const privilegeOk =
    local?.os === "mac_os"
      ? Boolean(local.has_accessibility)
      : local?.os === "windows"
        ? Boolean(local.is_elevated)
        : true;
  const privilegeLabel = local?.os === "windows" ? "管理员权限" : "辅助功能";

  return (
    <aside className="sidebar flex w-[216px] shrink-0 flex-col">
      <div className="flex h-8 shrink-0 items-center justify-between border-b border-hairline px-2.5">
        <span className="text-[11px] font-medium text-slate-300">设备节点</span>
        <span className="mono text-[11px] text-slate-500">
          {online}/{nodes.length}
        </span>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto scroll-thin py-1">
        {nodes.map((node) => {
          const telemetry = snapshot.telemetry[node.node_id];
          const selected = node.node_id === selectedNodeId;
          const focused = snapshot.kvm_enabled && node.node_id === snapshot.focused_node_id;
          const gpu = telemetry?.gpus?.length
            ? Math.max(...telemetry.gpus.map((item) => item.util_pct))
            : 0;
          return (
            <button
              key={node.node_id}
              type="button"
              onClick={() => setSelectedNodeId(node.node_id)}
              onDoubleClick={() => onOpenTerminal(node.node_id)}
              title={`${node.name} · 双击打开终端`}
              className={cn(
                "group relative flex w-full flex-col gap-1 px-2.5 py-1.5 text-left",
                selected ? "bg-blue-500/[0.13]" : "hover:bg-white/[0.035]",
                node.status === "isolated" && "opacity-80",
              )}
            >
              <span
                className={cn(
                  "absolute bottom-1 left-0 top-1 w-[2px] rounded-r",
                  focused ? "bg-emerald-500" : selected ? "bg-blue-500" : "bg-transparent",
                )}
              />
              <span className="flex w-full items-center gap-1.5">
                <NodeGlyph os={node.os} focused={focused} local={node.is_local} size="sm" />
                <StatusDot status={node.status} />
                <span className="min-w-0 flex-1 truncate text-[11px] font-medium text-slate-200">
                  {node.name}
                </span>
                {node.is_local ? (
                  <span className="native-badge h-[15px] border-emerald-500/20 bg-emerald-500/10 px-1 text-[11px] text-emerald-300">
                    本机
                  </span>
                ) : null}
                <span className="mono shrink-0 text-[11px] text-slate-500">
                  {node.is_local ? "0.0 ms" : node.rtt_ms != null ? `${node.rtt_ms.toFixed(1)} ms` : "—"}
                </span>
              </span>
              <span className="flex w-full items-center gap-2 pl-[22px]">
                <span className="flex flex-1 items-center gap-1">
                  <span className="mono w-[18px] text-[11px] text-slate-600">CPU</span>
                  <span className="meter h-[3px] flex-1">
                    <span
                      className={cn(
                        "meter-fill block",
                        (telemetry?.cpu_pct ?? 0) > 82 ? "bg-red-500" : "bg-blue-500",
                      )}
                      style={{ width: `${Math.max(0, Math.min(100, telemetry?.cpu_pct ?? 0))}%` }}
                    />
                  </span>
                </span>
                <span className="flex flex-1 items-center gap-1">
                  <span className="mono w-[18px] text-[11px] text-slate-600">GPU</span>
                  <span className="meter h-[3px] flex-1">
                    <span
                      className="meter-fill block bg-emerald-500"
                      style={{ width: `${Math.max(0, Math.min(100, gpu))}%` }}
                    />
                  </span>
                </span>
                {telemetry ? (
                  <span className="mono w-[30px] shrink-0 text-right text-[11px] text-slate-600">
                    {pct(telemetry.mem_used_mb, telemetry.mem_total_mb).toFixed(0)}%
                  </span>
                ) : null}
              </span>
            </button>
          );
        })}
      </div>

      <div className="shrink-0 border-t border-hairline">
        <div className="flex h-7 items-center gap-1.5 px-2.5">
          {privilegeOk ? (
            <ShieldCheck size={11} className="text-emerald-400" />
          ) : (
            <ShieldAlert size={11} className="text-amber-400" />
          )}
          <span className="text-[11px] text-slate-400">{privilegeLabel}</span>
          <span className={cn("mono ml-auto text-[11px]", privilegeOk ? "text-emerald-400/80" : "text-amber-400/90")}>
            {privilegeOk ? "已授权" : "待授权"}
          </span>
        </div>

        {snapshot.discovered.length > 0 ? (
          <div className="border-t border-hairline px-2 py-1.5">
            <div className="mb-1 flex items-center gap-1">
              <Wifi size={9} className="text-blue-400" />
              <span className="panel-label text-[11px]">发现 {snapshot.discovered.length}</span>
            </div>
            <div className="flex max-h-[54px] flex-col gap-0.5 overflow-y-auto scroll-thin">
              {snapshot.discovered.map((peer) => (
                <button
                  key={peer.node_id}
                  type="button"
                  onClick={() => onOpenPairing(peer)}
                  title={`${peer.addr}:${peer.control_port} · 快速配对`}
                  className="flex w-full items-center gap-1.5 rounded-[4px] px-1 py-0.5 text-left hover:bg-white/[0.05]"
                >
                  <span className="h-1 w-1 shrink-0 rounded-full bg-blue-500" />
                  <span className="min-w-0 flex-1 truncate text-[11px] text-slate-400">{peer.name}</span>
                  <span className="mono shrink-0 text-[11px] text-slate-600">{peer.control_port}</span>
                </button>
              ))}
            </div>
          </div>
        ) : null}
      </div>
    </aside>
  );
}
