import { useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import {
  Activity,
  Check,
  Cpu,
  Gauge,
  HardDrive,
  Lock,
  MemoryStick,
  MousePointer2,
  Network,
  Search,
  ShieldAlert,
  SquareTerminal,
  Terminal,
  Thermometer,
  Timer,
  Trash2,
  TriangleAlert,
  Unlock,
  Upload,
  Users,
  X,
} from "lucide-react";
import type { AuditEvent, AuditSource, HostTelemetry } from "../types/mesh";
import { api } from "../lib/ipc";
import {
  AUDIT_SOURCE_COLOR,
  AUDIT_SOURCE_LABEL,
  clockTime,
  cn,
  copyText,
  formatDuration,
  formatGb,
  formatMb,
  formatUptime,
  fullTime,
  pct,
  relativeTime,
} from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { NodeGlyph, OsBadge } from "../components/NodeVisuals";
import { Meter, PageHeader, StatusDot, Switch } from "../components/ui";

const SOURCES: AuditSource[] = [
  "pty_terminal",
  "open_ssh",
  "power_shell",
  "file_transfer",
  "kvm",
  "system",
];

const SOURCE_ICON: Record<AuditSource, typeof Terminal> = {
  pty_terminal: Terminal,
  open_ssh: Network,
  power_shell: SquareTerminal,
  file_transfer: Upload,
  kvm: MousePointer2,
  system: Cpu,
};

const SEVERITY_CLASS: Record<AuditEvent["severity"], string> = {
  info: "bg-slate-500",
  warn: "bg-amber-300",
  alert: "bg-rose-400",
};

export function AuditFleetPage() {
  const { snapshot, execute, toast } = useMesh();
  const [nodeFilter, setNodeFilter] = useState("all");
  const [sourceFilter, setSourceFilter] = useState<AuditSource | "all">("all");
  const [search, setSearch] = useState("");
  const [fetched, setFetched] = useState<AuditEvent[]>([]);
  const [selected, setSelected] = useState<AuditEvent | null>(null);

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
        if (!cancelled) console.warn("[meshdesk] get_audit_events failed", error);
      });
    return () => {
      cancelled = true;
    };
  }, [nodeFilter, sourceFilter]);

  useEffect(() => {
    if (!selected) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setSelected(null);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [selected]);

  const merged = useMemo(() => {
    if (!snapshot) return [];
    const map = new Map<string, AuditEvent>();
    for (const event of [...snapshot.audit_events, ...fetched]) map.set(event.id, event);
    return [...map.values()].sort(
      (a, b) => new Date(b.timestamp).getTime() - new Date(a.timestamp).getTime(),
    );
  }, [snapshot?.audit_events, fetched]);

  if (!snapshot) return null;

  const events = merged.filter((event) => {
    if (nodeFilter !== "all" && event.node_id !== nodeFilter) return false;
    if (sourceFilter !== "all" && event.source !== sourceFilter) return false;
    if (search.trim()) {
      const needle = search.trim().toLowerCase();
      const haystack =
        `${event.command_or_summary} ${event.actor} ${event.node_name} ${event.detail ?? ""} ${event.source}`.toLowerCase();
      if (!haystack.includes(needle)) return false;
    }
    return true;
  });

  const sourceCounts = Object.fromEntries(
    SOURCES.map((source) => [source, merged.filter((event) => event.source === source).length]),
  ) as Record<AuditSource, number>;

  const online = snapshot.nodes.filter((node) => node.status === "online").length;
  const telemetries = Object.values(snapshot.telemetry);
  const avgCpu =
    telemetries.length > 0
      ? telemetries.reduce((sum, telemetry) => sum + telemetry.cpu_pct, 0) / telemetries.length
      : 0;
  const totalRam = telemetries.reduce((sum, telemetry) => sum + telemetry.mem_total_mb, 0);
  const sshSessions = telemetries.reduce((sum, telemetry) => sum + telemetry.active_ssh_sessions, 0);
  const runningTasks = Object.values(snapshot.task_statuses).filter((status) => status.running).length;

  const clearAudit = async () => {
    if (!window.confirm("清空全部审计事件？此操作不可撤销。")) return;
    await execute(() => api.clearAuditEvents(), { success: "审计日志已清空" });
    setFetched([]);
    setSelected(null);
  };

  return (
    <div className="page-enter flex flex-col gap-4">
      <PageHeader
        eyebrow="05 · Audit & Fleet"
        title="全局审计 & 设备监控"
        description="实时汇总每个节点的 CPU / 内存 / 磁盘 / GPU / SSH 状态，并将 PTY、OpenSSH、PowerShell、文件传输、KVM 与系统事件汇入统一审计时间线。"
        actions={
          <>
            <span className="badge h-[26px] border-teal-300/20 bg-teal-400/10 px-2.5 text-teal-200">
              <span className="pulse-dot inline-block h-1.5 w-1.5 rounded-full bg-teal-300 text-teal-300" />
              LIVE · mesh:telemetry
            </span>
            <button type="button" className="btn btn-danger" onClick={() => void clearAudit()}>
              <Trash2 size={13} />
              清空审计
            </button>
          </>
        }
      />

      <div className="grid grid-cols-2 gap-3 lg:grid-cols-5">
        <Stat label="Nodes online" value={`${online}/${snapshot.nodes.length}`} hint="fleet" />
        <Stat label="Avg CPU" value={`${avgCpu.toFixed(1)}%`} hint="live jitter" />
        <Stat label="Total RAM" value={formatMb(totalRam)} hint="aggregate" />
        <Stat label="SSH sessions" value={String(sshSessions)} hint="active" />
        <Stat label="Tasks running" value={String(runningTasks)} hint="custom" />
      </div>

      <section className="grid gap-3 lg:grid-cols-2 2xl:grid-cols-3">
        {snapshot.nodes.map((node) => {
          const telemetry = snapshot.telemetry[node.node_id];
          return (
            <FleetCard
              key={node.node_id}
              node={node}
              telemetry={telemetry}
              onSshd={(enable) =>
                void execute(() => api.toggleNodeSshd(node.node_id, enable), {
                  success: `${node.name} sshd ${enable ? "已启用" : "已停止"}`,
                })
              }
              onIsolate={() =>
                void execute(() => api.setNodeIsolation(node.node_id, node.status !== "isolated"), {
                  success: node.status === "isolated" ? `${node.name} 已恢复` : `${node.name} 已隔离`,
                })
              }
            />
          );
        })}
      </section>

      <section className="glass overflow-hidden rounded-2xl">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-white/[0.06] px-4 py-3">
          <div>
            <div className="panel-title mb-1">Unified audit timeline</div>
            <h3 className="text-[13px] font-semibold text-slate-100">实时审计事件</h3>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <div className="relative">
              <Search size={12} className="absolute left-2.5 top-1/2 -translate-y-1/2 text-slate-600" />
              <input
                className="field h-[31px] w-[230px] pl-8 text-[11px]"
                placeholder="搜索命令 / actor / 详情…"
                value={search}
                onChange={(event) => setSearch(event.target.value)}
              />
            </div>
            <select
              className="field h-[31px] w-[168px] text-[11px]"
              value={nodeFilter}
              onChange={(event) => setNodeFilter(event.target.value)}
            >
              <option value="all">全部节点</option>
              {snapshot.nodes.map((node) => (
                <option key={node.node_id} value={node.node_id}>
                  {node.name}
                </option>
              ))}
            </select>
            <span className="badge h-[31px] px-2.5">{events.length} EVENTS</span>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-1.5 border-b border-white/[0.05] px-4 py-2">
          <button
            type="button"
            className={cn("seg-btn", sourceFilter === "all" && "seg-btn-active")}
            onClick={() => setSourceFilter("all")}
          >
            全部来源
            <span className="ml-1 font-mono text-[8px] opacity-60">{merged.length}</span>
          </button>
          {SOURCES.map((source) => {
            const Icon = SOURCE_ICON[source];
            return (
              <button
                key={source}
                type="button"
                className={cn(
                  "seg-btn flex items-center gap-1",
                  sourceFilter === source && "seg-btn-active",
                )}
                onClick={() => setSourceFilter(source)}
              >
                <Icon size={10} />
                {AUDIT_SOURCE_LABEL[source]}
                <span className="font-mono text-[8px] opacity-60">{sourceCounts[source]}</span>
              </button>
            );
          })}
          <span className="ml-auto font-mono text-[8.5px] uppercase tracking-[0.1em] text-slate-600">
            get_audit_events + mesh:audit
          </span>
        </div>

        <div className="max-h-[640px] overflow-y-auto scroll-thin p-3">
          {events.length === 0 ? (
            <div className="flex flex-col items-center justify-center rounded-xl border border-dashed border-white/[0.09] px-4 py-12 text-center">
              <ShieldAlert size={20} className="text-slate-600" />
              <p className="mt-2 text-[12px] text-slate-400">没有匹配的审计事件</p>
              <p className="mt-1 text-[10.5px] text-slate-600">调整节点 / 来源过滤器，或触发一次操作。</p>
            </div>
          ) : (
            <div className="relative">
              <div className="absolute bottom-2 left-[10px] top-2 w-px bg-gradient-to-b from-teal-300/20 via-white/[0.06] to-transparent" />
              <div className="space-y-1.5">
                {events.map((event) => {
                  const Icon = SOURCE_ICON[event.source];
                  return (
                    <button
                      key={event.id}
                      type="button"
                      onClick={() => setSelected(event)}
                      className="group relative flex w-full items-start gap-3 rounded-xl border border-transparent px-2 py-2 text-left transition hover:border-white/[0.07] hover:bg-white/[0.025]"
                    >
                      <span
                        className={cn(
                          "relative z-10 mt-1.5 h-[7px] w-[7px] shrink-0 rounded-full ring-4 ring-[#0a0f19]",
                          SEVERITY_CLASS[event.severity],
                        )}
                      />
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <span className="font-mono text-[9px] tabular-nums text-slate-500">
                            {clockTime(event.timestamp)}
                          </span>
                          <span
                            className={cn(
                              "badge h-[18px] px-1.5 text-[8px]",
                              AUDIT_SOURCE_COLOR[event.source],
                            )}
                          >
                            <Icon size={9} />
                            {AUDIT_SOURCE_LABEL[event.source]}
                          </span>
                          <span className="badge h-[18px] border-white/[0.08] px-1.5 text-[8px] text-slate-400">
                            {event.node_name}
                          </span>
                          <span className="font-mono text-[8px] text-slate-600">{event.actor}</span>
                          {event.exit_code != null ? (
                            <span
                              className={cn(
                                "badge h-[18px] px-1.5 text-[8px]",
                                event.exit_code === 0
                                  ? "border-teal-300/20 bg-teal-400/10 text-teal-200"
                                  : "border-rose-300/20 bg-rose-400/10 text-rose-200",
                              )}
                            >
                              exit {event.exit_code}
                            </span>
                          ) : null}
                          {event.duration_ms != null ? (
                            <span className="font-mono text-[8px] text-slate-600">
                              {formatDuration(event.duration_ms)}
                            </span>
                          ) : null}
                          <span className="ml-auto font-mono text-[8px] text-slate-600 opacity-0 transition group-hover:opacity-100">
                            {relativeTime(event.timestamp)}
                          </span>
                        </div>
                        <p className="mt-1 truncate font-mono text-[10.5px] text-slate-300">
                          {event.command_or_summary}
                        </p>
                        {event.detail ? (
                          <p className="mt-0.5 truncate text-[9.5px] text-slate-600">{event.detail}</p>
                        ) : null}
                      </div>
                    </button>
                  );
                })}
              </div>
            </div>
          )}
        </div>
      </section>

      {selected
        ? createPortal(
            <>
              <div className="overlay" onMouseDown={() => setSelected(null)} />
              <aside className="drawer fixed right-0 top-0 z-[95] flex h-full w-[min(94vw,480px)] flex-col border-l border-white/[0.1] bg-[#0a101b]/98 shadow-2xl backdrop-blur-2xl">
                <div className="flex items-start gap-3 border-b border-white/[0.07] px-5 py-4">
                  <div className="flex h-9 w-9 items-center justify-center rounded-xl border border-white/[0.09] bg-white/[0.03] text-slate-300">
                    {(() => {
                      const Icon = SOURCE_ICON[selected.source];
                      return <Icon size={16} />;
                    })()}
                  </div>
                  <div className="min-w-0 flex-1">
                    <div className="panel-title mb-1">Audit detail</div>
                    <h2 className="text-[14px] font-semibold text-slate-100">
                      {AUDIT_SOURCE_LABEL[selected.source]} · {selected.node_name}
                    </h2>
                    <p className="mt-1 font-mono text-[8.5px] text-slate-600">{selected.id}</p>
                  </div>
                  <button type="button" className="btn btn-ghost btn-icon" onClick={() => setSelected(null)}>
                    <X size={15} />
                  </button>
                </div>

                <div className="flex-1 space-y-4 overflow-y-auto scroll-thin px-5 py-4">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span
                      className={cn(
                        "badge h-[20px] px-2 text-[8.5px]",
                        AUDIT_SOURCE_COLOR[selected.source],
                      )}
                    >
                      {AUDIT_SOURCE_LABEL[selected.source]}
                    </span>
                    <span
                      className={cn(
                        "badge h-[20px] px-2 text-[8.5px]",
                        selected.severity === "alert"
                          ? "border-rose-300/25 bg-rose-400/10 text-rose-200"
                          : selected.severity === "warn"
                            ? "border-amber-300/25 bg-amber-400/10 text-amber-200"
                            : "border-slate-400/20 bg-slate-400/[0.08] text-slate-300",
                      )}
                    >
                      {selected.severity.toUpperCase()}
                    </span>
                    <span className="badge h-[20px] px-2 text-[8.5px] text-slate-400">
                      {selected.node_name}
                    </span>
                    <span className="font-mono text-[8.5px] text-slate-600">{selected.actor}</span>
                  </div>

                  <div>
                    <div className="panel-title mb-1.5">Command / summary</div>
                    <pre className="overflow-x-auto whitespace-pre-wrap break-words rounded-xl border border-white/[0.07] bg-black/30 px-3 py-2.5 font-mono text-[10.5px] leading-relaxed text-slate-200">
                      {selected.command_or_summary}
                    </pre>
                  </div>

                  {selected.detail ? (
                    <div>
                      <div className="panel-title mb-1.5">Detail</div>
                      <p className="rounded-xl border border-white/[0.06] bg-white/[0.02] px-3 py-2.5 text-[10.5px] leading-relaxed text-slate-400">
                        {selected.detail}
                      </p>
                    </div>
                  ) : null}

                  <div className="grid grid-cols-2 gap-2">
                    <DetailField label="Timestamp" value={fullTime(selected.timestamp)} />
                    <DetailField label="Relative" value={relativeTime(selected.timestamp)} />
                    <DetailField
                      label="Exit code"
                      value={selected.exit_code == null ? "—" : String(selected.exit_code)}
                      tone={
                        selected.exit_code == null
                          ? "muted"
                          : selected.exit_code === 0
                            ? "teal"
                            : "rose"
                      }
                    />
                    <DetailField label="Duration" value={formatDuration(selected.duration_ms)} />
                    <DetailField label="Node ID" value={selected.node_id} mono />
                    <DetailField label="Source" value={selected.source} mono />
                  </div>

                  <div>
                    <div className="flex items-center justify-between">
                      <div className="panel-title">Raw event</div>
                      <button
                        type="button"
                        className="btn btn-ghost btn-xs"
                        onClick={async () => {
                          const ok = await copyText(JSON.stringify(selected, null, 2));
                          toast(ok ? "事件 JSON 已复制" : "复制失败", ok ? "success" : "error");
                        }}
                      >
                        <Check size={10} />
                        复制 JSON
                      </button>
                    </div>
                    <pre className="mt-1.5 max-h-[220px] overflow-auto scroll-thin rounded-xl border border-white/[0.06] bg-[#050910] px-3 py-2.5 font-mono text-[9px] leading-relaxed text-slate-500">
                      {JSON.stringify(selected, null, 2)}
                    </pre>
                  </div>
                </div>
              </aside>
            </>,
            document.body,
          )
        : null}
    </div>
  );
}

function FleetCard({
  node,
  telemetry,
  onSshd,
  onIsolate,
}: {
  node: {
    node_id: string;
    name: string;
    os: "mac_os" | "windows" | "linux";
    status: "online" | "offline" | "pairing" | "isolated";
    is_local: boolean;
    ssh_enabled: boolean;
    addr: string;
  };
  telemetry: HostTelemetry | undefined;
  onSshd: (enable: boolean) => void;
  onIsolate: () => void;
}) {
  return (
    <div
      className={cn(
        "glass overflow-hidden rounded-2xl",
        node.status === "isolated" && "border-amber-300/20",
      )}
    >
      <div className="flex items-center gap-2.5 border-b border-white/[0.06] px-3.5 py-3">
        <NodeGlyph os={node.os} local={node.is_local} focused={node.status === "online"} />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            <p className="truncate text-[12px] font-semibold text-slate-100">{node.name}</p>
            {node.is_local ? (
              <span className="badge h-[16px] border-teal-300/20 bg-teal-400/10 px-1.5 text-[7.5px] text-teal-200">
                LOCAL
              </span>
            ) : null}
          </div>
          <div className="mt-0.5 flex items-center gap-1.5">
            <StatusDot status={node.status} />
            <span className="font-mono text-[8px] uppercase tracking-[0.1em] text-slate-500">
              {node.status} · {node.addr}
            </span>
          </div>
        </div>
        <OsBadge os={node.os} />
      </div>

      {telemetry ? (
        <div className="space-y-2.5 p-3.5">
          <div>
            <div className="flex items-center justify-between">
              <span className="flex items-center gap-1 font-mono text-[8.5px] uppercase tracking-[0.1em] text-slate-500">
                <Cpu size={9} /> CPU
              </span>
              <span className="font-mono text-[9.5px] text-slate-300">{telemetry.cpu_pct.toFixed(1)}%</span>
            </div>
            <Meter
              value={telemetry.cpu_pct}
              tone={telemetry.cpu_pct > 82 ? "rose" : telemetry.cpu_pct > 60 ? "amber" : "teal"}
              className="mt-1"
            />
          </div>
          <div>
            <div className="flex items-center justify-between">
              <span className="flex items-center gap-1 font-mono text-[8.5px] uppercase tracking-[0.1em] text-slate-500">
                <MemoryStick size={9} /> RAM
              </span>
              <span className="font-mono text-[9.5px] text-slate-300">
                {formatMb(telemetry.mem_used_mb)} / {formatMb(telemetry.mem_total_mb)}
              </span>
            </div>
            <Meter value={pct(telemetry.mem_used_mb, telemetry.mem_total_mb)} tone="indigo" className="mt-1" />
          </div>
          <div>
            <div className="flex items-center justify-between">
              <span className="flex items-center gap-1 font-mono text-[8.5px] uppercase tracking-[0.1em] text-slate-500">
                <HardDrive size={9} /> Disk
              </span>
              <span className="font-mono text-[9.5px] text-slate-300">
                {formatGb(telemetry.disk_used_gb)} / {formatGb(telemetry.disk_total_gb)}
              </span>
            </div>
            <Meter value={pct(telemetry.disk_used_gb, telemetry.disk_total_gb)} tone="amber" className="mt-1" />
          </div>

          <div className="rounded-lg border border-white/[0.06] bg-black/20 p-2">
            <div className="mb-1.5 flex items-center justify-between">
              <span className="flex items-center gap-1 font-mono text-[8px] uppercase tracking-[0.1em] text-slate-500">
                <Gauge size={9} /> GPU
              </span>
              <span className="font-mono text-[8px] text-slate-600">
                {telemetry.gpus.length} device(s)
              </span>
            </div>
            {telemetry.gpus.length === 0 ? (
              <p className="py-1 font-mono text-[8.5px] text-slate-600">no GPU reported</p>
            ) : (
              <div className="space-y-2">
                {telemetry.gpus.map((gpu) => (
                  <div key={gpu.name}>
                    <div className="flex items-center justify-between gap-2">
                      <span className="truncate text-[9px] text-slate-400">{gpu.name}</span>
                      <span className="shrink-0 font-mono text-[8.5px] text-slate-300">
                        {gpu.util_pct.toFixed(0)}%
                      </span>
                    </div>
                    <Meter
                      value={gpu.util_pct}
                      tone={gpu.util_pct > 85 ? "rose" : "sky"}
                      className="mt-1 h-[3px]"
                    />
                    <div className="mt-0.5 flex items-center justify-between font-mono text-[7.5px] text-slate-600">
                      <span>
                        VRAM {formatMb(gpu.mem_used_mb)} / {formatMb(gpu.mem_total_mb)}
                      </span>
                      {gpu.temp_c != null ? (
                        <span
                          className={cn(
                            "flex items-center gap-0.5",
                            gpu.temp_c > 80 ? "text-rose-300" : "text-slate-500",
                          )}
                        >
                          <Thermometer size={7} />
                          {gpu.temp_c.toFixed(0)}°C
                        </span>
                      ) : null}
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>

          <div className="flex items-center justify-between border-t border-white/[0.05] pt-2">
            <div className="flex items-center gap-1.5">
              <Users size={10} className="text-slate-500" />
              <span className="font-mono text-[8.5px] text-slate-400">
                {telemetry.active_ssh_sessions} ssh
              </span>
              <span className="text-slate-700">·</span>
              <span className="flex items-center gap-1 font-mono text-[8.5px] text-slate-500">
                <Timer size={9} />
                {formatUptime(telemetry.uptime_sec)}
              </span>
            </div>
            <div className="flex items-center gap-1.5">
              <span className="font-mono text-[8px] uppercase tracking-[0.1em] text-slate-600">sshd</span>
              <Switch
                checked={Boolean(telemetry.sshd_running ?? node.ssh_enabled)}
                disabled={node.status !== "online"}
                onChange={onSshd}
                label={`${node.name} sshd`}
              />
            </div>
          </div>
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              className={cn("btn btn-xs flex-1", node.status === "isolated" && "text-amber-200")}
              disabled={node.is_local}
              onClick={onIsolate}
            >
              {node.status === "isolated" ? <Unlock size={9} /> : <Lock size={9} />}
              {node.status === "isolated" ? "恢复入网" : "隔离节点"}
            </button>
            <span className="font-mono text-[7.5px] text-slate-600">
              {clockTime(telemetry.updated_at)}
            </span>
          </div>
        </div>
      ) : (
        <div className="flex items-center gap-2 px-3.5 py-8 text-[10.5px] text-slate-500">
          <Activity size={14} />
          等待 telemetry…
        </div>
      )}
    </div>
  );
}

function Stat({ label, value, hint }: { label: string; value: string; hint: string }) {
  return (
    <div className="glass rounded-xl px-3.5 py-3">
      <p className="panel-title">{label}</p>
      <p className="mt-1.5 truncate text-[15px] font-semibold tracking-tight text-slate-100">{value}</p>
      <p className="mt-0.5 font-mono text-[8.5px] uppercase tracking-[0.1em] text-slate-600">{hint}</p>
    </div>
  );
}

function DetailField({
  label,
  value,
  mono = false,
  tone = "muted",
}: {
  label: string;
  value: string;
  mono?: boolean;
  tone?: "muted" | "teal" | "rose";
}) {
  return (
    <div className="rounded-lg border border-white/[0.06] bg-white/[0.02] px-2.5 py-2">
      <p className="font-mono text-[7.5px] uppercase tracking-[0.12em] text-slate-600">{label}</p>
      <p
        className={cn(
          "mt-0.5 truncate text-[10.5px]",
          mono && "font-mono",
          tone === "teal" ? "text-teal-200" : tone === "rose" ? "text-rose-200" : "text-slate-300",
        )}
      >
        {value}
      </p>
    </div>
  );
}
