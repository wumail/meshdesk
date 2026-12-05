import { Plus, ShieldAlert, ShieldCheck, SquareTerminal, Wifi } from "lucide-react";
import type { DiscoveredPeer } from "../types/mesh";
import { api, isTauri } from "../lib/ipc";
import { cn, osLabel, pct } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { NodeGlyph } from "./NodeVisuals";

export function DeviceSidebar({
  onOpenPairing,
  onOpenTerminal,
}: {
  onOpenPairing: (peer?: DiscoveredPeer) => void;
  onOpenTerminal: (nodeId: string) => void;
}) {
  const { snapshot, selectedNodeId, setSelectedNodeId, toast } = useMesh();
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
  const privilegeLabel = local?.os === "windows" ? "管理员权限" : "辅助功能权限";

  return (
    <aside className="sidebar flex w-[252px] shrink-0 flex-col">
      <div className="flex h-[36px] shrink-0 items-center justify-between border-b border-hairline px-3">
        <div className="flex items-center gap-2">
          <span className="text-[12px] font-semibold text-slate-200">设备节点</span>
          <span className="native-badge h-[18px] px-1.5 text-[10.5px]">
            {online}/{nodes.length}
          </span>
        </div>
        <button
          type="button"
          className="icon-btn h-6 w-6"
          onClick={() => onOpenPairing()}
          title="配对新设备"
        >
          <Plus size={13} />
        </button>
      </div>

      <div className="min-h-0 flex-1 space-y-1 overflow-y-auto scroll-thin p-2">
        {nodes.map((node) => {
          const telemetry = snapshot.telemetry[node.node_id];
          const selected = node.node_id === selectedNodeId;
          const focused = snapshot.kvm_enabled && node.node_id === snapshot.focused_node_id;
          const hasGpu = Boolean(telemetry?.gpus && telemetry.gpus.length > 0);
          const gpuUtil = hasGpu
            ? Math.max(...(telemetry?.gpus ?? []).map((item) => item.util_pct))
            : 0;
          const ramPct = telemetry ? pct(telemetry.mem_used_mb, telemetry.mem_total_mb) : 0;
          const cpuPct = telemetry?.cpu_pct ?? 0;

          return (
            <div
              key={node.node_id}
              role="button"
              tabIndex={0}
              onClick={() => setSelectedNodeId(node.node_id)}
              onDoubleClick={() => onOpenTerminal(node.node_id)}
              onKeyDown={(event) => {
                if (event.key === "Enter" || event.key === " ") {
                  event.preventDefault();
                  setSelectedNodeId(node.node_id);
                }
              }}
              title={`${node.name} · 双击打开终端`}
              className={cn(
                "group relative flex w-full flex-col gap-2 rounded-lg border px-2.5 py-2 text-left transition",
                selected
                  ? "border-blue-400/35 bg-blue-500/[0.12] shadow-[inset_0_1px_0_rgba(255,255,255,0.06)]"
                  : focused
                    ? "border-emerald-500/25 bg-emerald-500/[0.06] hover:bg-emerald-500/[0.09]"
                    : "border-transparent bg-transparent hover:border-white/[0.06] hover:bg-white/[0.04]",
                node.status === "isolated" && "opacity-75",
              )}
            >
              <div className="flex w-full items-start gap-2.5">
                <NodeGlyph
                  os={node.os}
                  focused={focused}
                  local={node.is_local}
                  status={node.status}
                  size="md"
                />
                <div className="min-w-0 flex-1">
                  <div className="flex items-center justify-between gap-1.5">
                    <span
                      className={cn(
                        "min-w-0 flex-1 truncate text-[12.5px] font-medium",
                        selected ? "text-white" : "text-slate-200",
                      )}
                    >
                      {node.name}
                    </span>
                    <span className="mono shrink-0 text-[10.5px] text-[#7d8696]">
                      {node.is_local
                        ? "local"
                        : node.rtt_ms != null
                          ? `${node.rtt_ms.toFixed(1)}ms`
                          : "—"}
                    </span>
                  </div>

                  <div className="mt-0.5 flex items-center justify-between gap-1">
                    <div className="flex min-w-0 items-center gap-1.5">
                      {focused ? (
                        <span className="inline-flex h-[18px] items-center rounded bg-emerald-500/15 px-1.5 text-[10.5px] font-medium text-emerald-300">
                          KVM 焦点
                        </span>
                      ) : node.is_local ? (
                        <span className="inline-flex h-[18px] items-center rounded bg-white/[0.07] px-1.5 text-[10.5px] text-slate-300">
                          本机
                        </span>
                      ) : (
                        <span className="truncate text-[11px] text-[#8f97a6]">
                          {osLabel(node.os)} · {node.role === "headless" ? "无头" : `${node.displays.length} 屏`}
                        </span>
                      )}
                    </div>

                    {node.status === "online" ? (
                      <button
                        type="button"
                        className="icon-btn h-5 w-5 opacity-0 transition group-hover:opacity-100"
                        title={`在 ${node.name} 打开终端`}
                        onClick={(event) => {
                          event.stopPropagation();
                          onOpenTerminal(node.node_id);
                        }}
                      >
                        <SquareTerminal size={12} />
                      </button>
                    ) : null}
                  </div>
                </div>
              </div>

              <div className="grid grid-cols-2 gap-2.5 pl-[38px]">
                <div className="min-w-0">
                  <div className="mono flex items-center justify-between text-[10.5px] text-[#7d8696]">
                    <span>CPU</span>
                    <span className="text-[#a3aab8]">{telemetry ? `${cpuPct.toFixed(0)}%` : "—"}</span>
                  </div>
                  <div className="meter mt-1 h-[3px]">
                    <div
                      className={cn(
                        "meter-fill",
                        cpuPct > 82 ? "bg-red-500" : "bg-blue-500",
                      )}
                      style={{ width: `${Math.max(0, Math.min(100, cpuPct))}%` }}
                    />
                  </div>
                </div>

                <div className="min-w-0">
                  <div className="mono flex items-center justify-between text-[10.5px] text-[#7d8696]">
                    <span>{hasGpu ? "GPU" : "RAM"}</span>
                    <span className="text-[#a3aab8]">
                      {telemetry ? `${(hasGpu ? gpuUtil : ramPct).toFixed(0)}%` : "—"}
                    </span>
                  </div>
                  <div className="meter mt-1 h-[3px]">
                    <div
                      className={cn(
                        "meter-fill",
                        hasGpu
                          ? gpuUtil > 85
                            ? "bg-red-500"
                            : "bg-emerald-500"
                          : "bg-cyan-500",
                      )}
                      style={{
                        width: `${Math.max(0, Math.min(100, hasGpu ? gpuUtil : ramPct))}%`,
                      }}
                    />
                  </div>
                </div>
              </div>
            </div>
          );
        })}
      </div>

      <div className="shrink-0 border-t border-hairline bg-[#11141a]">
        <div className="flex h-[34px] items-center justify-between gap-2 px-3">
          <span className="flex items-center gap-1.5 text-[11.5px] text-[#a3aab8]">
            {privilegeOk ? (
              <ShieldCheck size={13} className="text-emerald-400" />
            ) : (
              <ShieldAlert size={13} className="text-amber-400" />
            )}
            <span>{privilegeLabel}</span>
          </span>
          {!privilegeOk && local?.os === "mac_os" ? (
            <button
              type="button"
              onClick={() => {
                if (!isTauri) {
                  toast("预览模式：在桌面端将打开 macOS「辅助功能」设置并自动检测生效", "info");
                  return;
                }
                void api
                  .openAccessibilitySettings()
                  .then(() =>
                    toast(
                      "已清理旧版签名缓存并触发系统「辅助功能」授权，勾选 MeshDesk 后自动生效（无需重启）",
                      "info",
                    ),
                  )
                  .catch((err) => toast(`打开设置失败：${String(err)}`, "error"));
              }}
              className="native-badge h-[20px] cursor-pointer border-amber-500/35 bg-amber-500/15 px-1.5 text-amber-200 transition hover:bg-amber-500/25"
              title="点击打开「系统设置 → 隐私与安全性 → 辅助功能」"
            >
              去授权 →
            </button>
          ) : !privilegeOk && local?.os === "windows" ? (
            <button
              type="button"
              onClick={() => {
                if (!isTauri) {
                  toast("预览模式：在桌面端将弹出 UAC 并以管理员身份重启 MeshDesk", "info");
                  return;
                }
                toast("正在请求 Windows 管理员授权并重启 MeshDesk…", "info");
                void api
                  .relaunchAsAdmin()
                  .catch((err) => toast(`管理员提权失败：${String(err)}`, "error"));
              }}
              className="native-badge h-[20px] cursor-pointer border-amber-500/35 bg-amber-500/15 px-1.5 text-amber-200 transition hover:bg-amber-500/25"
              title="点击以 Windows 管理员身份重启并接管（支持控制 UAC 与管理员窗口）"
            >
              提权重启 →
            </button>
          ) : (
            <span
              className={cn(
                "native-badge h-[20px] px-1.5",
                privilegeOk
                  ? "border-emerald-500/25 bg-emerald-500/10 text-emerald-300"
                  : "border-amber-500/25 bg-amber-500/10 text-amber-300",
              )}
            >
              {privilegeOk ? "已授权" : "待授权"}
            </span>
          )}
        </div>

        {snapshot.discovered.length > 0 ? (
          <div className="border-t border-hairline px-2.5 py-2">
            <div className="mb-1.5 flex items-center justify-between px-0.5">
              <span className="panel-label flex items-center gap-1.5">
                <Wifi size={11} className="text-blue-400" />
                局域网发现
              </span>
              <span className="mono text-[10.5px] text-[#7d8696]">
                {snapshot.discovered.length} 台
              </span>
            </div>
            <div className="flex max-h-[132px] flex-col gap-1 overflow-y-auto scroll-thin">
              {snapshot.discovered.map((peer) => (
                <button
                  key={peer.node_id}
                  type="button"
                  onClick={() => onOpenPairing(peer)}
                  title={`${peer.addr}:${peer.control_port} · 点击配对`}
                  className="flex w-full items-center gap-2 rounded-md border border-white/[0.06] bg-white/[0.025] px-2 py-1.5 text-left transition hover:border-blue-400/30 hover:bg-blue-500/[0.08]"
                >
                  <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-blue-400" />
                  <span className="min-w-0 flex-1 truncate text-[11.5px] font-medium text-slate-200">
                    {peer.name}
                  </span>
                  <span className="text-[11px] font-medium text-blue-300">+ 配对</span>
                </button>
              ))}
            </div>
          </div>
        ) : null}
      </div>
    </aside>
  );
}
