import { useEffect, useMemo, useState } from "react";
import {
  Copy,
  Cpu,
  Gauge,
  HardDrive,
  Lock,
  MemoryStick,
  Search,
  ShieldAlert,
  SquareTerminal,
  Thermometer,
  Trash2,
  Unlock,
  Users,
} from "lucide-react";
import type { AuditEvent, AuditSource, HostTelemetry, NodeInfo } from "../types/mesh";
import type { DesktopPageProps } from "../lib/views";
import { api } from "../lib/ipc";
import {
  AUDIT_SOURCE_LABEL,
  clockTime,
  cn,
  copyText,
  formatDuration,
  formatMb,
  fullTime,
  pct,
  relativeTime,
} from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { NodeGlyph } from "../components/NodeVisuals";
import { EmptyState, Meter, Switch } from "../components/ui";

const SOURCES: AuditSource[] = [
  "pty_terminal",
  "open_ssh",
  "power_shell",
  "file_transfer",
  "kvm",
  "system",
];

const SOURCE_TONE: Record<AuditSource, string> = {
  pty_terminal: "text-blue-200 border-blue-400/30 bg-blue-500/12",
  open_ssh: "text-cyan-200 border-cyan-400/30 bg-cyan-500/12",
  power_shell: "text-violet-200 border-violet-400/30 bg-violet-500/12",
  file_transfer: "text-amber-200 border-amber-400/30 bg-amber-500/12",
  kvm: "text-emerald-200 border-emerald-400/30 bg-emerald-500/12",
  system: "text-slate-300 border-slate-400/25 bg-slate-500/12",
};

const SEVERITY_TONE: Record<AuditEvent["severity"], string> = {
  info: "bg-slate-400",
  warn: "bg-amber-400",
  alert: "bg-red-400",
};

export function AuditFleetPage({ onOpenTerminal }: DesktopPageProps) {
  const { snapshot, execute, toast, selectedNodeId, setSelectedNodeId } = useMesh();
  const [nodeFilter, setNodeFilter] = useState<string>("all");
  const [sourceFilter, setSourceFilter] = useState<AuditSource | "all">("all");
  const [search, setSearch] = useState("");
  const [fetched, setFetched] = useState<AuditEvent[]>([]);
  const [selectedEventId, setSelectedEventId] = useState<string | null>(null);

  useEffect(() => {
    setNodeFilter(selectedNodeId ?? "all");
  }, [selectedNodeId]);

  useEffect(() => {
    let cancelled = false;
    void api
      .getAuditEvents(
        nodeFilter === "all" ? null : nodeFilter,
        sourceFilter === "all" ? null : sourceFilter,
        300,
      )
      .then((events) => {
        if (!cancelled) setFetched(events);
      })
      .catch((error) => {
        if (!cancelled) console.warn("[meshdesk] getAuditEvents failed", error);
      });
    return () => {
      cancelled = true;
    };
  }, [nodeFilter, sourceFilter]);

  const merged = useMemo(() => {
    if (!snapshot) return [];
    const map = new Map<string, AuditEvent>();
    for (const event of [...snapshot.audit_events, ...fetched]) map.set(event.id, event);
    return [...map.values()].sort(
      (a, b) => new Date(b.timestamp).getTime() - new Date(a.timestamp).getTime(),
    );
  }, [snapshot?.audit_events, fetched]);

  const events = useMemo(
    () =>
      merged.filter((event) => {
        if (nodeFilter !== "all" && event.node_id !== nodeFilter) return false;
        if (sourceFilter !== "all" && event.source !== sourceFilter) return false;
        if (search.trim()) {
          const needle = search.trim().toLowerCase();
          const haystack =
            `${event.command_or_summary} ${event.actor} ${event.node_name} ${event.detail ?? ""} ${event.source}`.toLowerCase();
          if (!haystack.includes(needle)) return false;
        }
        return true;
      }),
    [merged, nodeFilter, sourceFilter, search],
  );

  useEffect(() => {
    if (!events.some((event) => event.id === selectedEventId)) {
      setSelectedEventId(events[0]?.id ?? null);
    }
  }, [events.map((event) => event.id).join("|"), selectedEventId]);

  if (!snapshot) return null;

  const selectedEvent = events.find((event) => event.id === selectedEventId) ?? null;
  const selectedNode = snapshot.nodes.find((node) => node.node_id === selectedEvent?.node_id);
  const online = snapshot.nodes.filter((node) => node.status === "online").length;
  const runningTaskCount = Object.values(snapshot.task_statuses).filter((s) => s.running).length;
  const activeSshTotal = Object.values(snapshot.telemetry).reduce(
    (sum, t) => sum + (t.active_ssh_sessions ?? 0),
    0,
  );

  const clearAudit = async () => {
    if (!window.confirm("清空全部审计事件？此操作不可撤销。")) return;
    await execute(() => api.clearAuditEvents(), { success: "审计日志已清空" });
    setFetched([]);
    setSelectedEventId(null);
  };

  return (
    <div className="flex h-full min-h-0 w-full flex-col overflow-hidden">
      {/* Top Fleet Telemetry Strip */}
      <div className="flex h-[112px] shrink-0 items-stretch gap-2.5 overflow-x-auto scroll-thin border-b border-hairline bg-sidebar p-2.5">
        {snapshot.nodes.map((node) => (
          <FleetCard
            key={node.node_id}
            node={node}
            telemetry={snapshot.telemetry[node.node_id]}
            selected={node.node_id === selectedNodeId}
            onSelect={() => setSelectedNodeId(node.node_id)}
            onSshd={(enable) =>
              void execute(() => api.toggleNodeSshd(node.node_id, enable), {
                success: `${node.name} sshd ${enable ? "已启用" : "已停止"}`,
              })
            }
          />
        ))}

        <div className="flex w-[124px] shrink-0 flex-col justify-between rounded-lg border border-white/[0.075] bg-[#171b23] p-2.5">
          <div className="panel-label">Mesh 概览</div>
          <div className="mono grid grid-cols-2 gap-x-1 gap-y-1 text-[11px]">
            <span className="text-[#7d8696]">在线</span>
            <span className="text-right font-medium text-emerald-300">
              {online}/{snapshot.nodes.length}
            </span>
            <span className="text-[#7d8696]">SSH</span>
            <span className="text-right font-medium text-slate-200">{activeSshTotal}</span>
            <span className="text-[#7d8696]">任务</span>
            <span className="text-right font-medium text-slate-200">{runningTaskCount}</span>
          </div>
        </div>
      </div>

      {/* Main Split: Audit Stream + Detail Inspector */}
      <div className="flex min-h-0 flex-1">
        <section className="flex min-w-0 flex-1 flex-col">
          {/* Filter Bar */}
          <div className="flex h-[44px] shrink-0 items-center gap-2 border-b border-hairline bg-sidebar px-3">
            <select
              className="native-select h-[28px] w-[150px] shrink-0"
              value={nodeFilter}
              onChange={(event) => {
                setNodeFilter(event.target.value);
                if (event.target.value !== "all") setSelectedNodeId(event.target.value);
              }}
            >
              <option value="all">全部节点</option>
              {snapshot.nodes.map((node) => (
                <option key={node.node_id} value={node.node_id}>
                  {node.name}
                </option>
              ))}
            </select>

            <select
              className="native-select h-[28px] w-[108px] shrink-0"
              value={sourceFilter}
              onChange={(event) => setSourceFilter(event.target.value as AuditSource | "all")}
            >
              <option value="all">全部来源</option>
              {SOURCES.map((source) => (
                <option key={source} value={source}>
                  {AUDIT_SOURCE_LABEL[source]}
                </option>
              ))}
            </select>

            <div className="relative min-w-[140px] flex-1">
              <Search
                size={13}
                className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-[#727a8a]"
              />
              <input
                className="native-input h-[28px] pl-8"
                placeholder="搜索命令、执行者或详情…"
                value={search}
                onChange={(event) => setSearch(event.target.value)}
              />
            </div>

            <span className="native-badge shrink-0">{events.length} 条</span>
            <button
              type="button"
              className="native-btn native-btn-sm native-btn-danger shrink-0"
              onClick={() => void clearAudit()}
            >
              <Trash2 size={12} />
              <span>清空</span>
            </button>
          </div>

          <div className="audit-grid audit-head-row native-table-head shrink-0">
            <span>时间</span>
            <span>节点</span>
            <span>来源</span>
            <span>级别</span>
            <span>命令 / 摘要</span>
            <span className="text-right">退出码</span>
          </div>

          <div className="min-h-0 flex-1 overflow-y-auto scroll-thin bg-[#0d0f13]">
            {events.length === 0 ? (
              <EmptyState
                icon={<ShieldAlert size={18} />}
                title="没有匹配的审计事件"
                description="可调整上方节点或来源过滤器，操作终端、SSH 或文件传输后将自动记录。"
              />
            ) : (
              events.map((event) => (
                <button
                  key={event.id}
                  type="button"
                  onClick={() => setSelectedEventId(event.id)}
                  className={cn(
                    "audit-grid audit-row w-full text-left",
                    selectedEventId === event.id && "audit-row-active",
                  )}
                >
                  <span className="text-[#8f97a6]">{clockTime(event.timestamp)}</span>
                  <span className="truncate font-sans text-[12px] text-slate-200">
                    {event.node_name}
                  </span>
                  <span className="truncate">
                    <span
                      className={cn(
                        "native-badge h-[20px] max-w-full border px-1.5",
                        SOURCE_TONE[event.source],
                      )}
                    >
                      {AUDIT_SOURCE_LABEL[event.source]}
                    </span>
                  </span>
                  <span className="flex items-center gap-1.5 text-[11px] text-[#a3aab8]">
                    <span className={cn("h-1.5 w-1.5 rounded-full", SEVERITY_TONE[event.severity])} />
                    {event.severity}
                  </span>
                  <span className="truncate text-slate-100">{event.command_or_summary}</span>
                  <span
                    className={cn(
                      "text-right font-medium",
                      event.exit_code == null
                        ? "text-[#727a8a]"
                        : event.exit_code === 0
                          ? "text-emerald-400"
                          : "text-red-400",
                    )}
                  >
                    {event.exit_code ?? "—"}
                  </span>
                </button>
              ))
            )}
          </div>
        </section>

        {/* Right Event Inspector */}
        <aside className="flex w-[328px] shrink-0 flex-col border-l border-hairline bg-sidebar">
          <div className="pane-head pane-head-lg">
            <span className="text-[12.5px] font-semibold text-slate-200">事件详情</span>
            {selectedEvent ? (
              <span className="native-badge">
                <span
                  className={cn("h-1.5 w-1.5 rounded-full", SEVERITY_TONE[selectedEvent.severity])}
                />
                {selectedEvent.severity}
              </span>
            ) : null}
          </div>

          {selectedEvent ? (
            <div className="select-text min-h-0 flex-1 space-y-2.5 overflow-y-auto scroll-thin p-3">
              {/* Metadata card */}
              <div className="inspector-card space-y-2">
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className={cn("native-badge border", SOURCE_TONE[selectedEvent.source])}>
                    {AUDIT_SOURCE_LABEL[selectedEvent.source]}
                  </span>
                  <span className="native-badge">{selectedEvent.node_name}</span>
                  <span className="mono text-[11px] text-[#8f97a6]">{selectedEvent.actor}</span>
                </div>
                <p className="mono text-[11.5px] text-slate-200">
                  {fullTime(selectedEvent.timestamp)}
                </p>
                <p className="mono truncate text-[10.5px] text-[#7d8696]">{selectedEvent.id}</p>
              </div>

              {/* Command / Summary */}
              <div className="inspector-card space-y-1.5">
                <div className="flex items-center justify-between">
                  <span className="panel-label">命令 / 摘要</span>
                  <button
                    type="button"
                    className="icon-btn h-5 w-5"
                    title="复制命令"
                    onClick={async () => {
                      const ok = await copyText(selectedEvent.command_or_summary);
                      toast(ok ? "已复制命令摘要" : "复制失败", ok ? "success" : "error");
                    }}
                  >
                    <Copy size={11} />
                  </button>
                </div>
                <pre className="select-text whitespace-pre-wrap break-words rounded-md border border-white/[0.06] bg-[#0b0d11] px-2.5 py-2 font-mono text-[11.5px] leading-relaxed text-slate-200">
                  {selectedEvent.command_or_summary}
                </pre>
              </div>

              {/* stdout / stderr */}
              <div className="inspector-card space-y-1.5">
                <div className="panel-label">stdout / stderr</div>
                <pre className="select-text max-h-[200px] overflow-auto scroll-thin whitespace-pre-wrap break-words rounded-md border border-white/[0.06] bg-[#0b0d11] px-2.5 py-2 font-mono text-[11px] leading-relaxed text-[#a3aab8]">
                  {selectedEvent.detail || "(无标准输出)"}
                </pre>
              </div>

              {/* Metrics */}
              <div className="grid grid-cols-2 gap-2">
                <DetailField
                  label="退出码"
                  value={selectedEvent.exit_code == null ? "—" : String(selectedEvent.exit_code)}
                />
                <DetailField label="耗时" value={formatDuration(selectedEvent.duration_ms)} />
                <DetailField label="来源类型" value={selectedEvent.source} />
                <DetailField label="相对时间" value={relativeTime(selectedEvent.timestamp)} />
              </div>

              {/* Quick Actions */}
              <div className="grid grid-cols-2 gap-2">
                <button
                  type="button"
                  className="native-btn native-btn-sm"
                  disabled={!selectedNode || selectedNode.is_local}
                  onClick={() =>
                    selectedNode &&
                    void execute(
                      () =>
                        api.setNodeIsolation(
                          selectedNode.node_id,
                          selectedNode.status !== "isolated",
                        ),
                      {
                        success:
                          selectedNode.status === "isolated"
                            ? `${selectedNode.name} 已恢复入网`
                            : `${selectedNode.name} 已隔离`,
                      },
                    )
                  }
                >
                  {selectedNode?.status === "isolated" ? <Unlock size={12} /> : <Lock size={12} />}
                  <span>{selectedNode?.status === "isolated" ? "恢复节点" : "隔离节点"}</span>
                </button>
                <button
                  type="button"
                  className="native-btn native-btn-sm native-btn-primary"
                  onClick={() => onOpenTerminal(selectedEvent.node_id)}
                >
                  <SquareTerminal size={12} />
                  <span>打开终端</span>
                </button>
              </div>

              {/* Raw Event JSON */}
              <div className="inspector-card space-y-1.5">
                <div className="flex items-center justify-between">
                  <span className="panel-label">原始事件 JSON</span>
                  <button
                    type="button"
                    className="native-btn native-btn-xs"
                    onClick={async () => {
                      const ok = await copyText(JSON.stringify(selectedEvent, null, 2));
                      toast(ok ? "事件 JSON 已复制" : "复制失败", ok ? "success" : "error");
                    }}
                  >
                    复制
                  </button>
                </div>
                <pre className="select-text mono max-h-[150px] overflow-auto scroll-thin whitespace-pre-wrap break-words rounded-md border border-white/[0.06] bg-[#0b0d11] px-2.5 py-2 text-[10.5px] leading-relaxed text-[#8f97a6]">
                  {JSON.stringify(selectedEvent, null, 2)}
                </pre>
              </div>
            </div>
          ) : (
            <div className="flex flex-1 flex-col items-center justify-center px-4 text-center">
              <ShieldAlert size={18} className="text-[#727a8a]" />
              <p className="mt-2 text-[12px] text-[#7d8696]">选择一条审计事件查看详情</p>
            </div>
          )}
        </aside>
      </div>
    </div>
  );
}

function FleetCard({
  node,
  telemetry,
  selected,
  onSelect,
  onSshd,
}: {
  node: NodeInfo;
  telemetry: HostTelemetry | undefined;
  selected: boolean;
  onSelect: () => void;
  onSshd: (enable: boolean) => void;
}) {
  const gpu = telemetry?.gpus[0];
  return (
    <div
      role="button"
      tabIndex={0}
      onClick={onSelect}
      onKeyDown={(event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          onSelect();
        }
      }}
      className={cn(
        "flex min-w-[262px] flex-1 basis-[268px] flex-col justify-between rounded-lg border px-2.5 py-2 text-left transition",
        selected
          ? "border-blue-400/45 bg-blue-500/[0.1] shadow-[inset_0_1px_0_rgba(255,255,255,0.06)]"
          : "border-white/[0.075] bg-[#171b23] hover:border-white/15 hover:bg-[#1a1f28]",
        node.status === "isolated" && "border-amber-400/30",
      )}
    >
      <div className="flex w-full items-center gap-1.5">
        <NodeGlyph os={node.os} local={node.is_local} status={node.status} size="sm" />
        <span className="min-w-0 flex-1 truncate text-[12px] font-semibold text-slate-100">
          {node.name}
        </span>
        <span className="mono hidden text-[10.5px] text-[#7d8696] xl:inline">{node.addr}</span>
        <span
          className="ml-1 flex shrink-0 items-center gap-1"
          onClick={(event) => event.stopPropagation()}
          onKeyDown={(event) => event.stopPropagation()}
        >
          <span className="mono text-[10px] uppercase text-[#7d8696]">ssh</span>
          <Switch
            checked={Boolean(telemetry?.sshd_running ?? node.ssh_enabled)}
            disabled={node.status !== "online"}
            onChange={onSshd}
            label={`${node.name} sshd`}
          />
        </span>
      </div>

      {telemetry ? (
        <div className="mt-2 grid w-full grid-cols-[1fr_1fr_1fr_1fr_auto] gap-2.5">
          <MiniMetric
            icon={<Cpu size={10} />}
            label="CPU"
            value={`${telemetry.cpu_pct.toFixed(0)}%`}
            value2={node.is_local ? "local" : node.rtt_ms ? `${node.rtt_ms.toFixed(1)}ms` : "—"}
            meter={telemetry.cpu_pct}
            tone={telemetry.cpu_pct > 82 ? "rose" : "blue"}
          />
          <MiniMetric
            icon={<MemoryStick size={10} />}
            label="RAM"
            value={`${pct(telemetry.mem_used_mb, telemetry.mem_total_mb).toFixed(0)}%`}
            value2={formatMb(telemetry.mem_used_mb)}
            meter={pct(telemetry.mem_used_mb, telemetry.mem_total_mb)}
            tone="teal"
          />
          <MiniMetric
            icon={<Gauge size={10} />}
            label="GPU"
            value={gpu ? `${gpu.util_pct.toFixed(0)}%` : "—"}
            value2={gpu ? formatMb(gpu.mem_used_mb) : "无 GPU"}
            meter={gpu?.util_pct ?? 0}
            tone={gpu && gpu.util_pct > 85 ? "rose" : "sky"}
          />
          <MiniMetric
            icon={<HardDrive size={10} />}
            label="Disk"
            value={`${pct(telemetry.disk_used_gb, telemetry.disk_total_gb).toFixed(0)}%`}
            value2={`${telemetry.disk_used_gb.toFixed(0)} GB`}
            meter={pct(telemetry.disk_used_gb, telemetry.disk_total_gb)}
            tone="amber"
          />
          <div className="flex flex-col items-end justify-center gap-0.5 pl-1">
            <span className="mono flex items-center gap-1 text-[10.5px] text-[#a3aab8]">
              <Users size={10} className="text-[#727a8a]" />
              {telemetry.active_ssh_sessions}
            </span>
            <span className="mono flex items-center gap-1 text-[10.5px] text-[#8f97a6]">
              <Thermometer size={10} className="text-[#727a8a]" />
              {gpu?.temp_c != null ? `${gpu.temp_c.toFixed(0)}°` : "—"}
            </span>
          </div>
        </div>
      ) : (
        <div className="mt-2 text-[11.5px] text-[#7d8696]">等待遥测数据…</div>
      )}
    </div>
  );
}

function MiniMetric({
  icon,
  label,
  value,
  value2,
  meter,
  tone,
}: {
  icon: React.ReactNode;
  label: string;
  value: string;
  value2: string;
  meter: number;
  tone: "blue" | "teal" | "sky" | "amber" | "rose";
}) {
  return (
    <div className="min-w-0">
      <div className="flex items-center justify-between gap-1">
        <span className="mono flex items-center gap-1 text-[10px] uppercase text-[#7d8696]">
          {icon}
          {label}
        </span>
        <span className="mono text-[11px] font-medium text-slate-200">{value}</span>
      </div>
      <Meter value={meter} tone={tone} className="mt-1 h-[3px]" />
      <span className="mono mt-0.5 block truncate text-[10px] text-[#7d8696]">{value2}</span>
    </div>
  );
}

function DetailField({ label, value }: { label: string; value: string }) {
  return (
    <div className="inspector-card px-2.5 py-2">
      <p className="panel-label">{label}</p>
      <p className="mono mt-1 truncate text-[12px] text-slate-200">{value}</p>
    </div>
  );
}
