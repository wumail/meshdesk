import { useEffect, useState } from "react";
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
  Send,
  ShieldAlert,
  SquareTerminal,
  X,
} from "lucide-react";
import type { ClipboardSyncMode } from "../types/mesh";
import { api, isTauri, type RuntimeStats } from "../lib/ipc";
import { APP_VERSION } from "../lib/updater";
import { clipboardModeLabel, cn, copyText, osLabel } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { BrandMark } from "../components/BrandMark";
import { NodeGlyph } from "../components/NodeVisuals";
import { Switch } from "../components/ui";

export function MiniControlCenter() {
  const { snapshot, loading, execute, toast } = useMesh();
  const [stats, setStats] = useState<RuntimeStats | null>(null);
  const [pinned, setPinned] = useState(false);
  const [clipInput, setClipInput] = useState("");

  useEffect(() => {
    document.title = "MeshDesk · 轻量控制台";
  }, []);

  useEffect(() => {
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
    const timer = window.setInterval(poll, 8_000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, []);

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
      <div className="flex h-screen w-screen flex-col items-center justify-center bg-[#0d0f13]">
        <Loader2 size={18} className="spin text-blue-400" />
        <p className="mono mt-2 text-[11px] text-[#7d8696]">连接 Mesh 控制平面…</p>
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

  const pushQuickClip = async () => {
    const text = clipInput.trim();
    if (!text) return;
    await execute(() => api.pushClipboardItem(text), {
      success: "已推送至全网剪贴板",
    });
    setClipInput("");
  };

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-[#0d0f13] text-[#f0f2f6] select-none">
      {/* Compact Draggable Titlebar */}
      <header
        data-tauri-drag-region
        className="flex h-[44px] shrink-0 items-center justify-between border-b border-hairline bg-gradient-to-b from-[#171b23] to-[#13161c] px-3"
      >
        <div className="flex min-w-0 items-center gap-2" data-tauri-drag-region>
          <BrandMark size={22} />
          <span className="text-[12.5px] font-semibold tracking-tight text-slate-100">
            MeshDesk
          </span>
          <span className="mono inline-flex h-[19px] items-center gap-1 rounded-full border border-emerald-500/30 bg-emerald-500/12 px-2 text-[10.5px] text-emerald-300">
            <span className="h-1.5 w-1.5 rounded-full bg-emerald-400" />
            轻量 {stats ? `${Math.round(stats.processRssMb)} MB` : "模式"}
          </span>
        </div>

        <div className="flex shrink-0 items-center gap-1">
          <button
            type="button"
            className={cn(
              "icon-btn h-6 w-6",
              pinned && "border-blue-400/40 bg-blue-500/18 text-blue-200",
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
            title="收起至托盘（释放 Mini 界面内存）"
          >
            <X size={13} />
          </button>
        </div>
      </header>

      {/* Scrollable Body */}
      <div className="flex min-h-0 flex-1 flex-col gap-2.5 overflow-y-auto scroll-thin p-2.5">
        {/* Hero KVM Card */}
        <section
          className={cn(
            "rounded-xl border p-3 transition",
            snapshot.kvm_enabled
              ? "border-emerald-500/30 bg-gradient-to-b from-[#13221d] to-[#11161b] shadow-[inset_0_1px_0_rgba(255,255,255,0.06)]"
              : "border-white/[0.08] bg-[#151922]",
          )}
        >
          <div className="flex items-center justify-between gap-2">
            <div className="flex min-w-0 items-center gap-2">
              <span
                className={cn(
                  "flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border",
                  snapshot.kvm_enabled
                    ? "border-emerald-400/35 bg-emerald-500/15 text-emerald-300"
                    : "border-white/10 bg-[#1a1f29] text-[#7d8696]",
                )}
              >
                <Crosshair size={14} />
              </span>
              <div className="min-w-0">
                <div className="flex items-center gap-1.5">
                  <span className="text-[11px] font-medium text-[#8f97a6]">KVM 跨屏焦点</span>
                  <span className="mono text-[10.5px] text-emerald-300/90">
                    {onlineCount}/{nodes.length} 在线
                  </span>
                </div>
                <div className="mt-0.5 flex items-center gap-1.5">
                  <span className="truncate text-[13.5px] font-semibold text-white">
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

          <div className="mt-2.5 flex items-center justify-between gap-2 border-t border-white/[0.07] pt-2">
            <span className="mono text-[10.5px] text-[#7d8696]">快捷键 1-9 切焦点 · Esc 收起</span>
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
        <section className="inspector-card flex min-h-0 flex-1 flex-col gap-2 p-2.5">
          <div className="flex items-center justify-between px-0.5">
            <span className="panel-label">设备切换与远程终端</span>
            <button
              type="button"
              className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] font-medium text-blue-300 transition hover:bg-blue-500/12"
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

              return (
                <div
                  key={node.node_id}
                  role="button"
                  tabIndex={0}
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
                    "group flex items-center gap-2.5 rounded-lg border px-2.5 py-2 text-left transition",
                    isFocused && snapshot.kvm_enabled
                      ? "border-emerald-500/40 bg-emerald-500/[0.1]"
                      : isFocused
                        ? "border-blue-400/35 bg-blue-500/[0.08]"
                        : "border-white/[0.06] bg-[#11141b] hover:border-white/14 hover:bg-[#161a24]",
                    !online && "opacity-55",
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
                      <span className="truncate text-[12px] font-medium text-slate-100">
                        {node.name}
                      </span>
                      {node.is_local ? (
                        <span className="rounded bg-white/10 px-1 py-0.5 text-[9.5px] leading-none text-slate-300">
                          本机
                        </span>
                      ) : null}
                      {slot ? (
                        <span className="mono ml-auto text-[10px] text-[#7d8696]">⌥{slot}</span>
                      ) : null}
                    </div>
                    <div className="mono mt-0.5 flex items-center gap-2 text-[10.5px] text-[#7d8696]">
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

                  {online ? (
                    <button
                      type="button"
                      className="icon-btn h-6 w-6 shrink-0 text-[#8f97a6] hover:text-white"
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

        {/* Quick Clipboard Sync & Broadcast */}
        <section className="inspector-card space-y-2 p-2.5">
          <div className="flex items-center justify-between gap-2">
            <span className="panel-label flex items-center gap-1.5">
              <ClipboardCopy size={11} className="text-blue-400" />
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
                    local?.clipboard_mode === mode && "seg-btn-active",
                  )}
                >
                  <Icon size={10} />
                  <span>{label}</span>
                </button>
              ))}
            </div>
          </div>

          {latestClip ? (
            <div className="flex items-center gap-2 rounded-md border border-white/[0.06] bg-[#0e1016] px-2 py-1.5">
              <span className="mono min-w-0 flex-1 truncate text-[11px] text-slate-300">
                {latestClip.content.kind === "image_png"
                  ? `[PNG ${latestClip.content.width}×${latestClip.content.height}] · ${latestClip.origin_name}`
                  : latestClip.content.text.replace(/\s+/g, " ").trim()}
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
              ) : null}
            </div>
          ) : null}

          <div className="flex items-center gap-1.5">
            <input
              className="native-input h-[28px] min-w-0 flex-1 text-[11.5px]"
              placeholder="输入文本并回车广播到全网…"
              value={clipInput}
              onChange={(event) => setClipInput(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  void pushQuickClip();
                }
              }}
            />
            <button
              type="button"
              className="native-btn native-btn-sm native-btn-primary h-[28px] px-2.5"
              disabled={!clipInput.trim()}
              onClick={() => void pushQuickClip()}
            >
              <Send size={11} />
            </button>
          </div>
        </section>
      </div>

      {/* Footer Actions */}
      <footer className="flex h-[40px] shrink-0 items-center justify-between gap-2 border-t border-hairline bg-[#11141b] px-3">
        <button
          type="button"
          className="native-btn native-btn-sm flex-1 justify-center"
          onClick={() => openFull()}
        >
          <Maximize2 size={11} className="text-blue-400" />
          <span>完整控制台</span>
        </button>

        <button
          type="button"
          className="native-btn native-btn-sm px-2.5 text-[#a3aab8]"
          onClick={() => openFull({ action: "updates" })}
          title="检查应用更新"
        >
          <ArrowDownToLine size={11} />
          <span className="mono text-[11px]">v{APP_VERSION}</span>
        </button>

        <button
          type="button"
          className="icon-btn h-[26px] w-[26px] hover:border-red-400/30 hover:bg-red-500/12 hover:text-red-300"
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
