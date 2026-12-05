import { useCallback, useEffect, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import {
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  FolderOpen,
  Loader2,
  PanelRightClose,
  PanelRightOpen,
  Play,
  Plus,
  Radio,
  RefreshCw,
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
      <section className="flex min-w-0 flex-1 flex-col">
        <div className="flex h-[34px] shrink-0 items-center gap-1 border-b border-hairline bg-sidebar px-1.5">
          <div className="relative flex min-w-0 flex-1 items-center">
            <div className="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto scroll-thin">
              {sessions.length === 0 ? (
                <span className="mono px-2 text-[11px] uppercase tracking-[0.06em] text-slate-600">
                  no active pty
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
                        "group flex h-[26px] max-w-[214px] shrink-0 items-center gap-1.5 rounded-[4px] border px-1.5",
                        isActive
                          ? "border-blue-400/30 bg-blue-500/[0.12]"
                          : "border-transparent text-slate-500 hover:border-white/[0.07] hover:bg-white/[0.04]",
                      )}
                    >
                      <NodeGlyph os={node?.os ?? "linux"} size="sm" />
                      <span className={cn("min-w-0 truncate text-[11px]", isActive ? "text-blue-100" : "text-slate-400")}>
                        {session.title}
                      </span>
                      <span
                        className={cn("h-1.5 w-1.5 shrink-0 rounded-full", session.alive ? "bg-emerald-500" : "bg-red-500")}
                      />
                      <button
                        type="button"
                        className="rounded p-0.5 text-slate-600 opacity-60 hover:bg-white/[0.08] hover:text-slate-200 group-hover:opacity-100"
                        onClick={(event) => {
                          event.stopPropagation();
                          void closeSession(session.session_id);
                        }}
                        aria-label="关闭终端"
                      >
                        <X size={9} />
                      </button>
                    </div>
                  );
                })
              )}
            </div>

            <div className="relative ml-1 shrink-0">
              <button
                type="button"
                className="native-btn native-btn-sm"
                onClick={() => setNewMenuOpen((prev) => !prev)}
              >
                <Plus size={10} />
                新建终端
                <ChevronDown size={9} />
              </button>
              {newMenuOpen ? (
                <div className="absolute left-0 top-[30px] z-30 w-[220px] overflow-hidden rounded-[5px] border border-white/12 bg-[#1b1f29] p-1 shadow-2xl">
                  {onlineNodes.length === 0 ? (
                    <p className="px-2 py-2 text-[11px] text-slate-500">没有在线节点</p>
                  ) : (
                    orderedOnlineNodes.map((node) => (
                      <button
                        key={node.node_id}
                        type="button"
                        className="flex w-full items-center gap-2 rounded-[4px] px-2 py-1.5 text-left hover:bg-white/[0.06]"
                        onClick={() => void openPtyForNode(node.node_id)}
                      >
                        <NodeGlyph os={node.os} size="sm" />
                        <span className="min-w-0 flex-1 truncate text-[11px] text-slate-300">{node.name}</span>
                        <span className="mono text-[11px] text-slate-600">{osLabel(node.os)}</span>
                        {openingNode === node.node_id ? <Loader2 size={9} className="spin text-blue-400" /> : null}
                      </button>
                    ))
                  )}
                </div>
              ) : null}
            </div>
          </div>

          <span className="native-badge h-[18px] max-w-[150px] shrink-0 px-1.5" title="终端目标节点">
            目标 {selectedNode?.name ?? "—"}
          </span>
          <span className="mx-1 h-3.5 w-px bg-white/10" />
          <div className="flex shrink-0 items-center gap-1.5">
            <Radio size={10} className={broadcast ? "text-blue-400" : "text-slate-600"} />
            <span className="text-[11px] text-slate-500">广播输入</span>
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
          <span className="mx-1 h-3.5 w-px bg-white/10" />
          <div className="mono flex shrink-0 items-center gap-2 text-[11px] text-slate-600">
            <span>{activeSession ? `${activeSession.cols}×${activeSession.rows}` : "pty idle"}</span>
            <span>{activeSession?.shell ?? "—"}</span>
          </div>
        </div>

        {broadcast ? (
          <div className="flex h-[24px] shrink-0 items-center gap-1 overflow-x-auto scroll-thin border-b border-hairline bg-[#111318] px-2">
            <span className="panel-label mr-1 text-[11px]">目标</span>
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
                    "rounded-[3px] border px-1.5 py-0.5 font-mono text-[11px]",
                    selected
                      ? "border-blue-400/35 bg-blue-500/15 text-blue-200"
                      : "border-white/10 bg-black/20 text-slate-600",
                  )}
                >
                  {session.title}
                </button>
              );
            })}
          </div>
        ) : null}

        <div className="terminal-shell relative min-h-0 flex-1">
          {sessions.length === 0 ? (
            <div className="flex h-full items-center justify-center">
              <EmptyState
                icon={<SquareTerminal size={20} />}
                title="还没有打开的远程终端"
                description="从上方下拉选择一个在线节点，或双击左侧设备节点打开 PTY。"
                action={
                  <button type="button" className="native-btn native-btn-primary" onClick={() => setNewMenuOpen(true)}>
                    <Plus size={11} />
                    新建终端
                  </button>
                }
              />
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

      <aside
        className={cn(
          "flex shrink-0 flex-col border-l border-hairline bg-sidebar",
          drawerCollapsed ? "w-[34px]" : "w-[264px]",
        )}
      >
        {drawerCollapsed ? (
          <div className="flex h-full flex-col items-center gap-2 py-2">
            <button type="button" className="icon-btn" onClick={() => setDrawerCollapsed(false)} title="展开任务">
              <PanelRightOpen size={13} />
            </button>
            <span className="mono text-[11px] text-slate-600">{runningTasks}</span>
            <button type="button" className="icon-btn" onClick={() => setTaskModal({ open: true, task: null })} title="新建任务">
              <Plus size={12} />
            </button>
          </div>
        ) : (
          <>
            <div className="pane-head">
              <span className="font-medium">任务</span>
              <div className="flex items-center gap-1">
                <button type="button" className="native-btn native-btn-xs" onClick={() => setTaskModal({ open: true, task: null })}>
                  <Plus size={9} />
                  新建任务
                </button>
                <button
                  type="button"
                  className="icon-btn"
                  onClick={() => setDrawerCollapsed(true)}
                  title="折叠任务面板"
                >
                  <PanelRightClose size={12} />
                </button>
              </div>
            </div>

            <div className="min-h-0 flex-1 overflow-y-auto scroll-thin p-1.5">
              {snapshot.custom_tasks.length === 0 ? (
                <EmptyState
                  icon={<Play size={18} />}
                  title="尚未配置任务"
                  description="自由填写名称、节点、工作目录、命令与监听端口。"
                  compact
                  action={
                    <button type="button" className="native-btn native-btn-xs" onClick={() => setTaskModal({ open: true, task: null })}>
                      <Plus size={9} />
                      配置第一个任务
                    </button>
                  }
                />
              ) : (
                <div className="space-y-1">
                  {snapshot.custom_tasks.map((task) => {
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
                          "rounded-[4px] border",
                          status.running ? "border-emerald-500/20 bg-emerald-500/[0.04]" : "border-white/[0.07] bg-white/[0.015]",
                        )}
                      >
                        <div className="flex items-center gap-1.5 px-2 py-1.5">
                          <span
                            className={cn(
                              "flex h-4 w-4 shrink-0 items-center justify-center rounded-[3px]",
                              status.running ? "text-emerald-400" : "text-slate-600",
                            )}
                          >
                            {status.running ? <Loader2 size={10} className="spin" /> : <Square size={8} />}
                          </span>
                          <div className="min-w-0 flex-1">
                            <div className="flex items-center gap-1">
                              <span className="truncate text-[11px] font-medium text-slate-300">{task.name}</span>
                              {status.running ? (
                                <span className="native-badge h-[13px] border-emerald-500/25 bg-emerald-500/10 px-1 text-[11px] text-emerald-300">
                                  RUN
                                </span>
                              ) : null}
                            </div>
                            <div className="mono mt-0.5 flex items-center gap-1 text-[11px] text-slate-600">
                              <span className="truncate">{node?.name ?? task.node_id}</span>
                              <span>pid {status.pid ?? "—"}</span>
                              {task.watch_port ? (
                                <span className={status.port_open ? "text-emerald-400" : "text-slate-600"}>
                                  :{task.watch_port}
                                </span>
                              ) : null}
                            </div>
                          </div>
                          {status.running ? (
                            <button
                              type="button"
                              className="icon-btn h-5 w-5 hover:text-red-300"
                              onClick={() =>
                                void execute(() => api.stopCustomTask(task.id), {
                                  success: `任务已停止：${task.name}`,
                                })
                              }
                              title="停止"
                            >
                              <Square size={9} />
                            </button>
                          ) : (
                            <button
                              type="button"
                              className="icon-btn h-5 w-5 hover:text-emerald-300"
                              onClick={() =>
                                void execute(() => api.runCustomTask(task.id), {
                                  success: `任务已启动：${task.name}`,
                                })
                              }
                              title="运行"
                            >
                              <Play size={9} />
                            </button>
                          )}
                          <button
                            type="button"
                            className="icon-btn h-5 w-5"
                            onClick={() => toggleTaskExpanded(task.id)}
                            title="展开输出"
                          >
                            {expanded ? <ChevronUp size={9} /> : <ChevronRight size={9} />}
                          </button>
                        </div>

                        {expanded ? (
                          <div className="border-t border-white/[0.05] px-2 py-1.5">
                            <div className="mono flex items-center gap-1 text-[11px] text-slate-600">
                              <FolderOpen size={8} />
                              <span className="truncate">{task.cwd}</span>
                            </div>
                            <pre className="mt-1 whitespace-pre-wrap break-words rounded-[3px] border border-white/[0.04] bg-[#0b0d11] px-1.5 py-1 font-mono text-[11px] leading-relaxed text-slate-500">
                              $ {task.command}
                            </pre>
                            <div className="mt-1 flex items-center justify-between">
                              <span className="mono text-[11px] text-slate-600">exit {status.last_exit_code ?? "—"}</span>
                              <div className="flex items-center gap-0.5">
                                <button
                                  type="button"
                                  className="icon-btn h-4 w-4"
                                  onClick={() => setTaskModal({ open: true, task })}
                                  title="编辑任务"
                                >
                                  <ChevronRight size={8} />
                                </button>
                                <button
                                  type="button"
                                  className="icon-btn h-4 w-4 hover:text-red-300"
                                  onClick={() => {
                                    if (!window.confirm(`删除任务「${task.name}」？`)) return;
                                    void execute(() => api.deleteCustomTask(task.id), {
                                      success: `已删除任务 ${task.name}`,
                                    });
                                  }}
                                  title="删除任务"
                                >
                                  <Trash2 size={8} />
                                </button>
                              </div>
                            </div>
                            <pre className="mt-1 max-h-[120px] overflow-y-auto scroll-thin whitespace-pre-wrap break-words rounded-[3px] border border-white/[0.04] bg-[#0b0d11] px-1.5 py-1 font-mono text-[11px] leading-relaxed text-slate-500">
                              {status.recent_output || "[meshdesk] no output yet"}
                            </pre>
                          </div>
                        ) : null}
                      </article>
                    );
                  })}
                </div>
              )}
            </div>
            <div className="mono flex h-6 shrink-0 items-center justify-between border-t border-hairline px-2 text-[11px] text-slate-600">
              <span>{snapshot.custom_tasks.length} tasks</span>
              <span>{runningTasks} running</span>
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
      fontSize: 12,
      lineHeight: 1.3,
      cursorBlink: true,
      cursorStyle: "bar",
      scrollback: 10_000,
      allowProposedApi: true,
      convertEol: false,
      macOptionIsMeta: true,
      theme: {
        background: "#0c0e12",
        foreground: "#d7dbe3",
        cursor: "#3b82f6",
        cursorAccent: "#0c0e12",
        selectionBackground: "rgba(59, 130, 246, 0.32)",
        black: "#0f1116",
        red: "#ef4444",
        green: "#10b981",
        yellow: "#f59e0b",
        blue: "#3b82f6",
        magenta: "#a855f7",
        cyan: "#06b6d4",
        white: "#e5e7ec",
        brightBlack: "#626775",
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
        term.write(`\r\n\x1b[38;5;244m[meshdesk] process exited with code ${payload.exit_code ?? "—"}\x1b[0m\r\n`);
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
      title={initial ? "编辑任务" : "新建任务"}
      subtitle="任务字段完全通用：名称、节点、目录、命令与监听端口自由填写。"
      icon={<Play size={13} />}
      width="max-w-lg"
      footer={
        <>
          <button type="button" className="native-btn" onClick={onClose}>
            取消
          </button>
          <button type="button" className="native-btn native-btn-primary" disabled={saving} onClick={() => void submit()}>
            {saving ? <Loader2 size={11} className="spin" /> : <Check size={11} />}
            保存任务
          </button>
        </>
      }
    >
      <div className="space-y-2.5">
        <label className="block">
          <span className="panel-label mb-1 block">任务名称</span>
          <input className="native-input" placeholder="任务名称" value={name} onChange={(event) => setName(event.target.value)} />
        </label>
        <div className="grid grid-cols-2 gap-2">
          <label className="block">
            <span className="panel-label mb-1 block">目标节点</span>
            <select className="native-select" value={nodeId} onChange={(event) => setNodeId(event.target.value)}>
              {nodes.map((node) => (
                <option key={node.node_id} value={node.node_id}>
                  {node.name} · {osLabel(node.os)}
                </option>
              ))}
            </select>
          </label>
          <label className="block">
            <span className="panel-label mb-1 block">监听端口</span>
            <input
              className="native-input mono"
              placeholder="可选"
              value={watchPort}
              onChange={(event) => setWatchPort(event.target.value.replace(/[^\d]/g, ""))}
            />
          </label>
        </div>
        <label className="block">
          <span className="panel-label mb-1 block">工作目录</span>
          <input className="native-input mono" placeholder="~/work" value={cwd} onChange={(event) => setCwd(event.target.value)} />
        </label>
        <label className="block">
          <span className="panel-label mb-1 block">命令</span>
          <textarea
            className="native-input mono min-h-[80px]"
            placeholder="command --flag"
            value={command}
            onChange={(event) => setCommand(event.target.value)}
          />
        </label>
        {error ? <p className="text-[11px] text-red-300">{error}</p> : null}
        <div className="surface-flat mono px-2.5 py-1.5 text-[11px] leading-relaxed text-slate-600">
          saveCustomTask · runCustomTask · stopCustomTask
        </div>
      </div>
    </Modal>
  );
}
