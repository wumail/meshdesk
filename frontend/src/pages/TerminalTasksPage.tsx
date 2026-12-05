import { useCallback, useEffect, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import {
  Check,
  FolderOpen,
  Hash,
  Loader2,
  Pencil,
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
import { api } from "../lib/ipc";
import { base64ToBytes, cn, osLabel, relativeTime, textToBase64, uid } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { NodeGlyph, OsBadge } from "../components/NodeVisuals";
import { EmptyState, Modal, PageHeader, Switch } from "../components/ui";

export function TerminalTasksPage() {
  const { snapshot, execute, toast } = useMesh();
  const [activeId, setActiveId] = useState<string | null>(null);
  const [openModal, setOpenModal] = useState(false);
  const [newNodeId, setNewNodeId] = useState("");
  const [newTitle, setNewTitle] = useState("");
  const [opening, setOpening] = useState(false);
  const [broadcast, setBroadcast] = useState(false);
  const [broadcastTargets, setBroadcastTargets] = useState<string[]>([]);
  const [taskModal, setTaskModal] = useState<{ open: boolean; task: CustomTaskSpec | null }>({
    open: false,
    task: null,
  });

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

  if (!snapshot) return null;

  const nodes = snapshot.nodes;
  const onlineNodes = nodes.filter((node) => node.status === "online");
  const runningTasks = snapshot.custom_tasks.filter(
    (task) => snapshot.task_statuses[task.id]?.running,
  ).length;
  const activeSession = sessions.find((session) => session.session_id === activeId) ?? null;
  const broadcastable = sessions.filter((session) => session.alive);

  const openPty = async () => {
    const nodeId = newNodeId || onlineNodes[0]?.node_id;
    if (!nodeId) {
      toast("没有可用节点", "error");
      return;
    }
    setOpening(true);
    const info = await execute(() => api.ptyOpen(nodeId, newTitle.trim() || null, 100, 30), {
      success: "远程 PTY 已打开 · pty_open",
    });
    setOpening(false);
    if (info) {
      setActiveId(info.session_id);
      setOpenModal(false);
      setNewTitle("");
    }
  };

  const closeSession = async (sessionId: string) => {
    await execute(() => api.ptyClose(sessionId), { silent: true });
    if (activeId === sessionId) setActiveId(null);
  };

  const openTaskModal = (task: CustomTaskSpec | null) => {
    setTaskModal({ open: true, task });
  };

  return (
    <div className="page-enter flex flex-col gap-4">
      <PageHeader
        eyebrow="04 · PTY & Tasks"
        title="远程终端 & 自定义任务"
        description="在任意节点上打开真实 xterm PTY，支持多标签、输入广播与自适应尺寸；后台任务完全由用户自由配置，无任何硬编码项目名。"
        actions={
          <>
            <button
              type="button"
              className="btn"
              onClick={() => openTaskModal(null)}
            >
              <Plus size={13} />
              新建任务
            </button>
            <button
              type="button"
              className="btn btn-primary"
              onClick={() => {
                setNewNodeId(onlineNodes[0]?.node_id ?? "");
                setOpenModal(true);
              }}
            >
              <SquareTerminal size={13} />
              打开远程终端
            </button>
          </>
        }
      />

      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        <Stat label="PTY sessions" value={String(sessions.filter((session) => session.alive).length)} hint="pty_open / pty_close" />
        <Stat label="Broadcast" value={broadcast ? `${broadcastTargets.length} targets` : "off"} hint="sync input" />
        <Stat label="Custom tasks" value={String(snapshot.custom_tasks.length)} hint="save_custom_task" />
        <Stat label="Running" value={String(runningTasks)} hint="run / stop" tone={runningTasks > 0 ? "teal" : "muted"} />
      </div>

      <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_382px]">
        <section className="glass flex min-w-0 flex-col overflow-hidden rounded-2xl">
          <div className="flex items-center gap-2 overflow-x-auto scroll-thin border-b border-white/[0.06] px-2 py-2">
            <div className="flex min-w-0 flex-1 items-center gap-1">
              {sessions.length === 0 ? (
                <span className="px-2 font-mono text-[9px] uppercase tracking-[0.12em] text-slate-600">
                  no active pty
                </span>
              ) : (
                sessions.map((session) => {
                  const node = nodes.find((candidate) => candidate.node_id === session.node_id);
                  const isActive = session.session_id === activeId;
                  return (
                    <button
                      key={session.session_id}
                      type="button"
                      onClick={() => setActiveId(session.session_id)}
                      className={cn(
                        "group flex h-[34px] max-w-[240px] shrink-0 items-center gap-2 rounded-lg border px-2.5 transition",
                        isActive
                          ? "border-teal-300/25 bg-teal-400/[0.075]"
                          : "border-transparent text-slate-500 hover:border-white/[0.07] hover:bg-white/[0.03]",
                      )}
                    >
                      <NodeGlyph os={node?.os ?? "linux"} size="sm" />
                      <span
                        className={cn(
                          "min-w-0 truncate text-[10.5px]",
                          isActive ? "text-teal-50" : "text-slate-400",
                        )}
                      >
                        {session.title}
                      </span>
                      <span
                        className={cn(
                          "h-1.5 w-1.5 shrink-0 rounded-full",
                          session.alive ? "bg-teal-300" : "bg-rose-400",
                        )}
                      />
                      <span
                        role="button"
                        tabIndex={0}
                        className="ml-0.5 rounded p-0.5 text-slate-600 opacity-0 transition hover:bg-white/[0.06] hover:text-slate-200 group-hover:opacity-100"
                        onClick={(event) => {
                          event.stopPropagation();
                          void closeSession(session.session_id);
                        }}
                        onKeyDown={(event) => {
                          if (event.key === "Enter") {
                            event.stopPropagation();
                            void closeSession(session.session_id);
                          }
                        }}
                      >
                        <X size={11} />
                      </span>
                    </button>
                  );
                })
              )}
            </div>
            <button
              type="button"
              className="btn btn-ghost btn-icon shrink-0"
              onClick={() => {
                setNewNodeId(onlineNodes[0]?.node_id ?? "");
                setOpenModal(true);
              }}
              title="新建终端"
            >
              <Plus size={14} />
            </button>
          </div>

          <div className="flex flex-wrap items-center gap-2 border-b border-white/[0.05] bg-black/15 px-3 py-2">
            <div className="flex items-center gap-2">
              <Radio
                size={12}
                className={broadcast ? "text-teal-300" : "text-slate-600"}
              />
              <span className="text-[10.5px] text-slate-400">同步广播输入</span>
              <Switch
                checked={broadcast}
                disabled={broadcastable.length === 0}
                onChange={(next) => {
                  setBroadcast(next);
                  if (next) setBroadcastTargets(broadcastable.map((session) => session.session_id));
                }}
                label="Broadcast input"
              />
            </div>
            {broadcast ? (
              <div className="flex flex-wrap items-center gap-1">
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
                        "rounded-md border px-1.5 py-0.5 font-mono text-[8.5px] transition",
                        selected
                          ? "border-teal-300/30 bg-teal-400/10 text-teal-200"
                          : "border-white/[0.07] bg-white/[0.02] text-slate-600",
                      )}
                    >
                      {session.title}
                    </button>
                  );
                })}
              </div>
            ) : null}
            <div className="ml-auto flex items-center gap-2 font-mono text-[8px] uppercase tracking-[0.1em] text-slate-600">
              {activeSession ? (
                <>
                  <span>{activeSession.cols}×{activeSession.rows}</span>
                  <span>{activeSession.shell}</span>
                </>
              ) : (
                <span>pty idle</span>
              )}
            </div>
          </div>

          <div className="relative h-[540px] bg-[#060a12]">
            {sessions.length === 0 ? (
              <div className="flex h-full items-center justify-center p-6">
                <EmptyState
                  icon={<SquareTerminal size={20} />}
                  title="还没有打开的远程终端"
                  description="选择一个在线节点，打开真实 PTY 会话。输入会通过 pty_write 加密传输，输出通过 mesh:pty-output 回流。"
                  action={
                    <button
                      type="button"
                      className="btn btn-primary"
                      onClick={() => {
                        setNewNodeId(onlineNodes[0]?.node_id ?? "");
                        setOpenModal(true);
                      }}
                    >
                      <Plus size={12} />
                      打开第一个终端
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

          <div className="flex items-center justify-between border-t border-white/[0.05] bg-black/20 px-3 py-2 font-mono text-[8px] uppercase tracking-[0.1em] text-slate-600">
            <span>mesh:pty-output · mesh:pty-exit</span>
            <span>
              {activeSession?.alive
                ? "session alive · type 'help'"
                : activeSession
                  ? "session exited · close tab"
                  : "—"}
            </span>
          </div>
        </section>

        <aside className="min-w-0">
          <section className="glass overflow-hidden rounded-2xl">
            <div className="flex items-center justify-between border-b border-white/[0.06] px-4 py-3">
              <div>
                <div className="panel-title mb-1">Custom background tasks</div>
                <h3 className="text-[13px] font-semibold text-slate-100">自定义后台命令</h3>
              </div>
              <button type="button" className="btn btn-sm" onClick={() => openTaskModal(null)}>
                <Plus size={11} />
                新建
              </button>
            </div>

            <div className="max-h-[720px] space-y-2.5 overflow-y-auto scroll-thin p-3">
              {snapshot.custom_tasks.length === 0 ? (
                <EmptyState
                  icon={<Play size={18} />}
                  title="尚未配置后台任务"
                  description="自由填写名称、节点、工作目录、命令与监听端口，保存后即可一键运行。"
                  compact
                  action={
                    <button type="button" className="btn btn-sm" onClick={() => openTaskModal(null)}>
                      <Plus size={11} />
                      配置第一个任务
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
                  return (
                    <article
                      key={task.id}
                      className={cn(
                        "rounded-xl border p-3 transition",
                        status.running
                          ? "border-teal-300/20 bg-teal-400/[0.035]"
                          : "border-white/[0.07] bg-white/[0.018]",
                      )}
                    >
                      <div className="flex items-start gap-2">
                        <div
                          className={cn(
                            "mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border",
                            status.running
                              ? "border-teal-300/25 bg-teal-400/10 text-teal-200"
                              : "border-white/[0.08] bg-white/[0.03] text-slate-500",
                          )}
                        >
                          {status.running ? (
                            <Loader2 size={13} className="spin" />
                          ) : (
                            <Square size={11} />
                          )}
                        </div>
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5">
                            <p className="truncate text-[11.5px] font-medium text-slate-200">{task.name}</p>
                            {status.running ? (
                              <span className="badge h-[16px] border-teal-300/25 bg-teal-400/10 px-1.5 text-[7.5px] text-teal-200">
                                RUNNING
                              </span>
                            ) : (
                              <span className="badge h-[16px] px-1.5 text-[7.5px]">IDLE</span>
                            )}
                          </div>
                          <div className="mt-1 flex flex-wrap items-center gap-1">
                            {node ? (
                              <span className="badge h-[17px] border-white/[0.08] px-1.5 text-[8px] text-slate-400">
                                {node.name}
                              </span>
                            ) : null}
                            <span className="badge h-[17px] border-white/[0.08] px-1.5 text-[8px] text-slate-500">
                              pid {status.pid ?? "—"}
                            </span>
                            {task.watch_port ? (
                              <span
                                className={cn(
                                  "badge h-[17px] px-1.5 text-[8px]",
                                  status.port_open
                                    ? "border-teal-300/25 bg-teal-400/10 text-teal-200"
                                    : "border-white/[0.08] text-slate-500",
                                )}
                              >
                                :{task.watch_port} {status.port_open ? "OPEN" : "CLOSED"}
                              </span>
                            ) : null}
                          </div>
                        </div>
                        <div className="flex items-center gap-0.5">
                          <button
                            type="button"
                            className="btn btn-ghost btn-icon h-[26px] w-[26px]"
                            onClick={() => openTaskModal(task)}
                            title="编辑任务"
                          >
                            <Pencil size={11} />
                          </button>
                          <button
                            type="button"
                            className="btn btn-ghost btn-icon h-[26px] w-[26px] hover:text-rose-200"
                            onClick={async () => {
                              if (!window.confirm(`删除任务「${task.name}」？`)) return;
                              await execute(() => api.deleteCustomTask(task.id), {
                                success: `已删除任务 ${task.name}`,
                              });
                            }}
                            title="删除任务"
                          >
                            <Trash2 size={11} />
                          </button>
                        </div>
                      </div>

                      <pre className="mt-2 overflow-x-auto whitespace-pre-wrap break-words rounded-lg border border-white/[0.05] bg-black/25 px-2 py-1.5 font-mono text-[9px] leading-relaxed text-slate-400">
                        $ {task.command}
                      </pre>
                      <div className="mt-1.5 flex items-center gap-1 font-mono text-[8px] text-slate-600">
                        <FolderOpen size={9} />
                        <span className="truncate">{task.cwd}</span>
                      </div>

                      <pre className="mt-2 max-h-[92px] overflow-y-auto scroll-thin whitespace-pre-wrap break-words rounded-lg border border-white/[0.04] bg-[#050910] px-2 py-1.5 font-mono text-[8px] leading-relaxed text-slate-500">
                        {status.recent_output || "[meshdesk] no output yet"}
                      </pre>

                      <div className="mt-2 flex items-center gap-1.5">
                        {status.running ? (
                          <button
                            type="button"
                            className="btn btn-xs flex-1 text-rose-200"
                            onClick={() =>
                              void execute(() => api.stopCustomTask(task.id), {
                                success: `任务已停止：${task.name}`,
                              })
                            }
                          >
                            <Square size={9} />
                            停止
                          </button>
                        ) : (
                          <button
                            type="button"
                            className="btn btn-xs btn-primary flex-1"
                            onClick={() =>
                              void execute(() => api.runCustomTask(task.id), {
                                success: `任务已启动：${task.name}`,
                              })
                            }
                          >
                            <Play size={9} />
                            运行
                          </button>
                        )}
                        <span className="font-mono text-[8px] text-slate-600">
                          exit {status.last_exit_code ?? "—"}
                        </span>
                      </div>
                    </article>
                  );
                })
              )}
            </div>
          </section>
        </aside>
      </div>

      <Modal
        open={openModal}
        onClose={() => setOpenModal(false)}
        title="打开远程 PTY"
        subtitle="pty_open(nodeId, title, cols, rows) · 终端尺寸会随容器自适应并通过 pty_resize 同步。"
        icon={<SquareTerminal size={16} />}
        width="max-w-lg"
        footer={
          <>
            <button type="button" className="btn" onClick={() => setOpenModal(false)}>
              取消
            </button>
            <button type="button" className="btn btn-primary" disabled={opening} onClick={() => void openPty()}>
              {opening ? <RefreshCw size={13} className="spin" /> : <Play size={13} />}
              打开终端
            </button>
          </>
        }
      >
        <div className="space-y-3">
          <label className="block">
            <span className="panel-title mb-1.5 block">Target node</span>
            <select
              className="field"
              value={newNodeId}
              onChange={(event) => setNewNodeId(event.target.value)}
            >
              {onlineNodes.map((node) => (
                <option key={node.node_id} value={node.node_id}>
                  {node.name} · {osLabel(node.os)} · {node.addr}
                </option>
              ))}
            </select>
          </label>
          <label className="block">
            <span className="panel-title mb-1.5 block">Session title (optional)</span>
            <input
              className="field"
              placeholder="例如：deploy shell / logs"
              value={newTitle}
              onChange={(event) => setNewTitle(event.target.value)}
            />
          </label>
          <div className="rounded-lg border border-white/[0.07] bg-black/20 px-3 py-2.5 font-mono text-[9px] leading-relaxed text-slate-500">
            <p>shell: zsh · powershell · bash</p>
            <p>transport: encrypted mock session (preview) / Tauri backend</p>
            <p>events: mesh:pty-output · mesh:pty-exit</p>
          </div>
        </div>
      </Modal>

      {taskModal.open ? (
        <TaskModal
          initial={taskModal.task}
          nodes={nodes}
          defaultNodeId={onlineNodes[0]?.node_id ?? nodes[0]?.node_id ?? ""}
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
      fontFamily: '"JetBrains Mono", "SFMono-Regular", ui-monospace, Menlo, monospace',
      fontSize: 12.5,
      lineHeight: 1.35,
      cursorBlink: true,
      cursorStyle: "bar",
      scrollback: 8_000,
      allowProposedApi: true,
      convertEol: false,
      macOptionIsMeta: true,
      theme: {
        background: "#060a12",
        foreground: "#d5e0ef",
        cursor: "#5eead4",
        cursorAccent: "#060a12",
        selectionBackground: "rgba(94, 234, 212, 0.22)",
        black: "#0b1220",
        red: "#fb7185",
        green: "#5eead4",
        yellow: "#fbbf24",
        blue: "#60a5fa",
        magenta: "#c084fc",
        cyan: "#22d3ee",
        white: "#dbe5f3",
        brightBlack: "#475569",
        brightRed: "#fda4af",
        brightGreen: "#99f6e4",
        brightYellow: "#fde68a",
        brightBlue: "#93c5fd",
        brightMagenta: "#d8b4fe",
        brightCyan: "#67e8f9",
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
    <div
      className={cn(
        "absolute inset-0",
        active ? "visible z-10" : "invisible pointer-events-none z-0",
      )}
    >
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
  nodes: MeshNodes;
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
      title={initial ? "编辑自定义任务" : "新建自定义后台任务"}
      subtitle="任务配置完全通用：名称、节点、工作目录、命令与监听端口均由你自由填写。"
      icon={<Play size={16} />}
      width="max-w-xl"
      footer={
        <>
          <button type="button" className="btn" onClick={onClose}>
            取消
          </button>
          <button type="button" className="btn btn-primary" disabled={saving} onClick={() => void submit()}>
            {saving ? <Loader2 size={13} className="spin" /> : <Check size={13} />}
            保存任务
          </button>
        </>
      }
    >
      <div className="space-y-3">
        <label className="block">
          <span className="panel-title mb-1.5 block">Task name</span>
          <input
            className="field"
            placeholder="例如：Preview Server / GPU Watch"
            value={name}
            onChange={(event) => setName(event.target.value)}
          />
        </label>
        <div className="grid grid-cols-2 gap-2.5">
          <label className="block">
            <span className="panel-title mb-1.5 block">Target node</span>
            <select className="field" value={nodeId} onChange={(event) => setNodeId(event.target.value)}>
              {nodes.map((node) => (
                <option key={node.node_id} value={node.node_id}>
                  {node.name} · {osLabel(node.os)}
                </option>
              ))}
            </select>
          </label>
          <label className="block">
            <span className="panel-title mb-1.5 block">Watch port (optional)</span>
            <input
              className="field font-mono"
              placeholder="5173 / 8080"
              value={watchPort}
              onChange={(event) => setWatchPort(event.target.value.replace(/[^\d]/g, ""))}
            />
          </label>
        </div>
        <label className="block">
          <span className="panel-title mb-1.5 block">Working directory</span>
          <input
            className="field font-mono text-[11.5px]"
            placeholder="~/workspace"
            value={cwd}
            onChange={(event) => setCwd(event.target.value)}
          />
        </label>
        <label className="block">
          <span className="panel-title mb-1.5 block">Command</span>
          <textarea
            className="field min-h-[96px] font-mono text-[11.5px]"
            placeholder="npm run dev -- --host 127.0.0.1"
            value={command}
            onChange={(event) => setCommand(event.target.value)}
          />
        </label>
        {error ? <p className="text-[10.5px] text-rose-300">{error}</p> : null}
        <div className="rounded-lg border border-white/[0.07] bg-black/20 px-3 py-2.5 font-mono text-[8.5px] leading-relaxed text-slate-500">
          <p>save_custom_task(spec) · run_custom_task(taskId) · stop_custom_task(taskId)</p>
          <p>status: pid · port_open · last_exit_code · recent_output</p>
        </div>
      </div>
    </Modal>
  );
}

type MeshNodes = Array<{
  node_id: NodeId;
  name: string;
  os: "mac_os" | "windows" | "linux";
}>;

function Stat({
  label,
  value,
  hint,
  tone = "teal",
}: {
  label: string;
  value: string;
  hint: string;
  tone?: "teal" | "muted";
}) {
  return (
    <div className="glass rounded-xl px-3.5 py-3">
      <p className="panel-title">{label}</p>
      <p
        className={cn(
          "mt-1.5 truncate text-[15px] font-semibold tracking-tight",
          tone === "muted" ? "text-slate-300" : "text-teal-100",
        )}
      >
        {value}
      </p>
      <p className="mt-0.5 font-mono text-[8.5px] uppercase tracking-[0.1em] text-slate-600">{hint}</p>
    </div>
  );
}
