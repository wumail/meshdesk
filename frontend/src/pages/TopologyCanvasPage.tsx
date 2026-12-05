import { useEffect, useMemo, useRef, useState } from "react";
import {
  Crosshair,
  LayoutGrid,
  Monitor,
  RotateCcw,
  Save,
  Server,
  SquareTerminal,
  Trash2,
} from "lucide-react";
import type { NodeInfo, TopologyConfig } from "../types/mesh";
import type { DesktopPageProps } from "../lib/views";
import { api } from "../lib/ipc";
import { clamp, cn, formatGb, formatMb, pct, statusLabel } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { NodeGlyph } from "../components/NodeVisuals";
import { Meter, StatusDot, Switch } from "../components/ui";

interface Point {
  x: number;
  y: number;
}

interface DragState {
  id: string;
  offsetX: number;
  offsetY: number;
}

const CARD_W = 252;
const CARD_H = 214;

export function TopologyCanvasPage({ onOpenTerminal }: DesktopPageProps) {
  const { snapshot, execute, toast, selectedNodeId, setSelectedNodeId } = useMesh();
  const viewportRef = useRef<HTMLDivElement | null>(null);
  const [positions, setPositions] = useState<Record<string, Point>>({});
  const [drag, setDrag] = useState<DragState | null>(null);
  const [dirty, setDirty] = useState(false);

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
    const viewport = viewportRef.current;
    if (!viewport) return;

    const onMove = (event: PointerEvent) => {
      const rect = viewport.getBoundingClientRect();
      const nextX = event.clientX - rect.left + viewport.scrollLeft - drag.offsetX;
      const nextY = event.clientY - rect.top + viewport.scrollTop - drag.offsetY;
      setPositions((prev) => ({
        ...prev,
        [drag.id]: {
          x: clamp(nextX, 8, Math.max(8, viewport.scrollWidth - CARD_W - 16)),
          y: clamp(nextY, 8, Math.max(8, viewport.scrollHeight - CARD_H - 16)),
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

  const nodes = snapshot.nodes;
  const local = nodes.find((node) => node.node_id === snapshot.local_node_id);
  const selected =
    nodes.find((node) => node.node_id === selectedNodeId) ??
    nodes.find((node) => node.node_id === snapshot.focused_node_id) ??
    local ??
    nodes[0];

  const canvasWidth = Math.max(
    900,
    ...nodes.map((node) => (positions[node.node_id]?.x ?? 0) + CARD_W + 80),
  );
  const canvasHeight = Math.max(
    560,
    ...nodes.map((node) => (positions[node.node_id]?.y ?? 0) + CARD_H + 80),
  );

  const edges = useMemo(() => {
    const localId = snapshot.local_node_id;
    const remotes = nodes.filter((node) => node.node_id !== localId);
    const pairs: Array<[string, string]> = remotes.map((node) => [localId, node.node_id]);
    for (let index = 0; index < remotes.length - 1; index += 1) {
      pairs.push([remotes[index].node_id, remotes[index + 1].node_id]);
    }
    return pairs.filter(([a, b]) => positions[a] && positions[b]);
  }, [nodes, snapshot.local_node_id, positions]);

  const startDrag = (event: React.PointerEvent<HTMLDivElement>, node: NodeInfo) => {
    if (event.button !== 0) return;
    setSelectedNodeId(node.node_id);
    const point = positions[node.node_id];
    const viewport = viewportRef.current;
    if (!point || !viewport) return;
    const rect = viewport.getBoundingClientRect();
    setDrag({
      id: node.node_id,
      offsetX: event.clientX - rect.left + viewport.scrollLeft - point.x,
      offsetY: event.clientY - rect.top + viewport.scrollTop - point.y,
    });
    event.preventDefault();
  };

  const buildTopology = (): TopologyConfig => ({
    placements: nodes.map((node) => ({
      node_id: node.node_id,
      x: Math.round(positions[node.node_id]?.x ?? 0),
      y: Math.round(positions[node.node_id]?.y ?? 0),
    })),
    edge_hysteresis_px: snapshot.topology.edge_hysteresis_px,
    hotkey_slots: snapshot.topology.hotkey_slots,
  });

  const saveLayout = async () => {
    const saved = await execute(() => api.updateTopology(buildTopology()), {
      success: "拓扑布局已保存",
    });
    if (saved) setDirty(false);
  };

  const autoArrange = () => {
    const next: Record<string, Point> = {};
    nodes.forEach((node, index) => {
      next[node.node_id] = { x: 32 + (index % 3) * 276, y: 32 + Math.floor(index / 3) * 236 };
    });
    setPositions(next);
    setDirty(true);
    toast("已自动对齐节点，保存后生效", "info");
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

  const assignSlot = (slot: number) => {
    if (!selected) return;
    const next: Record<number, string> = {};
    for (const [key, id] of Object.entries(snapshot.topology.hotkey_slots)) {
      if (id !== selected.node_id) next[Number(key)] = id;
    }
    if (snapshot.topology.hotkey_slots[slot] !== selected.node_id) next[slot] = selected.node_id;
    void execute(
      () =>
        api.updateTopology({
          ...buildTopology(),
          hotkey_slots: next,
        }),
      {
        success:
          snapshot.topology.hotkey_slots[slot] === selected.node_id
            ? `已清除 Opt+${slot}`
            : `${selected.name} → Opt+${slot}`,
      },
    );
  };

  const currentSlot = selected
    ? Object.entries(snapshot.topology.hotkey_slots).find(([, id]) => id === selected.node_id)?.[0]
    : null;

  return (
    <div className="flex h-full min-h-0 w-full overflow-hidden">
      <section className="relative flex min-w-0 flex-1 flex-col">
        <div className="pointer-events-none absolute left-2.5 top-2.5 z-20 flex items-center gap-1.5">
          <span className="floating-pill pointer-events-auto flex h-6 items-center gap-1.5 px-2">
            <span className="h-1 w-1 rounded-full bg-emerald-500" />
            <span className="mono text-[11px] text-slate-500">
              {nodes.filter((node) => node.status === "online").length}/{nodes.length} 在线
            </span>
          </span>
          <span className="floating-pill pointer-events-auto flex h-6 items-center gap-1.5 px-2">
            <span className="mono text-[11px] text-slate-600">
              edge hysteresis {snapshot.topology.edge_hysteresis_px}px
            </span>
          </span>
          {dirty ? (
            <span className="floating-pill pointer-events-auto flex h-6 items-center gap-1 px-2">
              <span className="h-1.5 w-1.5 rounded-full bg-amber-500" />
              <span className="mono text-[11px] text-amber-400">未保存</span>
            </span>
          ) : null}
        </div>

        <div ref={viewportRef} className="dot-grid relative min-h-0 flex-1 overflow-auto scroll-thin">
          <div className="relative" style={{ width: canvasWidth, height: canvasHeight }}>
            <svg className="pointer-events-none absolute inset-0" width={canvasWidth} height={canvasHeight} aria-hidden="true">
              {edges.map(([fromId, toId]) => {
                const from = positions[fromId];
                const to = positions[toId];
                if (!from || !to) return null;
                const x1 = from.x + CARD_W / 2;
                const y1 = from.y + CARD_H / 2;
                const x2 = to.x + CARD_W / 2;
                const y2 = to.y + CARD_H / 2;
                const mx = (x1 + x2) / 2;
                const my = (y1 + y2) / 2 - Math.min(52, Math.abs(x2 - x1) * 0.12);
                const active =
                  snapshot.kvm_enabled &&
                  (fromId === snapshot.focused_node_id || toId === snapshot.focused_node_id);
                const target = nodes.find((node) => node.node_id === toId);
                return (
                  <g key={`${fromId}-${toId}`}>
                    <path
                      d={`M ${x1} ${y1} Q ${mx} ${my} ${x2} ${y2}`}
                      fill="none"
                      stroke={active ? "#10b981" : "rgba(148, 163, 184, 0.26)"}
                      strokeWidth={active ? 1.4 : 1}
                      strokeDasharray={active ? undefined : "3 4"}
                    />
                    <circle cx={x2} cy={y2} r={active ? 2.4 : 1.8} fill={active ? "#10b981" : "#5b6472"} />
                    <g transform={`translate(${mx - 24}, ${my - 8})`}>
                      <rect width="48" height="15" rx="3" fill="#151820" stroke="rgba(255,255,255,0.1)" />
                      <text
                        x="24"
                        y="10.2"
                        textAnchor="middle"
                        fill={active ? "#6ee7b7" : "#78808d"}
                        fontSize="7.5"
                        fontFamily="ui-monospace, monospace"
                      >
                        {target?.rtt_ms != null ? `${target.rtt_ms.toFixed(1)} ms` : "local"}
                      </text>
                    </g>
                  </g>
                );
              })}
            </svg>

            {nodes.map((node) => {
              const point = positions[node.node_id] ?? { x: 32, y: 32 };
              const isFocused = snapshot.focused_node_id === node.node_id;
              const isSelected = selectedNodeId === node.node_id;
              const slot = Object.entries(snapshot.topology.hotkey_slots).find(([, id]) => id === node.node_id)?.[0];
              return (
                <div
                  key={node.node_id}
                  className={cn(
                    "node-card z-10 flex flex-col",
                    isSelected && "node-card-selected",
                    isFocused && snapshot.kvm_enabled && "node-card-focused",
                    drag?.id === node.node_id && "node-card-dragging",
                    node.status === "isolated" && "opacity-75",
                  )}
                  style={{ left: point.x, top: point.y, width: CARD_W, height: CARD_H }}
                  onPointerDown={(event) => startDrag(event, node)}
                  onClick={() => setSelectedNodeId(node.node_id)}
                >
                  <div className="flex items-center gap-2 border-b border-hairline px-2.5 py-2">
                    <NodeGlyph os={node.os} focused={isFocused && snapshot.kvm_enabled} local={node.is_local} />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1">
                        <span className="truncate text-[12px] font-semibold text-slate-200">{node.name}</span>
                        {node.is_local ? (
                          <span className="native-badge h-[14px] border-emerald-500/20 bg-emerald-500/10 px-1 text-[11px] text-emerald-300">
                            本机
                          </span>
                        ) : null}
                      </div>
                      <div className="mt-0.5 flex items-center gap-1.5">
                        <StatusDot status={node.status} />
                        <span className="mono text-[11px] text-slate-600">{statusLabel(node.status)}</span>
                        <span className="mono text-[11px] text-slate-600">·</span>
                        <span className="mono text-[11px] text-slate-600">
                          {node.is_local ? "local" : node.rtt_ms != null ? `${node.rtt_ms.toFixed(1)} ms` : "—"}
                        </span>
                      </div>
                    </div>
                    {slot ? <span className="native-badge h-[15px] px-1 text-[11px]">Opt+{slot}</span> : null}
                  </div>

                  <div className="min-h-0 flex-1 px-2.5 py-2">
                    <div className="mb-1 flex items-center justify-between">
                      <span className="panel-label text-[11px]">显示器</span>
                      <span className="mono text-[11px] text-slate-600">{node.displays.length}</span>
                    </div>
                    {node.displays.length === 0 ? (
                      <div className="flex h-[52px] items-center justify-center rounded-[4px] border border-dashed border-white/10">
                        <span className="mono flex items-center gap-1 text-[11px] text-slate-600">
                          <Server size={9} /> headless
                        </span>
                      </div>
                    ) : (
                      <div className="grid grid-cols-2 gap-1.5">
                        {node.displays.slice(0, 4).map((display) => (
                          <div
                            key={display.id}
                            className={cn(
                              "relative flex h-[52px] flex-col justify-between rounded-[4px] border p-1.5",
                              display.primary
                                ? "border-blue-400/30 bg-blue-500/[0.07]"
                                : "border-white/10 bg-black/20",
                            )}
                          >
                            <Monitor size={10} className={display.primary ? "text-blue-400" : "text-slate-600"} />
                            <div>
                              <p className="mono truncate text-[11px] text-slate-300">
                                {display.width}×{display.height}
                              </p>
                              <p className="mono text-[11px] text-slate-600">
                                @{display.scale}x {display.primary ? "· 主屏" : ""}
                              </p>
                            </div>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>

                  <div className="flex items-center justify-between border-t border-hairline px-2.5 py-1.5">
                    <span className="mono text-[11px] uppercase tracking-[0.05em] text-slate-600">
                      {node.role === "headless" ? "headless" : "desktop"} · {node.os.replace("_", "")}
                    </span>
                    {isFocused && snapshot.kvm_enabled ? (
                      <span className="flex items-center gap-1 text-[11px] text-emerald-400">
                        <Crosshair size={8} /> KVM 焦点
                      </span>
                    ) : (
                      <span className="mono text-[11px] text-slate-600">
                        {node.clipboard_mode === "paused" ? "剪贴板暂停" : "剪贴板同步"}
                      </span>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </div>

        <div className="pointer-events-none absolute bottom-3 left-1/2 z-20 -translate-x-1/2">
          <div className="floating-pill pointer-events-auto flex h-8 items-center gap-1 px-1.5">
            <button type="button" className="native-btn native-btn-sm" onClick={autoArrange}>
              <LayoutGrid size={10} />
              自动对齐
            </button>
            <button type="button" className="native-btn native-btn-sm" onClick={resetLayout} disabled={!dirty}>
              <RotateCcw size={10} />
              重置
            </button>
            <span className="mx-1 h-4 w-px bg-white/10" />
            <button
              type="button"
              className={cn("native-btn native-btn-sm", dirty && "native-btn-primary")}
              onClick={() => void saveLayout()}
              disabled={!dirty}
            >
              <Save size={10} />
              保存布局
            </button>
          </div>
        </div>
      </section>

      <aside className="flex w-[288px] shrink-0 flex-col border-l border-hairline bg-sidebar">
        <div className="pane-head pane-head-lg">
          <span className="font-medium">节点检查器</span>
          {selected ? <span className="native-badge">{selected.displays.length} 屏</span> : null}
        </div>

        {selected ? (
          <div className="min-h-0 flex-1 overflow-y-auto scroll-thin">
            <div className="border-b border-hairline px-3 py-2.5">
              <div className="flex items-center gap-2">
                <NodeGlyph os={selected.os} focused={selected.node_id === snapshot.focused_node_id} local={selected.is_local} />
                <div className="min-w-0 flex-1">
                  <p className="truncate text-[12px] font-semibold text-slate-200">{selected.name}</p>
                  <p className="mono text-[11px] text-slate-600">
                    {selected.addr}:{selected.control_port}
                  </p>
                </div>
                <StatusDot status={selected.status} />
              </div>
              <div className="mono mt-2 flex flex-wrap items-center gap-1 text-[11px] text-slate-500">
                <span className="native-badge">{selected.os}</span>
                <span className="native-badge">{selected.role}</span>
                <span className="native-badge">{selected.input_port}</span>
                {selected.is_local ? <span className="native-badge text-emerald-300">本机</span> : null}
              </div>
            </div>

            <Section label="显示器排布">
              {selected.displays.length === 0 ? (
                <p className="mono text-[11px] text-slate-600">headless · 无显示器输出</p>
              ) : (
                <div className="space-y-1">
                  {selected.displays.map((display) => (
                    <div key={display.id} className="flex items-center gap-2 rounded-[4px] border border-white/[0.06] bg-black/15 px-2 py-1.5">
                      <Monitor size={10} className={display.primary ? "text-blue-400" : "text-slate-600"} />
                      <span className="mono min-w-0 flex-1 truncate text-[11px] text-slate-300">
                        {display.width}×{display.height}
                      </span>
                      <span className="mono text-[11px] text-slate-600">@{display.scale}x</span>
                      {display.primary ? <span className="native-badge h-[14px] text-[11px]">主屏</span> : null}
                    </div>
                  ))}
                </div>
              )}
            </Section>

            <Section label="KVM">
              <button
                type="button"
                className="native-btn w-full"
                disabled={selected.status !== "online" || selected.node_id === snapshot.focused_node_id}
                onClick={() =>
                  void execute(() => api.focusNode(selected.node_id), {
                    success: `KVM 焦点 → ${selected.name}`,
                  })
                }
              >
                <Crosshair size={11} />
                {selected.node_id === snapshot.focused_node_id ? "当前焦点" : "设为当前焦点"}
              </button>
              <div className="mt-2">
                <div className="mb-1 flex items-center justify-between">
                  <span className="panel-label text-[11px]">Opt+1..9 槽位</span>
                  <span className="mono text-[11px] text-slate-600">{currentSlot ? `Opt+${currentSlot}` : "未分配"}</span>
                </div>
                <div className="grid grid-cols-9 gap-1">
                  {Array.from({ length: 9 }, (_, index) => index + 1).map((slot) => (
                    <button
                      key={slot}
                      type="button"
                      onClick={() => assignSlot(slot)}
                      className={cn(
                        "flex h-5 items-center justify-center rounded-[3px] border font-mono text-[11px] transition",
                        currentSlot === String(slot)
                          ? "border-blue-400/50 bg-blue-500/20 text-blue-200"
                          : "border-white/10 bg-black/20 text-slate-500 hover:text-slate-300",
                      )}
                    >
                      {slot}
                    </button>
                  ))}
                </div>
              </div>
            </Section>

            <Section label="输入与同步">
              <ToggleRow
                label="滚轮反转"
                checked={selected.scroll_invert}
                onChange={(next) =>
                  void execute(() => api.setNodeScrollInvert(selected.node_id, next), {
                    success: `${selected.name} 滚轮方向已${next ? "反转" : "恢复"}`,
                  })
                }
              />
              <div className="mt-2">
                <span className="panel-label text-[11px]">剪贴板模式</span>
                <div className="seg mt-1 w-full">
                  {(
                    [
                      ["bidirectional", "双向"],
                      ["send_only", "仅发"],
                      ["paused", "暂停"],
                    ] as const
                  ).map(([mode, label]) => (
                    <button
                      key={mode}
                      type="button"
                      className={cn("seg-btn flex-1", selected.clipboard_mode === mode && "seg-btn-active")}
                      onClick={() =>
                        void execute(() => api.setClipboardMode(selected.node_id, mode), {
                          success: `${selected.name} 剪贴板 → ${label}`,
                        })
                      }
                    >
                      {label}
                    </button>
                  ))}
                </div>
              </div>
            </Section>

            <Section label="节点服务">
              <ToggleRow
                label="节点隔离"
                checked={selected.status === "isolated"}
                disabled={selected.is_local}
                onChange={(next) =>
                  void execute(() => api.setNodeIsolation(selected.node_id, next), {
                    success: next ? `${selected.name} 已隔离` : `${selected.name} 已恢复入网`,
                  })
                }
              />
              <ToggleRow
                label="sshd 服务"
                checked={snapshot.telemetry[selected.node_id]?.sshd_running ?? selected.ssh_enabled}
                disabled={selected.status !== "online"}
                onChange={(next) =>
                  void execute(() => api.toggleNodeSshd(selected.node_id, next), {
                    success: `${selected.name} sshd ${next ? "已启用" : "已停止"}`,
                  })
                }
              />
            </Section>

            <Section label="实时资源">
              {(() => {
                const telemetry = snapshot.telemetry[selected.node_id];
                if (!telemetry) return <p className="mono text-[11px] text-slate-600">等待 telemetry…</p>;
                const gpu = telemetry.gpus[0];
                return (
                  <div className="space-y-2">
                    <MeterRow label="CPU" value={telemetry.cpu_pct} text={`${telemetry.cpu_pct.toFixed(1)}%`} tone={telemetry.cpu_pct > 82 ? "rose" : "blue"} />
                    <MeterRow
                      label="RAM"
                      value={pct(telemetry.mem_used_mb, telemetry.mem_total_mb)}
                      text={`${formatMb(telemetry.mem_used_mb)} / ${formatMb(telemetry.mem_total_mb)}`}
                      tone="teal"
                    />
                    <MeterRow
                      label="GPU"
                      value={gpu?.util_pct ?? 0}
                      text={gpu ? `${gpu.util_pct.toFixed(0)}% · ${formatMb(gpu.mem_used_mb)}` : "—"}
                      tone={gpu && gpu.util_pct > 85 ? "rose" : "sky"}
                    />
                    <MeterRow
                      label="Disk"
                      value={pct(telemetry.disk_used_gb, telemetry.disk_total_gb)}
                      text={`${formatGb(telemetry.disk_used_gb)} / ${formatGb(telemetry.disk_total_gb)}`}
                      tone="amber"
                    />
                  </div>
                );
              })()}
            </Section>

            <Section label="操作">
              <button type="button" className="native-btn w-full" onClick={() => onOpenTerminal(selected.node_id)}>
                <SquareTerminal size={11} />
                打开终端
              </button>
              <button
                type="button"
                className="native-btn native-btn-danger mt-1.5 w-full"
                disabled={selected.is_local}
                onClick={() => {
                  if (selected.is_local) return;
                  if (!window.confirm(`从 Mesh 中移除 ${selected.name}？相关 PTY 会话与任务会被清理。`)) return;
                  void execute(() => api.removePeer(selected.node_id), {
                    success: `已移除 ${selected.name}`,
                  });
                }}
              >
                <Trash2 size={11} />
                移除节点
              </button>
            </Section>
          </div>
        ) : (
          <div className="flex flex-1 items-center justify-center px-4 text-center">
            <p className="text-[11px] text-slate-600">在画布或侧边栏选择一个节点</p>
          </div>
        )}
      </aside>
    </div>
  );
}

function Section({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="border-b border-hairline px-3 py-2.5">
      <div className="panel-label mb-1.5">{label}</div>
      {children}
    </div>
  );
}

function ToggleRow({
  label,
  checked,
  onChange,
  disabled,
}: {
  label: string;
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
}) {
  return (
    <div className="flex h-7 items-center justify-between gap-2">
      <span className="text-[11px] text-slate-400">{label}</span>
      <Switch checked={checked} onChange={onChange} disabled={disabled} label={label} />
    </div>
  );
}

function MeterRow({
  label,
  value,
  text,
  tone,
}: {
  label: string;
  value: number;
  text: string;
  tone: "blue" | "teal" | "amber" | "rose" | "sky";
}) {
  return (
    <div>
      <div className="flex items-center justify-between gap-2">
        <span className="mono text-[11px] uppercase text-slate-500">{label}</span>
        <span className="mono text-[11px] text-slate-400">{text}</span>
      </div>
      <Meter value={value} tone={tone} className="mt-1 h-[3px]" />
    </div>
  );
}
