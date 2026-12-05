import { useEffect, useRef, useState } from "react";
import {
  ArrowDownToLine,
  ArrowLeftRight,
  ClipboardCopy,
  Copy,
  Crosshair,
  Loader2,
  Maximize2,
  Pause,
  Pin,
  PinOff,
  Plus,
  Power,
  Rocket,
  Send,
  ShieldAlert,
  SquareTerminal,
  Upload,
  X,
} from "lucide-react";
import type { ClipboardSyncMode } from "../types/mesh";
import { api, isTauri, listenFileDropEvents, type RuntimeStats } from "../lib/ipc";
import { useAppVersion } from "../lib/updater";
import { clipboardModeLabel, cn, copyText, osLabel } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { BrandMark } from "../components/BrandMark";
import { NodeGlyph } from "../components/NodeVisuals";
import { Switch } from "../components/ui";

export function MiniControlCenter() {
  const { snapshot, loading, execute, refresh, toast } = useMesh();
  const appVersion = useAppVersion();
  const [stats, setStats] = useState<RuntimeStats | null>(null);
  const [pinned, setPinned] = useState(false);
  const [dropHoverNodeId, setDropHoverNodeId] = useState<string | null>(null);
  const [draggingFiles, setDraggingFiles] = useState(false);
  const [miniVisible, setMiniVisible] = useState(true);
  const readySentRef = useRef(false);

  useEffect(() => {
    document.title = "MeshDesk · 轻量控制台";
  }, []);

  useEffect(() => {
    if (!isTauri) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;

    const findCardAt = (pos?: { x: number; y: number }): string | null => {
      if (!pos) return null;
      const hit = document.elementsFromPoint(pos.x, pos.y);
      for (const el of hit) {
        const card = (el as HTMLElement).closest?.("[data-drop-node-id]");
        const id = card?.getAttribute("data-drop-node-id");
        if (id) return id;
      }
      return null;
    };

    void listenFileDropEvents((event) => {
      if (cancelled) return;
      if (event.type === "enter" || event.type === "over") {
        setDraggingFiles(true);
        setDropHoverNodeId(findCardAt(event.position));
      } else if (event.type === "leave") {
        setDraggingFiles(false);
        setDropHoverNodeId(null);
      } else if (event.type === "drop") {
        const targetId = findCardAt(event.position);
        const paths = event.paths ?? [];
        setDraggingFiles(false);
        setDropHoverNodeId(null);
        if (targetId && paths.length > 0) {
          const targetName = snapshot?.nodes.find((n) => n.node_id === targetId)?.name ?? "目标设备";
          void execute(() => api.sendFiles([targetId], paths), {
            success: `已开始向 ${targetName} 发送 ${paths.length} 个文件`,
          });
        } else if (paths.length > 0) {
          toast("请将文件拖放至在线的远端设备卡片上", "info");
        }
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [execute, snapshot?.nodes, toast]);

  useEffect(() => {
    if (!isTauri) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen<boolean>("mini:visibility", (event) => {
          if (!cancelled) {
            setMiniVisible(Boolean(event.payload));
          }
        }),
      )
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    if (!snapshot || readySentRef.current) return;
    readySentRef.current = true;
    let cancelled = false;
    const raf1 = window.requestAnimationFrame(() => {
      if (cancelled) return;
      window.requestAnimationFrame(() => {
        if (!cancelled) {
          void api.miniReady();
        }
      });
    });
    return () => {
      cancelled = true;
      window.cancelAnimationFrame(raf1);
    };
  }, [snapshot]);

  useEffect(() => {
    if (!miniVisible) return;
    let cancelled = false;
    const poll = () => {
      void api
        .getRuntimeStats()
        .then((next) => {
          if (cancelled) return;
          setStats(next);
          setPinned(next.miniPinned);
        })
        .catch(() => {});
    };
    poll();
    void refresh();
    const timer = window.setInterval(poll, 8_000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [miniVisible, refresh]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      const inInput =
        target?.tagName === "INPUT" ||
        target?.tagName === "TEXTAREA" ||
        target?.isContentEditable;

      if (event.key === "Escape" && !inInput) {
        event.preventDefault();
        if (isTauri) {
          void api.dismissMiniWindow();
        }
        return;
      }

      if (!inInput && !event.metaKey && !event.ctrlKey && !event.altKey && /^[1-9]$/.test(event.key) && snapshot) {
        const slotNum = Number(event.key);
        const mappedId =
          snapshot.topology.hotkey_slots[slotNum] ?? snapshot.nodes[slotNum - 1]?.node_id;
        const targetNode = snapshot.nodes.find((n) => n.node_id === mappedId && n.status === "online");
        if (targetNode) {
          event.preventDefault();
          void execute(() => api.focusNode(targetNode.node_id), {
            success: `KVM 焦点 → ${targetNode.name}`,
          });
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [execute, snapshot]);

  if (!snapshot && loading) {
    return (
      <div className="mini-shell flex h-screen w-screen flex-col items-center justify-center">
        <Loader2 size={18} className="spin text-blue-500" />
        <p className="mini-ink-muted mono mt-2 text-[11px]">连接 Mesh 控制平面…</p>
      </div>
    );
  }

  if (!snapshot) return null;

  const nodes = snapshot.nodes;
  const onlineCount = nodes.filter((node) => node.status === "online").length;
  const local = nodes.find((node) => node.node_id === snapshot.local_node_id) ?? nodes[0];
  const focused = nodes.find((node) => node.node_id === snapshot.focused_node_id);
  const focusedSlot = focused
    ? Object.entries(snapshot.topology.hotkey_slots).find(([, id]) => id === focused.node_id)?.[0]
    : null;
  const latestClip = snapshot.clipboard_history[0] ?? null;
  const clipMode = local?.clipboard_mode ?? "bidirectional";
  const clipAutoStatus =
    clipMode === "bidirectional"
      ? "⌘C / Ctrl+C 自动双向同步（文本与图片）"
      : clipMode === "send_only"
        ? "仅自动同步本机复制到其他设备"
        : "已暂停自动监听系统剪贴板";

  const togglePin = () => {
    const next = !pinned;
    setPinned(next);
    void api
      .setMiniPinned(next)
      .then((saved) => {
        setPinned(saved);
        toast(saved ? "已固定悬浮在桌面前方" : "已取消固定（点击窗口外部自动收起）", "info");
      })
      .catch(() => {});
  };

  const toggleAutostart = () => {
    const next = !(stats?.autostartEnabled ?? false);
    setStats((prev) => (prev ? { ...prev, autostartEnabled: next } : prev));
    void api
      .setAutostartEnabled(next)
      .then((saved) => {
        setStats((prev) => (prev ? { ...prev, autostartEnabled: saved } : prev));
        toast(saved ? "已开启开机静默自启（后台轻量）" : "已关闭开机自启", "info");
      })
      .catch((err) => {
        setStats((prev) => (prev ? { ...prev, autostartEnabled: !next } : prev));
        toast(`设置开机自启失败：${String(err)}`, "error");
      });
  };

  const openFull = (opts?: { view?: string; nodeId?: string; action?: string }) => {
    if (!isTauri) {
      toast("预览模式：在桌面端将立即唤起完整控制窗口", "info");
      return;
    }
    void api.openMainWindow(opts);
  };

  const dismiss = () => {
    if (!isTauri) {
      toast("预览模式：在桌面端将销毁 Mini WebView，回落至 ~22 MB 纯后台驻留", "info");
      return;
    }
    void api.dismissMiniWindow();
  };

  return (
    <div className="mini-shell flex h-screen w-screen flex-col overflow-hidden select-none">
      {/* Compact Draggable Titlebar */}
      <header
        data-tauri-drag-region
        className="mini-header flex h-[44px] shrink-0 items-center justify-between px-3"
      >
        <div className="flex min-w-0 items-center gap-2" data-tauri-drag-region>
          <BrandMark size={22} />
          <span className="mini-ink text-[12.5px] font-semibold tracking-tight">
            MeshDesk
          </span>
          <span
            className="mini-pill-live mono inline-flex h-[19px] items-center gap-1 rounded-full border px-2 text-[10.5px]"
            title="当前进程物理内存（Mini 弹窗常驻保活实现秒开）"
          >
            <span className="mini-pill-dot h-1.5 w-1.5 rounded-full" />
            轻量 {stats ? `${Math.round(stats.processRssMb)} MB` : "模式"}
          </span>
        </div>

        <div className="flex shrink-0 items-center gap-1">
          <button
            type="button"
            className={cn(
              "icon-btn h-6 w-6",
              stats?.autostartEnabled && "mini-pin-active",
            )}
            onClick={toggleAutostart}
            title={
              stats?.autostartEnabled
                ? "已开启开机静默自启（点击关闭）"
                : "开启开机静默自启（后台轻量）"
            }
          >
            <Rocket size={12} />
          </button>
          <button
            type="button"
            className={cn(
              "icon-btn h-6 w-6",
              pinned && "mini-pin-active",
            )}
            onClick={togglePin}
            title={pinned ? "取消置顶" : "置顶悬浮（失焦不收起）"}
          >
            {pinned ? <Pin size={12} /> : <PinOff size={12} />}
          </button>
          <button
            type="button"
            className="icon-btn h-6 w-6"
            onClick={() => openFull()}
            title="打开完整控制窗口"
          >
            <Maximize2 size={12} />
          </button>
          <button
            type="button"
            className="icon-btn h-6 w-6"
            onClick={dismiss}
            title="收起至托盘（再次点击秒开）"
          >
            <X size={13} />
          </button>
        </div>
      </header>

      {/* Scrollable Body */}
      <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto scroll-thin p-2.5">
        {/* Hero KVM Card */}
        <section
          className={cn(
            "mini-card p-3 transition",
            snapshot.kvm_enabled ? "mini-hero-active" : "mini-hero-idle",
          )}
        >
          <div className="flex items-center justify-between gap-2">
            <div className="flex min-w-0 items-center gap-2">
              <span
                className={cn(
                  "flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border",
                  snapshot.kvm_enabled ? "mini-hero-icon-active" : "mini-hero-icon-idle",
                )}
              >
                <Crosshair size={14} />
              </span>
              <div className="min-w-0">
                <div className="flex items-center gap-1.5">
                  <span className="mini-ink-muted text-[11px] font-medium">KVM 跨屏焦点</span>
                  <span className="mini-ok-text mono text-[10.5px]">
                    {onlineCount}/{nodes.length} 在线
                  </span>
                </div>
                <div className="mt-0.5 flex items-center gap-1.5">
                  <span className="mini-ink truncate text-[13.5px] font-semibold">
                    {focused?.name ?? "未聚焦"}
                  </span>
                  {focusedSlot ? (
                    <span className="native-kbd native-kbd-sm">⌥{focusedSlot}</span>
                  ) : null}
                </div>
              </div>
            </div>

            <Switch
              checked={snapshot.kvm_enabled}
              label="切换 KVM 跨屏控制"
              onChange={(next) =>
                void execute(() => api.toggleKvmEnabled(next), {
                  success: next ? "KVM 已开启" : "KVM 已暂停",
                })
              }
            />
          </div>

          <div className="mini-hero-divider mt-2.5 flex items-center justify-between gap-2 pt-2">
            <span className="mini-ink-muted mono text-[10.5px]">1-9 切焦点 · 连按3次 Esc 回本机</span>
            <button
              type="button"
              className="native-btn native-btn-danger native-btn-xs"
              onClick={() =>
                void execute(() => api.triggerPanicRelease(), {
                  success: "Panic 已释放全部按键并暂停 KVM",
                })
              }
            >
              <ShieldAlert size={11} />
              <span>Panic 释放</span>
            </button>
          </div>
        </section>

        {/* Device Quick Switcher */}
        <section className="mini-card flex min-h-0 flex-1 flex-col gap-2 p-2.5">
          <div className="flex items-center justify-between px-0.5">
            <span className="panel-label">设备切换与远程终端</span>
            <button
              type="button"
              className="mini-accent-link inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] font-medium transition"
              onClick={() => openFull({ action: "pairing" })}
            >
              <Plus size={11} />
              <span>配对</span>
            </button>
          </div>

          <div className="min-h-0 flex-1 space-y-1.5 overflow-y-auto scroll-thin pr-0.5">
            {nodes.map((node) => {
              const isFocused = snapshot.focused_node_id === node.node_id;
              const slot = Object.entries(snapshot.topology.hotkey_slots).find(
                ([, id]) => id === node.node_id,
              )?.[0];
              const tel = snapshot.telemetry[node.node_id];
              const gpu = tel?.gpus?.[0];
              const online = node.status === "online";
              const dropEligible = !node.is_local && online;
              const isDropHover = dropEligible && dropHoverNodeId === node.node_id;

              return (
                <div
                  key={node.node_id}
                  data-drop-node-id={dropEligible ? node.node_id : undefined}
                  role="button"
                  tabIndex={0}
                  onDragOver={
                    dropEligible
                      ? (event) => {
                          event.preventDefault();
                          setDraggingFiles(true);
                          setDropHoverNodeId(node.node_id);
                        }
                      : undefined
                  }
                  onDragLeave={
                    dropEligible
                      ? () => {
                          setDropHoverNodeId((prev) => (prev === node.node_id ? null : prev));
                        }
                      : undefined
                  }
                  onDrop={
                    dropEligible
                      ? (event) => {
                          event.preventDefault();
                          setDraggingFiles(false);
                          setDropHoverNodeId(null);
                          if (!isTauri) {
                            toast(`预览模式：将向 ${node.name} 直传拖入的文件`, "info");
                          }
                        }
                      : undefined
                  }
                  onClick={() => {
                    if (!online) return;
                    void execute(() => api.focusNode(node.node_id), {
                      success: `KVM 焦点 → ${node.name}`,
                    });
                  }}
                  onKeyDown={(event) => {
                    if ((event.key === "Enter" || event.key === " ") && online) {
                      event.preventDefault();
                      void execute(() => api.focusNode(node.node_id));
                    }
                  }}
                  className={cn(
                    "group flex items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition",
                    isDropHover
                      ? "mini-node-row mini-node-row-drop"
                      : isFocused && snapshot.kvm_enabled
                        ? "mini-node-row mini-node-row-focused"
                        : isFocused
                          ? "mini-node-row mini-node-row-selected"
                          : "mini-node-row",
                    !online && "opacity-55",
                    draggingFiles && !dropEligible && "opacity-45",
                  )}
                >
                  <NodeGlyph
                    os={node.os}
                    focused={isFocused && snapshot.kvm_enabled}
                    local={node.is_local}
                    status={node.status}
                    size="sm"
                  />

                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5">
                      <span className="mini-ink truncate text-[12px] font-medium">
                        {node.name}
                      </span>
                      {node.is_local ? (
                        <span className="mini-tag rounded px-1 py-0.5 text-[9.5px] leading-none">
                          本机
                        </span>
                      ) : null}
                      {slot ? (
                        <span className="mini-ink-muted mono ml-auto text-[10px]">⌥{slot}</span>
                      ) : null}
                    </div>
                    <div className="mini-ink-muted mono mt-0.5 flex items-center gap-2 text-[10.5px]">
                      <span>
                        {node.is_local
                          ? osLabel(node.os)
                          : node.rtt_ms != null
                            ? `${node.rtt_ms.toFixed(1)}ms`
                            : "离线"}
                      </span>
                      {tel ? (
                        <>
                          <span>CPU {tel.cpu_pct.toFixed(0)}%</span>
                          {gpu ? <span>GPU {gpu.util_pct.toFixed(0)}%</span> : null}
                        </>
                      ) : null}
                    </div>
                  </div>

                  {isDropHover ? (
                    <span className="mini-accent-link inline-flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 text-[10.5px] font-medium">
                      <Upload size={11} />
                      <span>松开直传</span>
                    </span>
                  ) : online ? (
                    <button
                      type="button"
                      className="icon-btn h-6 w-6 shrink-0"
                      title={`打开 ${node.name} 终端`}
                      onClick={(event) => {
                        event.stopPropagation();
                        openFull({ view: "terminal", nodeId: node.node_id, action: "terminal" });
                      }}
                    >
                      <SquareTerminal size={13} />
                    </button>
                  ) : null}
                </div>
              );
            })}
          </div>
        </section>

        {/* Auto Clipboard Sync Status & Recent Recall */}
        <section className="mini-card space-y-2 p-2.5">
          <div className="flex items-center justify-between gap-2">
            <span className="panel-label flex items-center gap-1.5">
              <ClipboardCopy size={11} className="text-blue-500" />
              剪贴板同步
            </span>
            <div className="seg p-[2px]">
              {(
                [
                  ["bidirectional", "双向", ArrowLeftRight],
                  ["send_only", "仅发", Send],
                  ["paused", "暂停", Pause],
                ] as Array<[ClipboardSyncMode, string, typeof Send]>
              ).map(([mode, label, Icon]) => (
                <button
                  key={mode}
                  type="button"
                  onClick={() =>
                    local &&
                    void execute(() => api.setClipboardMode(local.node_id, mode), {
                      success: `本机剪贴板 → ${clipboardModeLabel(mode)}`,
                    })
                  }
                  className={cn(
                    "seg-btn h-[20px] px-1.5 text-[10.5px]",
                    clipMode === mode && "seg-btn-active",
                  )}
                >
                  <Icon size={10} />
                  <span>{label}</span>
                </button>
              ))}
            </div>
          </div>

          <div className="flex items-center justify-between gap-2 px-0.5 text-[10.5px]">
            <span className="mini-ink-muted flex min-w-0 items-center gap-1.5 truncate">
              <span
                className={cn(
                  "h-1.5 w-1.5 shrink-0 rounded-full",
                  clipMode === "paused" ? "bg-slate-400" : "mini-pill-dot",
                )}
              />
              <span className="truncate">{clipAutoStatus}</span>
            </span>
            <button
              type="button"
              className="mini-accent-link shrink-0 rounded px-1 py-0.5 text-[10.5px] font-medium transition"
              onClick={() => openFull({ view: "clipboard" })}
            >
              历史
            </button>
          </div>

          {!latestClip ? (
            <div className="mini-clip-preview rounded-md px-2 py-1.5">
              <span className="mini-ink-muted block truncate text-[10.5px]">
                任意设备复制文本或截图后将自动同步到这里
              </span>
            </div>
          ) : (
            <div className="mini-clip-preview flex items-center gap-2 rounded-md px-2 py-1.5">
              <span className="mini-ink-secondary mono min-w-0 flex-1 truncate text-[11px]">
                {latestClip.content.kind === "image_png"
                  ? `[PNG ${latestClip.content.width}×${latestClip.content.height}]`
                  : latestClip.content.text.replace(/\s+/g, " ").trim()}
              </span>
              <span className="mini-ink-muted max-w-[76px] shrink-0 truncate text-[10px]">
                {latestClip.origin_name}
              </span>
              {latestClip.content.kind === "text" ? (
                <button
                  type="button"
                  className="native-btn native-btn-xs shrink-0"
                  onClick={async () => {
                    if (latestClip.content.kind !== "text") return;
                    const ok = await copyText(latestClip.content.text);
                    toast(ok ? "已复制到本机剪贴板" : "复制失败", ok ? "success" : "error");
                  }}
                >
                  <Copy size={10} />
                  <span>复制</span>
                </button>
              ) : (
                <button
                  type="button"
                  className="native-btn native-btn-xs shrink-0"
                  onClick={() => openFull({ view: "clipboard" })}
                >
                  <span>查看</span>
                </button>
              )}
            </div>
          )}
        </section>
      </div>

      {/* Footer Actions */}
      <footer className="mini-footer flex h-[40px] shrink-0 items-center justify-between gap-2 px-3">
        <button
          type="button"
          className="native-btn native-btn-sm flex-1 justify-center"
          onClick={() => openFull()}
        >
          <Maximize2 size={11} className="text-blue-500" />
          <span>完整控制台</span>
        </button>

        <button
          type="button"
          className="native-btn native-btn-sm mini-ink-secondary px-2.5"
          onClick={() => openFull({ action: "updates" })}
          title="检查应用更新"
        >
          <ArrowDownToLine size={11} />
          <span className="mono text-[11px]">v{appVersion}</span>
        </button>

        <button
          type="button"
          className="icon-btn mini-quit-btn h-[26px] w-[26px]"
          title="彻底退出 MeshDesk"
          onClick={() => {
            if (!isTauri) {
              toast("预览模式：在桌面端将彻底停止后台并退出 MeshDesk", "info");
              return;
            }
            void api.quitApp();
          }}
        >
          <Power size={13} />
        </button>
      </footer>
    </div>
  );
}
