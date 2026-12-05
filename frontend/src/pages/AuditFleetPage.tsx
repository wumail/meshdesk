import { useEffect, useMemo, useState } from "react";
import {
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
  X,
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
  formatGb,
  formatMb,
  fullTime,
  pct,
  relativeTime,
} from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { NodeGlyph } from "../components/NodeVisuals";
import { Meter, StatusDot, Switch } from "../components/ui";

const SOURCES: AuditSource[] = ["pty_terminal", "open_ssh", "power_shell", "file_transfer", "kvm", "system"];

const SOURCE_TONE: Record<AuditSource, string> = {
  pty_terminal: "text-blue-300 border-blue-400/25 bg-blue-500/10",
  open_ssh: "text-cyan-300 border-cyan-400/25 bg-cyan-500/10",
  power_shell: "text-violet-300 border-violet-400/25 bg-violet-500/10",
  file_transfer: "text-amber-300 border-amber-400/25 bg-amber-500/10",
  kvm: "text-emerald-300 border-emerald-400/25 bg-emerald-500/10",
  system: "text-slate-300 border-slate-400/20 bg-slate-500/10",
};

const SEVERITY_TONE: Record<AuditEvent["severity"], string> = {
  info: "bg-slate-500",
  warn: "bg-amber-500",
  alert: "bg-red-500",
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

  const clearAudit = async () => {
    if (!window.confirm("清空全部审计事件？此操作不可撤销。")) return;
    await execute(() => api.clearAuditEvents(), { success: "审计日志已清空" });
    setFetched([]);
    setSelectedEventId(null);
  };

  return (
    <div className="flex h-full min-h-0 w-full flex-col overflow-hidden">
      <div className="flex h-[78px] shrink-0 items-stretch gap-1.5 overflow-x-auto scroll-thin border-b border-hairline bg-sidebar px-2 py-1.5">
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
        <div className="mono flex w-[104px] shrink-0 flex-col justify-center gap-1 rounded-[5px] border border-hairline bg-black/15 px-2 text-[11px] text-slate-600">
          <span className="text-slate-400">
            在线 {online}/{snapshot.nodes.length}
          </span>
          <span>{events.length} events</span>
          <span>{Object.values(snapshot.task_statuses).filter((status) => status.running).length} tasks</span>
        </div>
      </div>

      <div className="flex min-h-0 flex-1">
        <section className="flex min-w-0 flex-1 flex-col">
          <div className="flex h-[34px] shrink-0 items-center gap-1.5 border-b border-hairline bg-[#151820] px-2">
            <select
              className="native-select h-[24px] w-[132px] text-[11px]"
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
              className="native-select h-[24px] w-[110px] text-[11px]"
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
            <div className="relative min-w-0 flex-1">
              <Search size={10} className="absolute left-2 top-1/2 -translate-y-1/2 text-slate-600" />
              <input
                className="native-input h-[24px] pl-6 text-[11px]"
                placeholder="搜索命令 / actor / 详情…"
                value={search}
                onChange={(event) => setSearch(event.target.value)}
              />
            </div>
            <span className="native-badge shrink-0">{events.length} 条</span>
            <button type="button" className="native-btn native-btn-xs native-btn-danger shrink-0" onClick={() => void clearAudit()}>
              <Trash2 size={9} />
              清空
            </button>
          </div>

          <div className="audit-grid audit-head-row native-table-head shrink-0 px-2.5">
            <span>时间</span>
            <span>节点</span>
            <span>来源</span>
            <span>级别</span>
            <span>摘要</span>
            <span className="text-right">退出码</span>
          </div>

          <div className="min-h-0 flex-1 overflow-y-auto scroll-thin">
            {events.length === 0 ? (
              <div className="flex h-full flex-col items-center justify-center text-center">
                <ShieldAlert size={18} className="text-slate-600" />
                <p className="mt-2 text-[11px] text-slate-500">没有匹配的审计事件</p>
                <p className="mt-1 text-[11px] text-slate-600">调整节点 / 来源过滤器，或触发一次操作。</p>
              </div>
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
                  <span className="text-slate-500">{clockTime(event.timestamp)}</span>
                  <span className="truncate text-slate-400">{event.node_name}</span>
                  <span className="truncate">
                    <span className={cn("native-badge h-[15px] max-w-full border px-1 text-[11px]", SOURCE_TONE[event.source])}>
                      {AUDIT_SOURCE_LABEL[event.source]}
                    </span>
                  </span>
                  <span className="flex items-center gap-1 text-[11px] text-slate-500">
                    <span className={cn("h-1.5 w-1.5 rounded-full", SEVERITY_TONE[event.severity])} />
                    {event.severity}
                  </span>
                  <span className="truncate text-slate-300">{event.command_or_summary}</span>
                  <span
                    className={cn(
                      "text-right",
                      event.exit_code == null
                        ? "text-slate-600"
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

        <aside className="flex w-[310px] shrink-0 flex-col border-l border-hairline bg-sidebar">
          <div className="pane-head">
            <span className="font-medium">事件详情</span>
            {selectedEvent ? (
              <span className="flex items-center gap-1">
                <span className={cn("h-1.5 w-1.5 rounded-full", SEVERITY_TONE[selectedEvent.severity])} />
                <span className="mono text-[11px] text-slate-500">{selectedEvent.severity}</span>
              </span>
            ) : null}
          </div>

          {selectedEvent ? (
            <div className="select-text min-h-0 flex-1 overflow-y-auto scroll-thin">
              <div className="border-b border-hairline px-3 py-2.5">
                <div className="flex flex-wrap items-center gap-1">
                  <span className={cn("native-badge h-[16px] border px-1 text-[11px]", SOURCE_TONE[selectedEvent.source])}>
                    {AUDIT_SOURCE_LABEL[selectedEvent.source]}
                  </span>
                  <span className="native-badge h-[16px]">{selectedEvent.node_name}</span>
                  <span className="mono text-[11px] text-slate-600">{selectedEvent.actor}</span>
                </div>
                <p className="mono mt-2 text-[11px] text-slate-400">{fullTime(selectedEvent.timestamp)}</p>
                <p className="mono mt-0.5 text-[11px] text-slate-600">{selectedEvent.id}</p>
              </div>

              <div className="border-b border-hairline px-3 py-2.5">
                <div className="panel-label mb-1">命令 / 摘要</div>
                <pre className="select-text whitespace-pre-wrap break-words rounded-[4px] border border-hairline bg-black/25 px-2 py-1.5 font-mono text-[11px] leading-relaxed text-slate-300">
                  {selectedEvent.command_or_summary}
                </pre>
              </div>

              <div className="border-b border-hairline px-3 py-2.5">
                <div className="panel-label mb-1">stdout / stderr</div>
                <pre className="select-text max-h-[220px] overflow-auto scroll-thin whitespace-pre-wrap break-words rounded-[4px] border border-hairline bg-[#0b0d11] px-2 py-1.5 font-mono text-[11px] leading-relaxed text-slate-400">
                  {selectedEvent.detail || "(no output)"}
                </pre>
              </div>

              <div className="grid grid-cols-2 gap-1.5 border-b border-hairline px-3 py-2.5">
                <DetailField label="退出码" value={selectedEvent.exit_code == null ? "—" : String(selectedEvent.exit_code)} />
                <DetailField label="耗时" value={formatDuration(selectedEvent.duration_ms)} />
                <DetailField label="来源" value={selectedEvent.source} />
                <DetailField label="相对时间" value={relativeTime(selectedEvent.timestamp)} />
              </div>

              <div className="flex items-center gap-1.5 px-3 py-2.5">
                <button
                  type="button"
                  className="native-btn native-btn-sm flex-1"
                  disabled={!selectedNode || selectedNode.is_local}
                  onClick={() =>
                    selectedNode &&
                    void execute(
                      () => api.setNodeIsolation(selectedNode.node_id, selectedNode.status !== "isolated"),
                      {
                        success:
                          selectedNode.status === "isolated"
                            ? `${selectedNode.name} 已恢复入网`
                            : `${selectedNode.name} 已隔离`,
                      },
                    )
                  }
                >
                  {selectedNode?.status === "isolated" ? <Unlock size={10} /> : <Lock size={10} />}
                  {selectedNode?.status === "isolated" ? "恢复节点" : "隔离节点"}
                </button>
                <button
                  type="button"
                  className="native-btn native-btn-sm native-btn-primary flex-1"
                  onClick={() => onOpenTerminal(selectedEvent.node_id)}
                >
                  <SquareTerminal size={10} />
                  打开终端
                </button>
              </div>

              <div className="border-t border-hairline px-3 py-2">
                <div className="flex items-center justify-between">
                  <span className="panel-label text-[11px]">事件 JSON</span>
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
                <pre className="select-text mono mt-1 max-h-[160px] overflow-auto scroll-thin whitespace-pre-wrap break-words rounded-[4px] border border-hairline bg-[#0b0d11] px-2 py-1.5 text-[11px] leading-relaxed text-slate-500">
                  {JSON.stringify(selectedEvent, null, 2)}
                </pre>
              </div>
            </div>
          ) : (
            <div className="flex flex-1 flex-col items-center justify-center px-4 text-center">
              <ShieldAlert size={18} className="text-slate-600" />
              <p className="mt-2 text-[11px] text-slate-500">选择一条审计事件查看详情</p>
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
        "flex min-w-[250px] flex-1 basis-[280px] flex-col justify-between rounded-[5px] border px-2 py-1 text-left",
        selected ? "border-blue-400/45 bg-blue-500/[0.09]" : "border-hairline bg-black/15 hover:bg-white/[0.03]",
        node.status === "isolated" && "border-amber-400/25",
      )}
    >
      <div className="flex w-full items-center gap-1.5">
        <NodeGlyph os={node.os} local={node.is_local} focused={node.status === "online"} size="sm" />
        <span className="min-w-0 flex-1 truncate text-[11px] font-medium text-slate-200">{node.name}</span>
        <StatusDot status={node.status} />
        <span className="mono text-[11px] text-slate-600">{node.addr}</span>
        <span
          className="ml-1 flex items-center gap-1"
          onClick={(event) => event.stopPropagation()}
          onKeyDown={(event) => event.stopPropagation()}
        >
          <span className="mono text-[11px] uppercase text-slate-600">sshd</span>
          <Switch
            checked={Boolean(telemetry?.sshd_running ?? node.ssh_enabled)}
            disabled={node.status !== "online"}
            onChange={onSshd}
            label={`${node.name} sshd`}
          />
        </span>
      </div>

      {telemetry ? (
        <div className="mt-1 grid w-full grid-cols-[1fr_1fr_1fr_1fr_auto] gap-1.5">
          <MiniMetric
            icon={<Cpu size={8} />}
            label="CPU"
            value={`${telemetry.cpu_pct.toFixed(0)}%`}
            value2=""
            meter={telemetry.cpu_pct}
            tone={telemetry.cpu_pct > 82 ? "rose" : "blue"}
          />
          <MiniMetric
            icon={<MemoryStick size={8} />}
            label="RAM"
            value={`${pct(telemetry.mem_used_mb, telemetry.mem_total_mb).toFixed(0)}%`}
            value2={formatMb(telemetry.mem_used_mb)}
            meter={pct(telemetry.mem_used_mb, telemetry.mem_total_mb)}
            tone="teal"
          />
          <MiniMetric
            icon={<Gauge size={8} />}
            label="GPU"
            value={`${gpu?.util_pct.toFixed(0) ?? "—"}%`}
            value2={gpu ? formatMb(gpu.mem_used_mb) : "—"}
            meter={gpu?.util_pct ?? 0}
            tone={gpu && gpu.util_pct > 85 ? "rose" : "sky"}
          />
          <MiniMetric
            icon={<HardDrive size={8} />}
            label="Disk"
            value={`${pct(telemetry.disk_used_gb, telemetry.disk_total_gb).toFixed(0)}%`}
            value2={formatGb(telemetry.disk_used_gb)}
            meter={pct(telemetry.disk_used_gb, telemetry.disk_total_gb)}
            tone="amber"
          />
          <div className="flex flex-col items-end justify-center gap-0.5 pl-1">
            <span className="mono flex items-center gap-0.5 text-[11px] text-slate-500">
              <Users size={7} /> {telemetry.active_ssh_sessions}
            </span>
            <span className="mono flex items-center gap-0.5 text-[11px] text-slate-600">
              <Thermometer size={7} /> {gpu?.temp_c != null ? `${gpu.temp_c.toFixed(0)}°` : "—"}
            </span>
          </div>
        </div>
      ) : (
        <div className="mt-1 flex w-full items-center gap-1 text-[11px] text-slate-600">等待 telemetry…</div>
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
        <span className="mono flex items-center gap-0.5 text-[11px] uppercase text-slate-600">
          {icon}
          {label}
        </span>
        <span className="mono text-[11px] text-slate-400">{value}</span>
      </div>
      <Meter value={meter} tone={tone} className="mt-0.5 h-[2px]" />
      <span className="mono block truncate text-[11px] text-slate-600">{value2}</span>
    </div>
  );
}

function DetailField({ label, value }: { label: string; value: string }) {
  return (
    <div className="rounded-[4px] border border-white/[0.06] bg-white/[0.02] px-2 py-1.5">
      <p className="mono text-[11px] uppercase tracking-[0.05em] text-slate-600">{label}</p>
      <p className="mono mt-0.5 truncate text-[11px] text-slate-300">{value}</p>
    </div>
  );
}
