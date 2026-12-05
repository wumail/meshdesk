import { useCallback, useEffect, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import {
  ArrowRight,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  FolderOpen,
  Loader2,
  PanelRightClose,
  PanelRightOpen,
  Pencil,
  Play,
  Plus,
  Radio,
  Square,
  SquareTerminal,
  Trash2,
  X,
} from "lucide-react";
import type {
  CustomTaskSpec,
  CustomTaskStatus,
  NodeId,
  PtyExitPayload,
  PtyOutputPayload,
  PtySessionInfo,
} from "../types/mesh";
import type { DesktopPageProps } from "../lib/views";
import { api } from "../lib/ipc";
import { base64ToBytes, cn, osLabel, textToBase64, uid } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { NodeGlyph } from "../components/NodeVisuals";
import { EmptyState, Modal, Switch } from "../components/ui";

export function TerminalTasksPage({ terminalRequest }: DesktopPageProps) {
  const { snapshot, execute, toast, selectedNodeId } = useMesh();
  const [activeId, setActiveId] = useState<string | null>(null);
  const [broadcast, setBroadcast] = useState(false);
  const [broadcastTargets, setBroadcastTargets] = useState<string[]>([]);
  const [newMenuOpen, setNewMenuOpen] = useState(false);
  const [openingNode, setOpeningNode] = useState<string | null>(null);
  const [drawerCollapsed, setDrawerCollapsed] = useState(false);
  const [expandedTasks, setExpandedTasks] = useState<Set<string>>(new Set());
  const [taskModal, setTaskModal] = useState<{ open: boolean; task: CustomTaskSpec | null }>({
    open: false,
    task: null,
  });
  const lastRequest = useRef(0);

  const sessions = snapshot?.pty_sessions ?? [];
  const sessionKey = sessions.map((session) => `${session.session_id}:${session.alive}`).join("|");

  useEffect(() => {
    if (sessions.length === 0) {
      setActiveId(null);
      return;
    }
    if (!sessions.some((session) => session.session_id === activeId)) {
      setActiveId(sessions[0]?.session_id ?? null);
    }
  }, [sessionKey]);

  useEffect(() => {
    if (!broadcast) return;
    const aliveIds = sessions.filter((session) => session.alive).map((session) => session.session_id);
    setBroadcastTargets((prev) => {
      const kept = prev.filter((id) => aliveIds.includes(id));
      const added = aliveIds.filter((id) => !prev.includes(id));
      return [...kept, ...added];
    });
  }, [broadcast, sessionKey]);

  useEffect(() => {
    if (!selectedNodeId) return;
    const match = sessions.find(
      (session) => session.node_id === selectedNodeId && session.alive,
    );
    if (match) setActiveId(match.session_id);
  }, [selectedNodeId, sessionKey]);

  const handleData = useCallback(
    (sessionId: string, data: string) => {
      const payload = textToBase64(data);
      const targets =
        broadcast && broadcastTargets.length > 0
          ? broadcastTargets.includes(sessionId)
            ? broadcastTargets
            : [sessionId]
          : [sessionId];
      for (const target of targets) {
        void api.ptyWrite(target, payload).catch((error) => {
          toast(`PTY 写入失败：${String(error)}`, "error");
        });
      }
    },
    [broadcast, broadcastTargets, toast],
  );

  const openPtyForNode = useCallback(
    async (nodeId: string) => {
      if (!snapshot) return;
      const node = snapshot.nodes.find((item) => item.node_id === nodeId);
      if (!node || node.status !== "online") {
        toast("目标节点当前不在线", "error");
        return;
      }
      setOpeningNode(nodeId);
      setNewMenuOpen(false);
      const info = await execute(() => api.ptyOpen(nodeId, null, 100, 30), {
        success: `已在 ${node.name} 打开终端`,
      });
      setOpeningNode(null);
      if (info) setActiveId(info.session_id);
    },
    [execute, snapshot, toast],
  );

  useEffect(() => {
    if (!terminalRequest) return;
    if (terminalRequest.nonce === lastRequest.current) return;
    lastRequest.current = terminalRequest.nonce;
    void openPtyForNode(terminalRequest.nodeId);
  }, [terminalRequest?.nonce]);

  if (!snapshot) return null;

  const nodes = snapshot.nodes;
  const onlineNodes = nodes.filter((node) => node.status === "online");
  const selectedNode = nodes.find((node) => node.node_id === selectedNodeId);
  const orderedOnlineNodes =
    selectedNode && onlineNodes.some((node) => node.node_id === selectedNode.node_id)
      ? [selectedNode, ...onlineNodes.filter((node) => node.node_id !== selectedNode.node_id)]
      : onlineNodes;
  const activeSession = sessions.find((session) => session.session_id === activeId) ?? null;
  const broadcastable = sessions.filter((session) => session.alive);
  const runningTasks = snapshot.custom_tasks.filter((task) => snapshot.task_statuses[task.id]?.running).length;

  const closeSession = async (sessionId: string) => {
    await execute(() => api.ptyClose(sessionId), { silent: true });
    if (activeId === sessionId) setActiveId(null);
  };

  const toggleTaskExpanded = (taskId: string) => {
    setExpandedTasks((prev) => {
      const next = new Set(prev);
      if (next.has(taskId)) next.delete(taskId);
      else next.add(taskId);
      return next;
    });
  };

  return (
    <div className="flex h-full min-h-0 w-full overflow-hidden">
      {/* Main Terminal Area */}
      <section className="flex min-w-0 flex-1 flex-col">
        {/* IDE Tab Bar */}
        <div className="flex h-[38px] shrink-0 items-end gap-2 border-b border-hairline bg-sidebar px-2.5 pt-1.5">
          <div className="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto scroll-thin">
            {sessions.length === 0 ? (
              <span className="mono pb-1.5 pl-1 text-[11px] uppercase tracking-[0.06em] text-[#727a8a]">
                PTY IDLE
              </span>
            ) : (
              sessions.map((session) => {
                const node = nodes.find((candidate) => candidate.node_id === session.node_id);
                const isActive = session.session_id === activeId;
                return (
                  <div
                    key={session.session_id}
                    role="tab"
                    aria-selected={isActive}
                    tabIndex={0}
                    onClick={() => setActiveId(session.session_id)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") setActiveId(session.session_id);
                    }}
                    className={cn(
                      "group relative flex h-[31px] max-w-[230px] shrink-0 items-center gap-2 rounded-t-lg border border-b-0 px-2.5 transition",
                      isActive
                        ? "border-white/10 bg-[#0b0d11] text-white"
                        : "border-transparent bg-transparent text-[#8f97a6] hover:bg-white/[0.04] hover:text-slate-200",
                    )}
                  >
                    {isActive ? (
                      <span className="absolute inset-x-2.5 top-0 h-[2px] rounded-b bg-blue-500" />
                    ) : null}
                    <NodeGlyph os={node?.os ?? "linux"} size="sm" status={session.alive ? "online" : "offline"} />
                    <span className="min-w-0 flex-1 truncate text-[12px] font-medium">
                      {session.title}
                    </span>
                    <button
                      type="button"
                      className="rounded p-0.5 text-[#7d8696] opacity-60 hover:bg-white/10 hover:text-white group-hover:opacity-100"
                      onClick={(event) => {
                        event.stopPropagation();
                        void closeSession(session.session_id);
                      }}
                      aria-label="关闭终端"
                    >
                      <X size={12} />
                    </button>
                  </div>
                );
              })
            )}
          </div>

          {/* Right Tab Controls */}
          <div className="flex shrink-0 items-center gap-2.5 pb-1.5">
            <div className="relative">
              <button
                type="button"
                className="native-btn native-btn-sm"
                onClick={() => setNewMenuOpen((prev) => !prev)}
              >
                <Plus size={12} className="text-blue-400" />
                <span>新建终端</span>
                <ChevronDown size={11} />
              </button>
              {newMenuOpen ? (
                <div className="floating-pill absolute right-0 top-[32px] z-30 w-[236px] overflow-hidden p-1.5">
                  {onlineNodes.length === 0 ? (
                    <p className="px-2.5 py-2 text-[12px] text-[#7d8696]">没有在线节点</p>
                  ) : (
                    orderedOnlineNodes.map((node) => (
                      <button
                        key={node.node_id}
                        type="button"
                        className="flex w-full items-center gap-2.5 rounded-md px-2.5 py-2 text-left transition hover:bg-white/[0.06]"
                        onClick={() => void openPtyForNode(node.node_id)}
                      >
                        <NodeGlyph os={node.os} size="sm" status={node.status} />
                        <span className="min-w-0 flex-1 truncate text-[12px] font-medium text-slate-200">
                          {node.name}
                        </span>
                        <span className="mono text-[10.5px] text-[#7d8696]">{osLabel(node.os)}</span>
                        {openingNode === node.node_id ? (
                          <Loader2 size={12} className="spin text-blue-400" />
                        ) : null}
                      </button>
                    ))
                  )}
                </div>
              ) : null}
            </div>

            <span className="h-4 w-px bg-white/10" />

            <div className="flex items-center gap-1.5">
              <Radio size={12} className={broadcast ? "text-blue-400" : "text-[#727a8a]"} />
              <span className="text-[11.5px] text-[#a3aab8]">广播</span>
              <Switch
                checked={broadcast}
                disabled={broadcastable.length === 0}
                onChange={(next) => {
                  setBroadcast(next);
                  if (next) setBroadcastTargets(broadcastable.map((session) => session.session_id));
                }}
                label="广播输入"
              />
            </div>

            {activeSession ? (
              <span className="native-badge hidden sm:inline-flex">
                {activeSession.cols}×{activeSession.rows} · {activeSession.shell}
              </span>
            ) : null}
          </div>
        </div>

        {/* Broadcast target bar */}
        {broadcast ? (
          <div className="flex h-[32px] shrink-0 items-center gap-1.5 overflow-x-auto scroll-thin border-b border-hairline bg-[#11141a] px-3">
            <span className="panel-label mr-1">同步键入到</span>
            {broadcastable.map((session) => {
              const selected = broadcastTargets.includes(session.session_id);
              return (
                <button
                  key={session.session_id}
                  type="button"
                  onClick={() =>
                    setBroadcastTargets((prev) =>
                      prev.includes(session.session_id)
                        ? prev.filter((id) => id !== session.session_id)
                        : [...prev, session.session_id],
                    )
                  }
                  className={cn(
                    "rounded-md border px-2 py-0.5 font-mono text-[11px] transition",
                    selected
                      ? "border-blue-400/45 bg-blue-500/20 text-blue-100"
                      : "border-white/10 bg-[#0d0f13] text-[#7d8696] hover:text-slate-200",
                  )}
                >
                  {session.title}
                </button>
              );
            })}
          </div>
        ) : null}

        {/* Terminal Viewport or One-Click Launch Grid */}
        <div className="terminal-shell relative min-h-0 flex-1">
          {sessions.length === 0 ? (
            <div className="flex h-full flex-col items-center justify-center p-6">
              <div className="mb-3 flex h-11 w-11 items-center justify-center rounded-xl border border-white/10 bg-[#171b23] text-blue-400">
                <SquareTerminal size={22} />
              </div>
              <h3 className="text-[14px] font-semibold text-slate-200">打开任意设备的远程交互终端</h3>
              <p className="mt-1 text-[12px] text-[#7d8696]">
                点击下方在线节点立即连接 PTY，或打开多标签开启广播同步输入。
              </p>

              <div className="mt-5 grid w-full max-w-[540px] gap-2 sm:grid-cols-2">
                {orderedOnlineNodes.map((node) => (
                  <button
                    key={node.node_id}
                    type="button"
                    onClick={() => void openPtyForNode(node.node_id)}
                    className="group flex items-center gap-3 rounded-xl border border-white/[0.08] bg-[#141820] px-3.5 py-3 text-left transition hover:border-blue-400/40 hover:bg-[#191f2a]"
                  >
                    <NodeGlyph os={node.os} size="md" status={node.status} />
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-[12.5px] font-medium text-slate-100">{node.name}</p>
                      <p className="mono text-[11px] text-[#7d8696]">
                        {node.addr} · {osLabel(node.os)}
                      </p>
                    </div>
                    {openingNode === node.node_id ? (
                      <Loader2 size={14} className="spin text-blue-400" />
                    ) : (
                      <ArrowRight
                        size={14}
                        className="text-[#727a8a] transition group-hover:translate-x-0.5 group-hover:text-blue-300"
                      />
                    )}
                  </button>
                ))}
              </div>
            </div>
          ) : (
            sessions.map((session) => (
              <TerminalPane
                key={session.session_id}
                session={session}
                active={session.session_id === activeId}
                onData={handleData}
              />
            ))
          )}
        </div>
      </section>

      {/* Right Generic Custom Tasks Drawer */}
      <aside
        className={cn(
          "flex shrink-0 flex-col border-l border-hairline bg-sidebar transition-all duration-150",
          drawerCollapsed ? "w-[42px]" : "w-[292px]",
        )}
      >
        {drawerCollapsed ? (
          <div className="flex h-full flex-col items-center gap-2.5 py-2.5">
            <button
              type="button"
              className="icon-btn"
              onClick={() => setDrawerCollapsed(false)}
              title="展开任务面板"
            >
              <PanelRightOpen size={15} />
            </button>
            <span className="native-badge px-1.5">{runningTasks}</span>
            <button
              type="button"
              className="icon-btn"
              onClick={() => setTaskModal({ open: true, task: null })}
              title="新建通用任务"
            >
              <Plus size={14} />
            </button>
          </div>
        ) : (
          <>
            <div className="pane-head">
              <div className="flex items-center gap-2">
                <span className="text-[12.5px] font-semibold text-slate-200">通用任务</span>
                {runningTasks > 0 ? (
                  <span className="native-badge border-emerald-500/30 bg-emerald-500/12 text-emerald-300">
                    {runningTasks} 运行中
                  </span>
                ) : null}
              </div>
              <div className="flex items-center gap-1">
                <button
                  type="button"
                  className="native-btn native-btn-xs"
                  onClick={() => setTaskModal({ open: true, task: null })}
                >
                  <Plus size={11} />
                  <span>新建</span>
                </button>
                <button
                  type="button"
                  className="icon-btn"
                  onClick={() => setDrawerCollapsed(true)}
                  title="折叠面板"
                >
                  <PanelRightClose size={14} />
                </button>
              </div>
            </div>

            <div className="min-h-0 flex-1 space-y-2 overflow-y-auto scroll-thin p-2.5">
              {snapshot.custom_tasks.length === 0 ? (
                <EmptyState
                  icon={<Play size={17} />}
                  title="尚未配置自定义任务"
                  description="可自由指定节点、工作目录、任意启动命令与监听端口。"
                  compact
                  action={
                    <button
                      type="button"
                      className="native-btn native-btn-sm native-btn-primary"
                      onClick={() => setTaskModal({ open: true, task: null })}
                    >
                      <Plus size={12} />
                      <span>配置第一个任务</span>
                    </button>
                  }
                />
              ) : (
                snapshot.custom_tasks.map((task) => {
                  const node = nodes.find((candidate) => candidate.node_id === task.node_id);
                  const status: CustomTaskStatus = snapshot.task_statuses[task.id] ?? {
                    task_id: task.id,
                    running: false,
                    pid: null,
                    port_open: null,
                    last_exit_code: null,
                    recent_output: "",
                  };
                  const expanded = expandedTasks.has(task.id);
                  return (
                    <article
                      key={task.id}
                      className={cn(
                        "rounded-lg border transition",
                        status.running
                          ? "border-emerald-500/30 bg-emerald-500/[0.06]"
                          : "border-white/[0.075] bg-[#171b23]",
                      )}
                    >
                      <div className="flex items-center gap-2 px-2.5 py-2">
                        <span
                          className={cn(
                            "flex h-6 w-6 shrink-0 items-center justify-center rounded-md border",
                            status.running
                              ? "border-emerald-500/30 bg-emerald-500/15 text-emerald-300"
                              : "border-white/10 bg-[#0d0f13] text-[#727a8a]",
                          )}
                        >
                          {status.running ? (
                            <Loader2 size={12} className="spin" />
                          ) : (
                            <Square size={10} />
                          )}
                        </span>

                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5">
                            <span className="truncate text-[12px] font-semibold text-slate-100">
                              {task.name}
                            </span>
                          </div>
                          <div className="mono mt-0.5 flex items-center gap-1.5 text-[10.5px] text-[#7d8696]">
                            <span className="truncate">{node?.name ?? task.node_id}</span>
                            {status.pid != null ? <span>pid {status.pid}</span> : null}
                            {task.watch_port ? (
                              <span
                                className={
                                  status.port_open
                                    ? "font-medium text-emerald-300"
                                    : "text-[#7d8696]"
                                }
                              >
                                :{task.watch_port}
                              </span>
                            ) : null}
                          </div>
                        </div>

                        <div className="flex shrink-0 items-center gap-0.5">
                          {status.running ? (
                            <button
                              type="button"
                              className="icon-btn h-6 w-6 hover:text-red-300"
                              onClick={() =>
                                void execute(() => api.stopCustomTask(task.id), {
                                  success: `任务已停止：${task.name}`,
                                })
                              }
                              title="停止任务"
                            >
                              <Square size={11} />
                            </button>
                          ) : (
                            <button
                              type="button"
                              className="icon-btn h-6 w-6 hover:text-emerald-300"
                              onClick={() =>
                                void execute(() => api.runCustomTask(task.id), {
                                  success: `任务已启动：${task.name}`,
                                })
                              }
                              title="运行任务"
                            >
                              <Play size={12} />
                            </button>
                          )}
                          <button
                            type="button"
                            className="icon-btn h-6 w-6"
                            onClick={() => toggleTaskExpanded(task.id)}
                            title={expanded ? "收起详情" : "查看输出"}
                          >
                            {expanded ? <ChevronUp size={13} /> : <ChevronRight size={13} />}
                          </button>
                        </div>
                      </div>

                      {expanded ? (
                        <div className="space-y-2 border-t border-white/[0.06] bg-[#101319] px-2.5 py-2">
                          <div className="mono flex items-center gap-1.5 text-[11px] text-[#8f97a6]">
                            <FolderOpen size={11} className="shrink-0 text-[#727a8a]" />
                            <span className="truncate">{task.cwd}</span>
                          </div>
                          <pre className="whitespace-pre-wrap break-words rounded-md border border-white/[0.06] bg-[#0b0d11] px-2 py-1.5 font-mono text-[11px] leading-relaxed text-slate-300">
                            $ {task.command}
                          </pre>
                          <div className="flex items-center justify-between">
                            <span className="mono text-[10.5px] text-[#7d8696]">
                              exit {status.last_exit_code ?? "—"}
                            </span>
                            <div className="flex items-center gap-1">
                              <button
                                type="button"
                                className="icon-btn h-6 w-6"
                                onClick={() => setTaskModal({ open: true, task })}
                                title="编辑任务"
                              >
                                <Pencil size={11} />
                              </button>
                              <button
                                type="button"
                                className="icon-btn h-6 w-6 hover:text-red-300"
                                onClick={() => {
                                  if (!window.confirm(`删除任务「${task.name}」？`)) return;
                                  void execute(() => api.deleteCustomTask(task.id), {
                                    success: `已删除任务 ${task.name}`,
                                  });
                                }}
                                title="删除任务"
                              >
                                <Trash2 size={11} />
                              </button>
                            </div>
                          </div>
                          <pre className="max-h-[140px] overflow-y-auto scroll-thin whitespace-pre-wrap break-words rounded-md border border-white/[0.06] bg-[#0b0d11] px-2 py-1.5 font-mono text-[11px] leading-relaxed text-[#a3aab8]">
                            {status.recent_output || "[meshdesk] 等待日志输出…"}
                          </pre>
                        </div>
                      ) : null}
                    </article>
                  );
                })
              )}
            </div>

            <div className="mono flex h-7 shrink-0 items-center justify-between border-t border-hairline bg-[#11141a] px-3 text-[11px] text-[#7d8696]">
              <span>{snapshot.custom_tasks.length} 个任务</span>
              <span>{runningTasks} 运行中</span>
            </div>
          </>
        )}
      </aside>

      {taskModal.open ? (
        <TaskModal
          initial={taskModal.task}
          nodes={nodes}
          defaultNodeId={selectedNodeId ?? onlineNodes[0]?.node_id ?? nodes[0]?.node_id ?? ""}
          onClose={() => setTaskModal({ open: false, task: null })}
          onSave={async (spec) => {
            const saved = await execute(() => api.saveCustomTask(spec), {
              success: `任务已保存：${spec.name}`,
            });
            if (saved) setTaskModal({ open: false, task: null });
          }}
        />
      ) : null}
    </div>
  );
}

// ---------------------------------------------------------------------------
// xterm pane
// ---------------------------------------------------------------------------

function TerminalPane({
  session,
  active,
  onData,
}: {
  session: PtySessionInfo;
  active: boolean;
  onData: (sessionId: string, data: string) => void;
}) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const termRef = useRef<Terminal | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const onDataRef = useRef(onData);
  const exitWritten = useRef(false);

  useEffect(() => {
    onDataRef.current = onData;
  }, [onData]);

  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    const term = new Terminal({
      fontFamily: '"SF Mono", "JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, monospace',
      fontSize: 12.5,
      lineHeight: 1.38,
      cursorBlink: true,
      cursorStyle: "bar",
      scrollback: 10_000,
      allowProposedApi: true,
      convertEol: false,
      macOptionIsMeta: true,
      theme: {
        background: "#0b0d11",
        foreground: "#e4e8f0",
        cursor: "#60a5fa",
        cursorAccent: "#0b0d11",
        selectionBackground: "rgba(59, 130, 246, 0.34)",
        black: "#111318",
        red: "#ef4444",
        green: "#10b981",
        yellow: "#f59e0b",
        blue: "#3b82f6",
        magenta: "#a855f7",
        cyan: "#06b6d4",
        white: "#e5e7ec",
        brightBlack: "#727a8a",
        brightRed: "#f87171",
        brightGreen: "#34d399",
        brightYellow: "#fbbf24",
        brightBlue: "#60a5fa",
        brightMagenta: "#c084fc",
        brightCyan: "#22d3ee",
        brightWhite: "#f8fafc",
      },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(container);
    termRef.current = term;
    fitRef.current = fit;

    const dataDisposable = term.onData((data) => onDataRef.current(session.session_id, data));
    const resizeDisposable = term.onResize(({ cols, rows }) => {
      void api.ptyResize(session.session_id, cols, rows).catch(() => {});
    });

    const raf = window.requestAnimationFrame(() => {
      try {
        fit.fit();
      } catch {
        /* noop */
      }
    });

    const observer = new ResizeObserver(() => {
      window.requestAnimationFrame(() => {
        try {
          fit.fit();
        } catch {
          /* noop */
        }
      });
    });
    observer.observe(container);

    let disposed = false;
    const unsubs: Array<() => void> = [];
    void api
      .onEvent<PtyOutputPayload>("mesh:pty-output", (payload) => {
        if (payload.session_id !== session.session_id) return;
        term.write(base64ToBytes(payload.data_base64));
      })
      .then((unlisten) => {
        if (disposed) unlisten();
        else unsubs.push(unlisten);
      });
    void api
      .onEvent<PtyExitPayload>("mesh:pty-exit", (payload) => {
        if (payload.session_id !== session.session_id || exitWritten.current) return;
        exitWritten.current = true;
        term.write(
          `\r\n\x1b[38;5;244m[meshdesk] process exited with code ${payload.exit_code ?? "—"}\x1b[0m\r\n`,
        );
      })
      .then((unlisten) => {
        if (disposed) unlisten();
        else unsubs.push(unlisten);
      });

    return () => {
      disposed = true;
      window.cancelAnimationFrame(raf);
      observer.disconnect();
      dataDisposable.dispose();
      resizeDisposable.dispose();
      for (const unlisten of unsubs) unlisten();
      term.dispose();
      termRef.current = null;
      fitRef.current = null;
    };
  }, [session.session_id]);

  useEffect(() => {
    if (!active) return;
    const frame = window.requestAnimationFrame(() => {
      try {
        fitRef.current?.fit();
        termRef.current?.focus();
      } catch {
        /* noop */
      }
    });
    return () => window.cancelAnimationFrame(frame);
  }, [active]);

  useEffect(() => {
    if (session.alive || exitWritten.current) return;
    exitWritten.current = true;
    termRef.current?.write("\r\n\x1b[38;5;244m[meshdesk] session closed\x1b[0m\r\n");
  }, [session.alive]);

  return (
    <div className={cn("absolute inset-0", active ? "visible z-10" : "invisible pointer-events-none z-0")}>
      <div ref={containerRef} className="terminal-host" />
    </div>
  );
}

// ---------------------------------------------------------------------------
// Task editor
// ---------------------------------------------------------------------------

function TaskModal({
  initial,
  nodes,
  defaultNodeId,
  onClose,
  onSave,
}: {
  initial: CustomTaskSpec | null;
  nodes: Array<{ node_id: NodeId; name: string; os: "mac_os" | "windows" | "linux" }>;
  defaultNodeId: NodeId;
  onClose: () => void;
  onSave: (spec: CustomTaskSpec) => Promise<void>;
}) {
  const [name, setName] = useState(initial?.name ?? "");
  const [nodeId, setNodeId] = useState(initial?.node_id ?? defaultNodeId);
  const [cwd, setCwd] = useState(initial?.cwd ?? "~");
  const [command, setCommand] = useState(initial?.command ?? "");
  const [watchPort, setWatchPort] = useState(initial?.watch_port ? String(initial.watch_port) : "");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async () => {
    if (!name.trim()) {
      setError("请输入任务名称");
      return;
    }
    if (!command.trim()) {
      setError("请输入要执行的命令");
      return;
    }
    if (!nodeId) {
      setError("请选择目标节点");
      return;
    }
    const port = watchPort.trim() ? Number(watchPort) : null;
    if (port != null && (!Number.isInteger(port) || port < 1 || port > 65_535)) {
      setError("监听端口必须在 1..65535 之间");
      return;
    }
    setSaving(true);
    setError(null);
    await onSave({
      id: initial?.id ?? uid("task"),
      node_id: nodeId,
      name: name.trim(),
      cwd: cwd.trim() || "~",
      command: command.trim(),
      watch_port: port,
    });
    setSaving(false);
  };

  return (
    <Modal
      open
      onClose={onClose}
      title={initial ? "编辑通用任务" : "新建通用任务"}
      subtitle="在任意 Mesh 节点上运行与守护命令，并可选检测端口是否处于监听状态。"
      icon={<Play size={15} className="text-blue-400" />}
      width="max-w-lg"
      footer={
        <>
          <button type="button" className="native-btn" onClick={onClose}>
            取消
          </button>
          <button
            type="button"
            className="native-btn native-btn-primary"
            disabled={saving}
            onClick={() => void submit()}
          >
            {saving ? <Loader2 size={12} className="spin" /> : <Check size={12} />}
            <span>保存任务</span>
          </button>
        </>
      }
    >
      <div className="space-y-3">
        <label className="block">
          <span className="panel-label mb-1.5 block">任务名称</span>
          <input
            className="native-input"
            placeholder="例如：API Dev Server"
            value={name}
            onChange={(event) => setName(event.target.value)}
          />
        </label>
        <div className="grid grid-cols-2 gap-2.5">
          <label className="block">
            <span className="panel-label mb-1.5 block">目标节点</span>
            <select
              className="native-select"
              value={nodeId}
              onChange={(event) => setNodeId(event.target.value)}
            >
              {nodes.map((node) => (
                <option key={node.node_id} value={node.node_id}>
                  {node.name} · {osLabel(node.os)}
                </option>
              ))}
            </select>
          </label>
          <label className="block">
            <span className="panel-label mb-1.5 block">监听端口（可选）</span>
            <input
              className="native-input mono"
              placeholder="8080"
              value={watchPort}
              onChange={(event) => setWatchPort(event.target.value.replace(/[^\d]/g, ""))}
            />
          </label>
        </div>
        <label className="block">
          <span className="panel-label mb-1.5 block">工作目录</span>
          <input
            className="native-input mono"
            placeholder="~/projects/service"
            value={cwd}
            onChange={(event) => setCwd(event.target.value)}
          />
        </label>
        <label className="block">
          <span className="panel-label mb-1.5 block">执行命令</span>
          <textarea
            className="native-input mono min-h-[84px]"
            placeholder="python -m uvicorn main:app --host 0.0.0.0 --port 8080"
            value={command}
            onChange={(event) => setCommand(event.target.value)}
          />
        </label>
        {error ? <p className="text-[12px] text-red-300">{error}</p> : null}
      </div>
    </Modal>
  );
}
