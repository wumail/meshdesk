import { useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  Copy,
  Crosshair,
  Fingerprint,
  LayoutGrid,
  Lock,
  MousePointer2,
  Plus,
  RefreshCw,
  Save,
  ShieldAlert,
  ShieldCheck,
  Trash2,
  Unlock,
  X,
} from "lucide-react";
import type { DiscoveredPeer, NodeInfo, TopologyConfig } from "../types/mesh";
import { api, isTauri } from "../lib/ipc";
import { clamp, cn, copyText, osLabel } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { NodeGlyph, OsBadge } from "../components/NodeVisuals";
import { Modal, PageHeader, StatusDot, Switch } from "../components/ui";

interface Point {
  x: number;
  y: number;
}

interface DragState {
  id: string;
  offsetX: number;
  offsetY: number;
}

const CARD_W = 292;
const CARD_H = 268;

export function TopologyCanvasPage() {
  const { snapshot, execute, toast } = useMesh();
  const canvasRef = useRef<HTMLDivElement | null>(null);
  const [positions, setPositions] = useState<Record<string, Point>>({});
  const [drag, setDrag] = useState<DragState | null>(null);
  const [dirty, setDirty] = useState(false);
  const [pairOpen, setPairOpen] = useState(false);
  const [joinAddr, setJoinAddr] = useState("");
  const [joinPort, setJoinPort] = useState("29710");
  const [joinCode, setJoinCode] = useState("");
  const [joining, setJoining] = useState(false);

  const placementKey = snapshot?.topology.placements
    .map((placement) => `${placement.node_id}:${placement.x}:${placement.y}`)
    .join("|");

  useEffect(() => {
    if (!snapshot) return;
    setPositions(
      Object.fromEntries(
        snapshot.topology.placements.map((placement) => [
          placement.node_id,
          { x: placement.x, y: placement.y },
        ]),
      ),
    );
    setDirty(false);
  }, [placementKey]);

  useEffect(() => {
    if (!drag) return;
    const canvas = canvasRef.current;
    if (!canvas) return;

    const onMove = (event: PointerEvent) => {
      const rect = canvas.getBoundingClientRect();
      const nextX = event.clientX - rect.left + canvas.scrollLeft - drag.offsetX;
      const nextY = event.clientY - rect.top + canvas.scrollTop - drag.offsetY;
      setPositions((prev) => ({
        ...prev,
        [drag.id]: {
          x: clamp(nextX, 0, Math.max(0, canvas.scrollWidth - CARD_W - 12)),
          y: clamp(nextY, 0, Math.max(0, canvas.scrollHeight - CARD_H - 12)),
        },
      }));
      setDirty(true);
    };
    const onUp = () => setDrag(null);

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
    };
  }, [drag]);

  if (!snapshot) return null;

  const local = snapshot.nodes.find((node) => node.node_id === snapshot.local_node_id);
  const focused = snapshot.nodes.find((node) => node.node_id === snapshot.focused_node_id);
  const online = snapshot.nodes.filter((node) => node.status === "online").length;
  const windowsNeedsAdmin = snapshot.nodes.filter(
    (node) => node.os === "windows" && !node.is_elevated,
  );
  const accessibilityMissing = local?.os === "mac_os" && !local.has_accessibility;

  const canvasWidth = Math.max(
    1100,
    ...snapshot.nodes.map((node) => (positions[node.node_id]?.x ?? 0) + CARD_W + 80),
  );
  const canvasHeight = Math.max(
    640,
    ...snapshot.nodes.map((node) => (positions[node.node_id]?.y ?? 0) + CARD_H + 80),
  );

  const edges = useMemo(() => {
    const localId = snapshot.local_node_id;
    const remotes = snapshot.nodes.filter((node) => node.node_id !== localId);
    const pairs: Array<[string, string]> = remotes.map((node) => [localId, node.node_id]);
    for (let index = 0; index < remotes.length - 1; index += 1) {
      pairs.push([remotes[index].node_id, remotes[index + 1].node_id]);
    }
    return pairs.filter(([a, b]) => positions[a] && positions[b]);
  }, [snapshot.nodes, snapshot.local_node_id, positions]);

  const startDrag = (event: React.PointerEvent<HTMLDivElement>, node: NodeInfo) => {
    if (event.button !== 0) return;
    const target = event.target as HTMLElement;
    if (target.closest("button, select, input, textarea, [data-no-drag]")) return;
    const canvas = canvasRef.current;
    if (!canvas) return;
    const point = positions[node.node_id];
    if (!point) return;
    const rect = canvas.getBoundingClientRect();
    setDrag({
      id: node.node_id,
      offsetX: event.clientX - rect.left + canvas.scrollLeft - point.x,
      offsetY: event.clientY - rect.top + canvas.scrollTop - point.y,
    });
    event.preventDefault();
  };

  const saveLayout = async () => {
    const topology: TopologyConfig = {
      placements: snapshot.nodes.map((node) => ({
        node_id: node.node_id,
        x: Math.round(positions[node.node_id]?.x ?? 0),
        y: Math.round(positions[node.node_id]?.y ?? 0),
      })),
      edge_hysteresis_px: snapshot.topology.edge_hysteresis_px,
      hotkey_slots: snapshot.topology.hotkey_slots,
    };
    const saved = await execute(() => api.updateTopology(topology), {
      success: "拓扑布局已保存 · update_topology",
    });
    if (saved) setDirty(false);
  };

  const autoArrange = () => {
    const next: Record<string, Point> = {};
    snapshot.nodes.forEach((node, index) => {
      next[node.node_id] = {
        x: 48 + (index % 3) * 336,
        y: 110 + Math.floor(index / 3) * 300,
      };
    });
    setPositions(next);
    setDirty(true);
    toast("已自动排列节点，保存后生效", "info");
  };

  const resetLayout = () => {
    setPositions(
      Object.fromEntries(
        snapshot.topology.placements.map((placement) => [
          placement.node_id,
          { x: placement.x, y: placement.y },
        ]),
      ),
    );
    setDirty(false);
    toast("已还原到上次保存的布局", "info");
  };

  const openPairModal = async () => {
    setPairOpen(true);
    if (!snapshot.active_pairing) {
      await execute(() => api.startPairing());
    }
  };

  const refreshPairing = async () => {
    await execute(() => api.startPairing(), { success: "新的 6 位配对码已生成" });
  };

  const fillDiscovered = (peer: DiscoveredPeer) => {
    setJoinAddr(peer.addr);
    setJoinPort(String(peer.control_port));
    if (!isTauri && snapshot.active_pairing) setJoinCode(snapshot.active_pairing.code);
    toast(
      isTauri
        ? `已填入 ${peer.name} 的地址，请输入目标设备上的 6 位配对码`
        : `已填入 ${peer.name} 的地址与预览配对码`,
      "info",
    );
  };

  const submitJoin = async () => {
    const port = Number(joinPort);
    if (!joinAddr.trim()) {
      toast("请输入目标 IP 或主机名", "error");
      return;
    }
    if (!Number.isInteger(port) || port < 1 || port > 65_535) {
      toast("控制端口必须在 1..65535 之间", "error");
      return;
    }
    if (!/^\d{6}$/.test(joinCode.trim())) {
      toast("配对码必须为 6 位数字", "error");
      return;
    }
    setJoining(true);
    const node = await execute(() => api.joinPeer(joinAddr.trim(), port, joinCode.trim()), {
      success: "设备已加入 Mesh · join_peer",
    });
    setJoining(false);
    if (node) {
      setPairOpen(false);
      setJoinAddr("");
      setJoinCode("");
    }
  };

  const removeNode = async (node: NodeInfo) => {
    if (node.is_local) return;
    if (!window.confirm(`从 Mesh 中移除 ${node.name}？相关 PTY 会话与任务会被清理。`)) return;
    await execute(() => api.removePeer(node.node_id), { success: `已移除 ${node.name}` });
  };

  const groupedCode = snapshot.active_pairing
    ? `${snapshot.active_pairing.code.slice(0, 3)} ${snapshot.active_pairing.code.slice(3)}`
    : "— — —";

  return (
    <div className="page-enter flex flex-col gap-4">
      <PageHeader
        eyebrow="01 · Topology & KVM"
        title="多机拓扑与键鼠画布"
        description="拖拽节点建立虚拟桌面布局，实时查看显示器、RTT 与 KVM 焦点。所有布局通过 update_topology 持久化。"
        actions={
          <>
            <button type="button" className="btn" onClick={autoArrange}>
              <LayoutGrid size={13} />
              自动排列
            </button>
            <button type="button" className="btn" onClick={resetLayout} disabled={!dirty}>
              <RefreshCw size={13} />
              还原
            </button>
            <button type="button" className="btn" onClick={() => void openPairModal()}>
              <Plus size={13} />
              添加 / 配对
            </button>
            <button type="button" className="btn btn-primary" onClick={() => void saveLayout()} disabled={!dirty}>
              <Save size={13} />
              保存布局
              {dirty ? <span className="ml-1 h-1.5 w-1.5 rounded-full bg-teal-200" /> : null}
            </button>
          </>
        }
      />

      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        <StatCard label="Nodes online" value={`${online} / ${snapshot.nodes.length}`} hint="mDNS discovered" />
        <StatCard label="KVM focus" value={focused?.name ?? "—"} hint={snapshot.kvm_enabled ? "armed" : "disabled"} />
        <StatCard label="Mesh links" value={String(edges.length)} hint="live edge routes" />
        <StatCard
          label="Layout"
          value={dirty ? "Unsaved" : "Synced"}
          hint={dirty ? "drag → save" : "update_topology"}
          tone={dirty ? "amber" : "teal"}
        />
      </div>

      <PermissionBanner
        accessibilityMissing={accessibilityMissing}
        localName={local?.name ?? "local node"}
        windowsNeedsAdmin={windowsNeedsAdmin}
      />

      <div className="glass overflow-hidden rounded-2xl">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-white/[0.06] px-4 py-3">
          <div className="flex items-center gap-2">
            <MousePointer2 size={13} className="text-teal-300" />
            <span className="text-[12px] font-medium text-slate-200">Virtual desktop canvas</span>
            <span className="badge">drag · {snapshot.topology.edge_hysteresis_px}px hysteresis</span>
          </div>
          <div className="flex items-center gap-3 font-mono text-[9px] uppercase tracking-[0.12em] text-slate-500">
            <span className="flex items-center gap-1.5">
              <span className="h-1.5 w-1.5 rounded-full bg-teal-300" /> online
            </span>
            <span className="flex items-center gap-1.5">
              <span className="h-1.5 w-1.5 rounded-full bg-amber-300" /> isolated
            </span>
            <span className="flex items-center gap-1.5">
              <span className="h-1.5 w-1.5 rounded-full bg-teal-300/40" /> focused edge
            </span>
          </div>
        </div>

        <div className="overflow-auto scroll-thin p-3">
          <div
            ref={canvasRef}
            className="topology-canvas relative"
            style={{ width: canvasWidth, height: canvasHeight }}
          >
            <svg className="pointer-events-none absolute inset-0 h-full w-full" aria-hidden="true">
              <defs>
                <linearGradient id="edgeGradient" x1="0" y1="0" x2="1" y2="0">
                  <stop offset="0%" stopColor="#5eead4" stopOpacity="0.55" />
                  <stop offset="100%" stopColor="#818cf8" stopOpacity="0.4" />
                </linearGradient>
                <filter id="edgeGlow" x="-30%" y="-30%" width="160%" height="160%">
                  <feGaussianBlur stdDeviation="2.4" result="blur" />
                  <feMerge>
                    <feMergeNode in="blur" />
                    <feMergeNode in="SourceGraphic" />
                  </feMerge>
                </filter>
              </defs>
              {edges.map(([fromId, toId]) => {
                const from = positions[fromId];
                const to = positions[toId];
                if (!from || !to) return null;
                const x1 = from.x + CARD_W / 2;
                const y1 = from.y + CARD_H / 2;
                const x2 = to.x + CARD_W / 2;
                const y2 = to.y + CARD_H / 2;
                const mx = (x1 + x2) / 2;
                const my = (y1 + y2) / 2 - Math.min(90, Math.abs(x2 - x1) * 0.16);
                const active =
                  snapshot.kvm_enabled &&
                  (fromId === snapshot.focused_node_id || toId === snapshot.focused_node_id);
                const target = snapshot.nodes.find((node) => node.node_id === toId);
                return (
                  <g key={`${fromId}-${toId}`}>
                    <path
                      d={`M ${x1} ${y1} Q ${mx} ${my} ${x2} ${y2}`}
                      fill="none"
                      stroke={active ? "#5eead4" : "url(#edgeGradient)"}
                      strokeWidth={active ? 1.7 : 1}
                      opacity={active ? 0.9 : 0.55}
                      className="edge-dash"
                      filter={active ? "url(#edgeGlow)" : undefined}
                    />
                    <circle cx={x2} cy={y2} r={active ? 3 : 2} fill={active ? "#5eead4" : "#818cf8"} opacity={0.85} />
                    <g transform={`translate(${mx - 26}, ${my - 9})`}>
                      <rect width="52" height="17" rx="5" fill="#080d16" stroke="rgba(148,163,184,0.18)" />
                      <text
                        x="26"
                        y="11.5"
                        textAnchor="middle"
                        fill={active ? "#a7f3e8" : "#7f8da4"}
                        fontSize="8"
                        fontFamily="ui-monospace, monospace"
                      >
                        {target?.rtt_ms != null ? `${target.rtt_ms.toFixed(1)} ms` : "local"}
                      </text>
                    </g>
                  </g>
                );
              })}
            </svg>

            {snapshot.nodes.map((node) => {
              const point = positions[node.node_id] ?? { x: 0, y: 0 };
              const isFocused = snapshot.focused_node_id === node.node_id;
              const slot = Object.entries(snapshot.topology.hotkey_slots).find(
                ([, id]) => id === node.node_id,
              )?.[0];
              return (
                <div
                  key={node.node_id}
                  className={cn(
                    "node-card z-10",
                    isFocused && snapshot.kvm_enabled && "node-card-focus",
                    drag?.id === node.node_id && "node-card-drag",
                    node.status === "isolated" && "opacity-75",
                  )}
                  style={{ left: point.x, top: point.y }}
                  onPointerDown={(event) => startDrag(event, node)}
                >
                  <div className="flex items-start gap-2.5 px-3.5 pb-2.5 pt-3.5">
                    <NodeGlyph os={node.os} focused={isFocused && snapshot.kvm_enabled} local={node.is_local} />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1.5">
                        <h3 className="truncate text-[13px] font-semibold tracking-tight text-slate-100">
                          {node.name}
                        </h3>
                        {node.is_local ? (
                          <span className="badge h-[16px] border-teal-300/20 bg-teal-400/10 px-1.5 text-[8px] text-teal-200">
                            LOCAL
                          </span>
                        ) : null}
                      </div>
                      <div className="mt-1 flex flex-wrap items-center gap-1.5">
                        <OsBadge os={node.os} />
                        <span className="badge border-white/[0.08] px-1.5 text-[8px] text-slate-500">
                          {node.role}
                        </span>
                        <span className="flex items-center gap-1 font-mono text-[8.5px] text-slate-500">
                          <StatusDot status={node.status} />
                          {node.status}
                        </span>
                      </div>
                    </div>
                    <div className="flex flex-col items-end gap-1">
                      {slot ? (
                        <span className="badge border-indigo-300/20 bg-indigo-400/10 text-indigo-200">
                          Opt+{slot}
                        </span>
                      ) : null}
                      <span className="font-mono text-[9px] text-slate-500">
                        {node.is_local ? "LOCAL" : node.rtt_ms != null ? `${node.rtt_ms.toFixed(1)} ms` : "—"}
                      </span>
                    </div>
                  </div>

                  <div className="mx-3.5 rounded-lg border border-white/[0.06] bg-black/25 px-2.5 py-2">
                    <div className="mb-1.5 flex items-center justify-between">
                      <span className="panel-title text-[8px]">Displays</span>
                      <span className="font-mono text-[8px] text-slate-600">{node.displays.length} output(s)</span>
                    </div>
                    {node.displays.length === 0 ? (
                      <p className="font-mono text-[9.5px] text-slate-600">headless · no display</p>
                    ) : (
                      <div className="space-y-1">
                        {node.displays.slice(0, 2).map((display) => (
                          <div key={display.id} className="flex items-center justify-between gap-2">
                            <span className="flex min-w-0 items-center gap-1.5">
                              <span
                                className={cn(
                                  "h-1 w-1 shrink-0 rounded-full",
                                  display.primary ? "bg-teal-300" : "bg-slate-600",
                                )}
                              />
                              <span className="truncate font-mono text-[9.5px] text-slate-400">
                                {display.width}×{display.height}
                              </span>
                            </span>
                            <span className="font-mono text-[8.5px] text-slate-600">@{display.scale}x</span>
                          </div>
                        ))}
                        {node.displays.length > 2 ? (
                          <p className="font-mono text-[8.5px] text-slate-600">
                            +{node.displays.length - 2} more display(s)
                          </p>
                        ) : null}
                      </div>
                    )}
                  </div>

                  <div className="grid grid-cols-2 gap-1.5 p-3.5 pt-2.5">
                    <button
                      type="button"
                      className={cn(
                        "btn btn-sm justify-start",
                        isFocused && "border-teal-300/30 bg-teal-400/10 text-teal-100",
                      )}
                      disabled={node.status !== "online" || isFocused}
                      onClick={() =>
                        void execute(() => api.focusNode(node.node_id), {
                          success: `KVM 焦点已切换到 ${node.name}`,
                        })
                      }
                    >
                      <Crosshair size={11} />
                      {isFocused ? "Focused" : "Focus Here"}
                    </button>
                    <button
                      type="button"
                      className={cn("btn btn-sm justify-start", node.status === "isolated" && "text-amber-200")}
                      disabled={node.is_local}
                      onClick={() =>
                        void execute(
                          () => api.setNodeIsolation(node.node_id, node.status !== "isolated"),
                          {
                            success:
                              node.status === "isolated"
                                ? `${node.name} 已恢复入网`
                                : `${node.name} 已隔离`,
                          },
                        )
                      }
                    >
                      {node.status === "isolated" ? <Unlock size={11} /> : <Lock size={11} />}
                      {node.status === "isolated" ? "Restore" : "Isolate"}
                    </button>
                    <div className="flex h-[28px] items-center justify-between gap-2 rounded-lg border border-white/[0.07] bg-white/[0.02] px-2">
                      <span className="truncate text-[10.5px] text-slate-400">Scroll Invert</span>
                      <Switch
                        checked={node.scroll_invert}
                        label={`${node.name} scroll invert`}
                        onChange={(next) =>
                          void execute(() => api.setNodeScrollInvert(node.node_id, next), {
                            success: `${node.name} 滚轮方向已${next ? "反转" : "恢复"}`,
                          })
                        }
                      />
                    </div>
                    <button
                      type="button"
                      className="btn btn-sm justify-start text-slate-400 hover:text-rose-200"
                      disabled={node.is_local}
                      onClick={() => void removeNode(node)}
                    >
                      <Trash2 size={11} />
                      Remove Peer
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-2 px-1 font-mono text-[9px] uppercase tracking-[0.12em] text-slate-600">
        <span>
          drag cards · focus glow follows <span className="text-teal-300/80">mesh:focus</span>
        </span>
        <span>{isTauri ? "tauri invoke · update_topology" : "mock store · topology persisted in-session"}</span>
      </div>

      <Modal
        open={pairOpen}
        onClose={() => setPairOpen(false)}
        title="添加 / 配对设备"
        subtitle="使用 6 位配对码与证书指纹建立端到端加密连接。mDNS 自动发现局域网内运行 MeshDesk 的设备。"
        icon={<Plus size={16} />}
        width="max-w-3xl"
        footer={
          <>
            <button type="button" className="btn" onClick={() => setPairOpen(false)}>
              取消
            </button>
            <button type="button" className="btn btn-primary" disabled={joining} onClick={() => void submitJoin()}>
              {joining ? <RefreshCw size={13} className="spin" /> : <Check size={13} />}
              加入 Mesh
            </button>
          </>
        }
      >
        <div className="grid gap-4 md:grid-cols-[0.9fr_1.1fr]">
          <div className="rounded-xl border border-teal-300/15 bg-teal-400/[0.035] p-4">
            <div className="flex items-center justify-between">
              <span className="panel-title text-teal-200/70">Local pairing code</span>
              <button type="button" className="btn btn-ghost btn-xs" onClick={() => void refreshPairing()}>
                <RefreshCw size={10} />
                刷新
              </button>
            </div>
            <div className="mt-3 rounded-lg border border-teal-300/20 bg-black/30 px-3 py-4 text-center">
              <div className="font-mono text-[30px] font-semibold tracking-[0.28em] text-teal-100">
                {groupedCode}
              </div>
              <div className="mt-1 font-mono text-[8.5px] uppercase tracking-[0.16em] text-slate-500">
                expires {snapshot.active_pairing ? new Date(snapshot.active_pairing.expires_at).toLocaleTimeString("zh-CN", { hour12: false }) : "—"}
              </div>
            </div>
            <div className="mt-3 flex items-start gap-2">
              <Fingerprint size={12} className="mt-0.5 shrink-0 text-slate-500" />
              <div className="min-w-0">
                <p className="font-mono text-[8.5px] uppercase tracking-[0.12em] text-slate-600">cert fingerprint</p>
                <p className="mt-1 break-all font-mono text-[9px] leading-relaxed text-slate-400">
                  {snapshot.active_pairing?.fingerprint ?? "—"}
                </p>
              </div>
              <button
                type="button"
                className="btn btn-ghost btn-icon shrink-0"
                onClick={async () => {
                  const ok = await copyText(snapshot.active_pairing?.fingerprint ?? "");
                  toast(ok ? "指纹已复制" : "复制失败", ok ? "success" : "error");
                }}
              >
                <Copy size={12} />
              </button>
            </div>
            <p className="mt-3 border-t border-white/[0.06] pt-2.5 text-[10.5px] leading-relaxed text-slate-500">
              在目标设备上打开「添加 / 配对」，输入此 6 位码即可完成双向认证。
            </p>
          </div>

          <div className="space-y-4">
            <div>
              <div className="mb-2 flex items-center justify-between">
                <span className="panel-title">Discovered · mDNS</span>
                <span className="font-mono text-[8.5px] text-slate-600">
                  {snapshot.discovered.length} peers
                </span>
              </div>
              <div className="space-y-1.5">
                {snapshot.discovered.length === 0 ? (
                  <p className="rounded-lg border border-dashed border-white/10 px-3 py-4 text-center text-[10.5px] text-slate-500">
                    局域网内暂未发现其他 MeshDesk 设备
                  </p>
                ) : (
                  snapshot.discovered.map((peer) => (
                    <div
                      key={peer.node_id}
                      className="flex items-center gap-2 rounded-lg border border-white/[0.07] bg-white/[0.02] px-2.5 py-2"
                    >
                      <NodeGlyph os={peer.os} size="sm" />
                      <div className="min-w-0 flex-1">
                        <p className="truncate text-[11px] font-medium text-slate-200">{peer.name}</p>
                        <p className="font-mono text-[8.5px] text-slate-500">
                          {peer.addr}:{peer.control_port} · {osLabel(peer.os)}
                        </p>
                      </div>
                      <button type="button" className="btn btn-xs" onClick={() => fillDiscovered(peer)}>
                        填入
                      </button>
                    </div>
                  ))
                )}
              </div>
            </div>

            <div className="rounded-xl border border-white/[0.07] bg-black/20 p-3">
              <div className="panel-title mb-2">Manual IP:port + code</div>
              <div className="grid grid-cols-[1fr_92px] gap-2">
                <input
                  className="field field-mono"
                  placeholder="192.168.1.42"
                  value={joinAddr}
                  onChange={(event) => setJoinAddr(event.target.value)}
                />
                <input
                  className="field field-mono"
                  placeholder="29710"
                  value={joinPort}
                  onChange={(event) => setJoinPort(event.target.value.replace(/[^\d]/g, ""))}
                />
              </div>
              <input
                className="field field-mono mt-2 text-center text-[15px] tracking-[0.3em]"
                placeholder="000000"
                maxLength={6}
                value={joinCode}
                onChange={(event) => setJoinCode(event.target.value.replace(/[^\d]/g, "").slice(0, 6))}
              />
              <p className="mt-2 font-mono text-[8.5px] uppercase tracking-[0.1em] text-slate-600">
                join_peer(addr, controlPort, pairingCode)
              </p>
            </div>
          </div>
        </div>
      </Modal>
    </div>
  );
}

function StatCard({
  label,
  value,
  hint,
  tone = "teal",
}: {
  label: string;
  value: string;
  hint: string;
  tone?: "teal" | "amber";
}) {
  return (
    <div className="glass rounded-xl px-3.5 py-3">
      <p className="panel-title">{label}</p>
      <p
        className={cn(
          "mt-1.5 truncate text-[15px] font-semibold tracking-tight",
          tone === "amber" ? "text-amber-200" : "text-slate-100",
        )}
      >
        {value}
      </p>
      <p className="mt-0.5 font-mono text-[8.5px] uppercase tracking-[0.1em] text-slate-600">{hint}</p>
    </div>
  );
}

function PermissionBanner({
  accessibilityMissing,
  windowsNeedsAdmin,
  localName,
}: {
  accessibilityMissing: boolean;
  windowsNeedsAdmin: NodeInfo[];
  localName: string;
}) {
  if (!accessibilityMissing && windowsNeedsAdmin.length === 0) {
    return (
      <div className="flex items-center gap-2.5 rounded-xl border border-teal-300/15 bg-teal-400/[0.045] px-3.5 py-2.5">
        <ShieldCheck size={15} className="text-teal-300" />
        <p className="text-[11px] text-teal-100/80">
          权限检查通过 · macOS Accessibility 已授予，Windows 节点均已提权。
        </p>
      </div>
    );
  }

  return (
    <div className="rounded-xl border border-amber-300/20 bg-amber-400/[0.045] px-3.5 py-3">
      <div className="flex items-start gap-2.5">
        <ShieldAlert size={15} className="mt-0.5 shrink-0 text-amber-300" />
        <div className="min-w-0 flex-1">
          <p className="text-[11.5px] font-medium text-amber-100">权限 / 提权提示</p>
          <div className="mt-1.5 space-y-1.5">
            {accessibilityMissing ? (
              <p className="text-[10.5px] leading-relaxed text-amber-100/70">
                <span className="font-medium text-amber-200">{localName}</span> 未授予 macOS 辅助功能权限 —
                无法捕获全局键鼠。请前往 系统设置 → 隐私与安全性 → 辅助功能 启用 MeshDesk。
              </p>
            ) : null}
            {windowsNeedsAdmin.map((node) => (
              <p key={node.node_id} className="text-[10.5px] leading-relaxed text-amber-100/70">
                <span className="font-medium text-amber-200">{node.name}</span> 未以管理员身份运行 —
                UAC 安全桌面窗口无法被 KVM 接管，请以 Administrator 重新启动 MeshDesk Agent。
              </p>
            ))}
          </div>
        </div>
        <span className="badge border-amber-300/20 bg-amber-400/10 text-amber-200">ACTION REQUIRED</span>
      </div>
    </div>
  );
}
