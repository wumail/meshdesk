import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowLeftRight,
  CheckCircle2,
  ClipboardCopy,
  ClipboardPaste,
  Copy,
  File as FileIcon,
  FileText,
  FolderOpen,
  Hash,
  Image as ImageIcon,
  Loader2,
  Pause,
  Search,
  Send,
  ShieldCheck,
  Trash2,
  Upload,
  X,
  XCircle,
} from "lucide-react";
import type { ClipboardItem, ClipboardSyncMode, FileMeta } from "../types/mesh";
import type { DesktopPageProps } from "../lib/views";
import { api, isTauri, listenFileDrop } from "../lib/ipc";
import {
  basename,
  clipboardModeLabel,
  cn,
  copyPngBase64,
  copyText,
  formatBytes,
  relativeTime,
  shortSha,
} from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { OsIcon } from "../components/NodeVisuals";
import { EmptyState, Meter, StatusDot } from "../components/ui";

type HistoryFilter = "all" | "text" | "code" | "image";

interface SelectedFile {
  path: string;
  name: string;
  size: number;
  file?: File;
}

function isCode(item: ClipboardItem): boolean {
  if (item.content.kind !== "text") return false;
  const text = item.content.text;
  return (
    text.includes("\n") ||
    /^(const|let|function|class|import|export|def|fn |use |#include|package |\{|\[)/.test(text.trim()) ||
    /=>|::|;\s*$|\$ |sudo |npm |cargo |git |journalctl /.test(text)
  );
}

function itemText(item: ClipboardItem): string {
  return item.content.kind === "text" ? item.content.text : "";
}

export function ClipboardTransferPage(_props: DesktopPageProps) {
  const { snapshot, execute, toast, selectedNodeId, setSelectedNodeId } = useMesh();
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState<HistoryFilter>("all");
  const [originFilter, setOriginFilter] = useState<string>(selectedNodeId ?? "all");
  const [selectedItemId, setSelectedItemId] = useState<string | null>(null);
  const [composer, setComposer] = useState("");
  const [targets, setTargets] = useState<string[]>([]);
  const [files, setFiles] = useState<SelectedFile[]>([]);
  const [dragOver, setDragOver] = useState(false);
  const [sending, setSending] = useState(false);
  const inputRef = useRef<HTMLInputElement | null>(null);

  const nodes = snapshot?.nodes ?? [];
  const nodeKey = nodes.map((node) => node.node_id).join("|");
  const remoteNodes = nodes.filter((node) => !node.is_local);

  useEffect(() => {
    setOriginFilter(selectedNodeId ?? "all");
  }, [selectedNodeId]);

  useEffect(() => {
    const ids = nodes.filter((node) => !node.is_local).map((node) => node.node_id);
    setTargets((prev) => {
      const kept = prev.filter((id) => ids.includes(id));
      const added = ids.filter((id) => !prev.includes(id));
      const next = [...kept, ...added];
      if (selectedNodeId && ids.includes(selectedNodeId) && !next.includes(selectedNodeId)) {
        next.push(selectedNodeId);
      }
      return next;
    });
  }, [nodeKey, selectedNodeId]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void listenFileDrop((paths) => {
      if (cancelled) return;
      const next = paths.map((path) => ({ path, name: basename(path), size: 0 }));
      setFiles((prev) => {
        const existing = new Set(prev.map((file) => file.path));
        return [...prev, ...next.filter((file) => !existing.has(file.path))];
      });
      toast(`已接收 ${paths.length} 个拖入文件`, "info");
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [toast]);

  const history = snapshot?.clipboard_history ?? [];
  const filteredHistory = useMemo(
    () =>
      history.filter((item) => {
        if (originFilter !== "all" && item.origin_node !== originFilter) return false;
        if (filter === "image" && item.content.kind !== "image_png") return false;
        if (filter === "text" && (item.content.kind !== "text" || isCode(item))) return false;
        if (filter === "code" && !isCode(item)) return false;
        if (!search.trim()) return true;
        const haystack = `${item.origin_name} ${itemText(item)} ${item.sha256}`.toLowerCase();
        return haystack.includes(search.trim().toLowerCase());
      }),
    [history, originFilter, filter, search],
  );

  const historyKey = filteredHistory.map((item) => item.id).join("|");
  useEffect(() => {
    setSelectedItemId((prev) =>
      prev && filteredHistory.some((item) => item.id === prev)
        ? prev
        : (filteredHistory[0]?.id ?? null),
    );
  }, [historyKey]);

  if (!snapshot) return null;

  const selectedNode = nodes.find((node) => node.node_id === selectedNodeId) ?? nodes[0];
  const selectedItem = history.find((item) => item.id === selectedItemId) ?? null;
  const activeTransfers = snapshot.transfers.filter(
    (transfer) => transfer.status === "in_progress" || transfer.status === "pending",
  );

  const addFiles = (incoming: File[]) => {
    const next = incoming.map((file) => ({
      path: file.name,
      name: file.name,
      size: file.size,
      file,
    }));
    setFiles((prev) => {
      const existing = new Set(prev.map((file) => file.path));
      return [...prev, ...next.filter((file) => !existing.has(file.path))];
    });
  };

  const onDrop = (event: React.DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setDragOver(false);
    const dropped = Array.from(event.dataTransfer.files ?? []);
    if (dropped.length > 0) addFiles(dropped);
  };

  const toggleTarget = (nodeId: string) => {
    setTargets((prev) =>
      prev.includes(nodeId) ? prev.filter((id) => id !== nodeId) : [...prev, nodeId],
    );
  };

  const sendFiles = async () => {
    if (files.length === 0) {
      toast("请先选择要传输的文件", "error");
      return;
    }
    if (targets.length === 0) {
      toast("请至少选择一个目标节点", "error");
      return;
    }
    setSending(true);
    const meta: FileMeta[] = files.map((file) => ({
      path: file.path,
      name: file.name,
      size: file.size,
    }));
    const result = await execute(
      () => api.sendFiles(targets, files.map((file) => file.path), meta),
      { success: `已向 ${targets.length} 个节点发送 ${files.length} 个文件` },
    );
    setSending(false);
    if (result) setFiles([]);
  };

  const pushText = async (text: string) => {
    if (!text.trim()) {
      toast("剪贴板内容为空", "error");
      return;
    }
    await execute(() => api.pushClipboardItem(text), {
      success: "剪贴板内容已同步到全网在线节点",
    });
  };

  const copyItem = async (item: ClipboardItem) => {
    if (item.content.kind === "text") {
      const ok = await copyText(item.content.text);
      toast(ok ? "已复制到本机剪贴板" : "复制失败：未授予剪贴板权限", ok ? "success" : "error");
      return;
    }
    const ok = await copyPngBase64(item.content.png_base64);
    if (ok) {
      toast("PNG 图片已复制到本机剪贴板", "success");
      return;
    }
    const anchor = document.createElement("a");
    anchor.href = `data:image/png;base64,${item.content.png_base64}`;
    anchor.download = `meshdesk-clipboard-${item.id}.png`;
    anchor.click();
    toast("浏览器不支持直接写入图片，已导出 PNG", "info");
  };

  const readLocalClipboard = async () => {
    try {
      const text = await navigator.clipboard.readText();
      setComposer(text);
      toast("已读取本机剪贴板", "success");
    } catch {
      toast("无法读取本机剪贴板，请手动粘贴", "error");
    }
  };

  return (
    <div className="flex h-full min-h-0 w-full overflow-hidden">
      {/* Left History Sidebar */}
      <aside className="flex w-[312px] shrink-0 flex-col border-r border-hairline bg-sidebar">
        <div className="pane-head">
          <span className="text-[12.5px] font-semibold text-slate-200">剪贴板历史</span>
          <span className="native-badge">{history.length} 条</span>
        </div>

        {/* Node sync mode */}
        <div className="border-b border-hairline p-2.5">
          <div className="inspector-card space-y-2 p-2.5">
            <div className="flex items-center gap-2">
              <span className="text-[11.5px] text-[#8f97a6]">节点同步</span>
              <select
                className="native-select h-[26px] min-w-0 flex-1 text-[11.5px]"
                value={selectedNode?.node_id ?? ""}
                onChange={(event) => setSelectedNodeId(event.target.value)}
              >
                {nodes.map((node) => (
                  <option key={node.node_id} value={node.node_id}>
                    {node.name}
                  </option>
                ))}
              </select>
              <StatusDot status={selectedNode?.status ?? "offline"} />
            </div>

            <div className="seg w-full">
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
                  className={cn(
                    "seg-btn flex-1 text-[11.5px]",
                    selectedNode?.clipboard_mode === mode && "seg-btn-active",
                    selectedNode?.status !== "online" && "opacity-40",
                  )}
                  disabled={!selectedNode || selectedNode.status !== "online"}
                  onClick={() =>
                    selectedNode &&
                    void execute(() => api.setClipboardMode(selectedNode.node_id, mode), {
                      success: `${selectedNode.name} 剪贴板 → ${clipboardModeLabel(mode)}`,
                    })
                  }
                >
                  <Icon size={11} />
                  <span>{label}</span>
                </button>
              ))}
            </div>
          </div>
        </div>

        {/* Search & Filters */}
        <div className="space-y-2 border-b border-hairline p-2.5">
          <div className="relative">
            <Search size={13} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-[#727a8a]" />
            <input
              className="native-input h-[28px] pl-8 text-[12px]"
              placeholder="搜索内容、来源节点或 SHA…"
              value={search}
              onChange={(event) => setSearch(event.target.value)}
            />
          </div>

          <div className="seg w-full">
            {(
              [
                ["all", "全部"],
                ["text", "文本"],
                ["code", "代码"],
                ["image", "图片"],
              ] as Array<[HistoryFilter, string]>
            ).map(([key, label]) => (
              <button
                key={key}
                type="button"
                className={cn("seg-btn flex-1 px-0 text-[11.5px]", filter === key && "seg-btn-active")}
                onClick={() => setFilter(key)}
              >
                {label}
              </button>
            ))}
          </div>

          {originFilter !== "all" ? (
            <div className="flex items-center justify-between rounded-md border border-blue-400/25 bg-blue-500/10 px-2 py-1 text-[11px] text-blue-200">
              <span className="truncate">
                仅看来源：{nodes.find((n) => n.node_id === originFilter)?.name ?? originFilter}
              </span>
              <button
                type="button"
                className="ml-2 text-blue-200/80 hover:text-white"
                onClick={() => setOriginFilter("all")}
              >
                <X size={12} />
              </button>
            </div>
          ) : null}
        </div>

        {/* History Items */}
        <div className="min-h-0 flex-1 space-y-1 overflow-y-auto scroll-thin p-2">
          {filteredHistory.length === 0 ? (
            <EmptyState
              compact
              icon={<ClipboardPaste size={16} />}
              title="没有匹配的剪贴板记录"
              description="尝试清空搜索词，或在下方快速推送一段内容。"
            />
          ) : (
            filteredHistory.map((item) => {
              const code = isCode(item);
              const active = item.id === selectedItemId;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setSelectedItemId(item.id)}
                  className={cn(
                    "flex w-full items-start gap-2.5 rounded-lg border px-2.5 py-2 text-left transition",
                    active
                      ? "border-blue-400/35 bg-blue-500/[0.12] shadow-[inset_0_1px_0_rgba(255,255,255,0.06)]"
                      : "border-transparent hover:border-white/[0.06] hover:bg-white/[0.04]",
                  )}
                >
                  {item.content.kind === "image_png" ? (
                    <img
                      src={`data:image/png;base64,${item.content.png_base64}`}
                      alt="thumbnail"
                      className="mt-0.5 h-8 w-10 shrink-0 rounded border border-white/12 bg-[#0d0f13] object-cover"
                    />
                  ) : (
                    <span
                      className={cn(
                        "mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-md border",
                        code
                          ? "border-cyan-400/25 bg-cyan-500/10 text-cyan-300"
                          : "border-white/10 bg-white/[0.04] text-[#8f97a6]",
                      )}
                    >
                      <FileText size={13} />
                    </span>
                  )}

                  <div className="min-w-0 flex-1">
                    <div className="flex items-start justify-between gap-2">
                      <p
                        className={cn(
                          "line-clamp-2 text-[12px] leading-snug",
                          active ? "font-medium text-white" : "text-slate-200",
                        )}
                      >
                        {item.content.kind === "image_png"
                          ? `PNG 图像 (${item.content.width}×${item.content.height})`
                          : item.content.text.trim() || "(空文本)"}
                      </p>
                    </div>
                    <div className="mono mt-1.5 flex items-center gap-1.5 text-[10.5px] text-[#7d8696]">
                      <span className="truncate">{item.origin_name}</span>
                      <span className="text-white/20">·</span>
                      <span>
                        {item.content.kind === "image_png" ? "PNG" : code ? "CODE" : "TEXT"}
                      </span>
                      <span className="ml-auto shrink-0">{relativeTime(item.created_at)}</span>
                    </div>
                  </div>
                </button>
              );
            })
          )}
        </div>
      </aside>

      {/* Right Main Pane */}
      <section className="flex min-w-0 flex-1 flex-col">
        {/* Top: Clipboard Preview + Composer */}
        <div className="flex min-h-0 flex-1 flex-col">
          <div className="pane-head">
            <span className="flex min-w-0 items-center gap-2">
              <ClipboardCopy size={14} className="text-blue-400" />
              <span className="text-[12.5px] font-semibold text-slate-200">内容预览</span>
            </span>
            {selectedItem ? (
              <div className="flex items-center gap-2">
                <span className="native-badge">{selectedItem.origin_name}</span>
                <button
                  type="button"
                  className="native-badge cursor-default hover:border-white/20"
                  title="点击复制 SHA-256"
                  onClick={async () => {
                    const ok = await copyText(selectedItem.sha256);
                    toast(ok ? "SHA-256 已复制" : "复制失败", ok ? "success" : "error");
                  }}
                >
                  <Hash size={10} />
                  {shortSha(selectedItem.sha256, 12)}
                </button>
              </div>
            ) : null}
          </div>

          <div className="min-h-0 flex-1 overflow-auto scroll-thin bg-[#0b0d11] p-4">
            {!selectedItem ? (
              <EmptyState
                icon={<ClipboardPaste size={18} />}
                title="选择一条剪贴板记录"
                description="从左侧列表选择跨设备捕获的文本、代码片段或 PNG 截图。"
              />
            ) : selectedItem.content.kind === "text" ? (
              <pre className="select-text min-h-full whitespace-pre-wrap break-words rounded-lg border border-white/[0.08] bg-[#13161c] p-4 font-mono text-[12px] leading-relaxed text-slate-200">
                {selectedItem.content.text}
              </pre>
            ) : (
              <div className="flex h-full flex-col items-center justify-center gap-3">
                <div className="hatch max-h-[calc(100%-32px)] overflow-hidden rounded-lg border border-white/12 p-2 shadow-2xl">
                  <img
                    src={`data:image/png;base64,${selectedItem.content.png_base64}`}
                    alt={`${selectedItem.origin_name} clipboard PNG`}
                    className="max-h-full max-w-full rounded object-contain"
                  />
                </div>
                <span className="native-badge">
                  <ImageIcon size={11} />
                  {selectedItem.content.width}×{selectedItem.content.height} PNG ·{" "}
                  {Math.round((selectedItem.content.png_base64.length * 3) / 4 / 1024)} KB
                </span>
              </div>
            )}
          </div>

          {/* Quick Push & Actions Bar */}
          <div className="flex h-[46px] shrink-0 items-center gap-2 border-t border-hairline bg-sidebar px-3.5">
            <button
              type="button"
              className="native-btn native-btn-sm"
              disabled={!selectedItem}
              onClick={() => selectedItem && void copyItem(selectedItem)}
            >
              <Copy size={12} />
              <span>复制</span>
            </button>
            <button
              type="button"
              className="native-btn native-btn-sm native-btn-primary"
              disabled={!selectedItem || selectedItem.content.kind !== "text"}
              onClick={() => selectedItem && void pushText(itemText(selectedItem))}
            >
              <Send size={12} />
              <span>推送到全网</span>
            </button>
            <span className="mx-1 h-4 w-px bg-white/10" />
            <input
              className="native-input h-[30px] min-w-0 flex-1 pr-3"
              placeholder="系统剪贴板已自动同步（可选：在此临时手发一条文本…）"
              value={composer}
              onChange={(event) => setComposer(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && composer.trim()) {
                  void pushText(composer);
                  setComposer("");
                }
              }}
            />
            <button
              type="button"
              className="icon-btn"
              title="从本机剪贴板读取"
              onClick={() => void readLocalClipboard()}
            >
              <ClipboardPaste size={14} />
            </button>
            <button
              type="button"
              className="native-btn native-btn-sm"
              disabled={!composer.trim()}
              onClick={async () => {
                await pushText(composer);
                setComposer("");
              }}
            >
              <Send size={12} />
              <span>推送</span>
            </button>
          </div>
        </div>

        {/* Bottom: Balanced File Direct Transfer Dock */}
        <div className="flex h-[248px] shrink-0 flex-col border-t border-hairline bg-sidebar">
          <div className="pane-head">
            <span className="flex items-center gap-2">
              <Upload size={14} className="text-blue-400" />
              <span className="text-[12.5px] font-semibold text-slate-200">点对点文件直传</span>
            </span>
            <div className="flex items-center gap-2">
              <span className="mono text-[11px] text-[#7d8696]">
                {activeTransfers.length} 进行中 · 共 {snapshot.transfers.length} 条记录
              </span>
              <button
                type="button"
                className="native-btn native-btn-xs"
                title="打开默认文件接收目录"
                onClick={() =>
                  isTauri
                    ? void api.revealPath().catch((err) => toast(`打开目录失败：${String(err)}`, "error"))
                    : toast("预览模式：在桌面端将打开 Finder / 资源管理器接收目录", "info")
                }
              >
                <FolderOpen size={11} />
                <span>接收目录</span>
              </button>
            </div>
          </div>

          <div className="grid min-h-0 flex-1 grid-cols-[1.05fr_1fr]">
            {/* Left Dropzone & Targets */}
            <div className="flex min-h-0 flex-col gap-2.5 border-r border-hairline p-3">
              <div className="flex max-h-[34px] flex-wrap items-center gap-1.5 overflow-y-auto scroll-thin">
                <span className="panel-label mr-1">目标</span>
                {remoteNodes.map((node) => {
                  const checked = targets.includes(node.node_id);
                  return (
                    <button
                      key={node.node_id}
                      type="button"
                      disabled={node.status !== "online"}
                      onClick={() => toggleTarget(node.node_id)}
                      className={cn(
                        "flex h-[24px] items-center gap-1.5 rounded-md border px-2 text-[11.5px] font-medium transition",
                        checked
                          ? "border-blue-400/45 bg-blue-500/18 text-blue-100"
                          : "border-white/10 bg-[#0d0f13] text-[#8f97a6] hover:text-slate-200",
                        node.status !== "online" && "opacity-40",
                      )}
                    >
                      <OsIcon os={node.os} size={11} />
                      <span>{node.name}</span>
                    </button>
                  );
                })}
                {remoteNodes.length === 0 ? (
                  <span className="text-[11.5px] text-[#7d8696]">暂无远端在线节点</span>
                ) : null}
              </div>

              <div
                role="button"
                tabIndex={0}
                onClick={() => inputRef.current?.click()}
                onKeyDown={(event) => {
                  if (event.key === "Enter" || event.key === " ") inputRef.current?.click();
                }}
                onDragOver={(event) => {
                  event.preventDefault();
                  setDragOver(true);
                }}
                onDragLeave={() => setDragOver(false)}
                onDrop={onDrop}
                className={cn(
                  "flex h-[62px] shrink-0 cursor-pointer items-center justify-center gap-2.5 rounded-lg border border-dashed text-center transition",
                  dragOver
                    ? "border-blue-400/70 bg-blue-500/[0.1]"
                    : "border-white/14 bg-[#0d0f13] hover:border-blue-400/40 hover:bg-[#101319]",
                )}
              >
                <FileIcon size={16} className={dragOver ? "text-blue-400" : "text-[#8f97a6]"} />
                <div className="text-left">
                  <p className="text-[12px] font-medium text-slate-200">
                    {dragOver ? "松开以添加文件" : "拖拽文件至此，或点击浏览选择"}
                  </p>
                  <p className="mono text-[10.5px] text-[#7d8696]">
                    TLS 加密直传 · SHA-256 端到端校验{isTauri ? "" : " · Web 预览模式"}
                  </p>
                </div>
              </div>
              <input
                ref={inputRef}
                type="file"
                multiple
                className="hidden"
                onChange={(event) => {
                  addFiles(Array.from(event.target.files ?? []));
                  event.target.value = "";
                }}
              />

              <div className="min-h-0 flex-1 overflow-y-auto scroll-thin">
                {files.length > 0 ? (
                  <div className="space-y-1">
                    {files.map((file) => (
                      <div
                        key={file.path}
                        className="flex items-center gap-2 rounded-md border border-white/[0.06] bg-[#101319] px-2 py-1"
                      >
                        <FileText size={12} className="shrink-0 text-blue-400" />
                        <span className="min-w-0 flex-1 truncate text-[11.5px] text-slate-200">
                          {file.name}
                        </span>
                        <span className="mono shrink-0 text-[10.5px] text-[#7d8696]">
                          {file.size > 0 ? formatBytes(file.size, 0) : "—"}
                        </span>
                        <button
                          type="button"
                          className="text-[#7d8696] hover:text-red-300"
                          onClick={() =>
                            setFiles((prev) => prev.filter((item) => item.path !== file.path))
                          }
                        >
                          <Trash2 size={12} />
                        </button>
                      </div>
                    ))}
                  </div>
                ) : null}
              </div>

              <button
                type="button"
                className="native-btn native-btn-sm native-btn-primary w-full"
                disabled={sending || files.length === 0 || targets.length === 0}
                onClick={() => void sendFiles()}
              >
                {sending ? <Loader2 size={12} className="spin" /> : <Upload size={12} />}
            <span>
              {files.length > 0
                ? `发送 ${files.length} 个文件到 ${targets.length} 个节点`
                : `选择文件发送到 ${targets.length} 个节点`}
            </span>
              </button>
            </div>

            {/* Right Transfer Queue */}
            <div className="min-h-0 overflow-y-auto scroll-thin p-3">
              {snapshot.transfers.length === 0 ? (
                <div className="flex h-full items-center justify-center">
                  <p className="text-[12px] text-[#7d8696]">暂无文件传输记录</p>
                </div>
              ) : (
                <div className="space-y-2">
                  {snapshot.transfers.slice(0, 14).map((transfer) => {
                    const progress =
                      transfer.size_bytes > 0
                        ? Math.min(100, (transfer.transferred_bytes / transfer.size_bytes) * 100)
                        : 0;
                    const targetNames = transfer.target_nodes
                      .map((id) => nodes.find((node) => node.node_id === id)?.name ?? id)
                      .join(" · ");
                    return (
                      <div
                        key={transfer.id}
                        className="rounded-lg border border-white/[0.07] bg-[#101319] p-2.5"
                      >
                        <div className="flex items-center gap-2">
                          {transfer.status === "completed" ? (
                            <CheckCircle2 size={13} className="shrink-0 text-emerald-400" />
                          ) : transfer.status === "failed" ? (
                            <XCircle size={13} className="shrink-0 text-red-400" />
                          ) : (
                            <Loader2 size={13} className="spin shrink-0 text-blue-400" />
                          )}
                          <span className="min-w-0 flex-1 truncate text-[12px] font-medium text-slate-200">
                            {transfer.filename}
                          </span>
                          <span className="mono shrink-0 text-[11px] font-medium text-[#a3aab8]">
                            {Math.round(progress)}%
                          </span>
                        </div>
                        <Meter
                          value={progress}
                          tone={
                            transfer.status === "failed"
                              ? "rose"
                              : transfer.status === "completed"
                                ? "teal"
                                : "blue"
                          }
                          className="mt-2 h-[4px]"
                        />
                        <div className="mono mt-1.5 flex items-center justify-between gap-2 text-[10.5px] text-[#7d8696]">
                          <span className="truncate">
                            {formatBytes(transfer.transferred_bytes)} /{" "}
                            {formatBytes(transfer.size_bytes)} → {targetNames}
                          </span>
                          <span className="shrink-0">
                            {transfer.status === "completed" ? (
                              <span className="flex items-center gap-1.5 text-emerald-400/90">
                                <span className="flex items-center gap-1">
                                  <ShieldCheck size={11} />
                                  {shortSha(transfer.sha256, 8)}
                                </span>
                                <button
                                  type="button"
                                  className="inline-flex items-center gap-0.5 rounded px-1 py-0.5 text-[10px] text-blue-300 transition hover:bg-blue-500/15"
                                  title={transfer.saved_path ? `在访达 / 资源管理器中显示 ${transfer.saved_path}` : "打开接收目录"}
                                  onClick={() =>
                                    isTauri
                                      ? void api
                                          .revealPath(transfer.saved_path ?? undefined)
                                          .catch((err) => toast(`打开位置失败：${String(err)}`, "error"))
                                      : toast("预览模式：将打开文件所在位置", "info")
                                  }
                                >
                                  <FolderOpen size={10} />
                                  <span>打开位置</span>
                                </button>
                              </span>
                            ) : (
                              transfer.status
                            )}
                          </span>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </div>
        </div>
      </section>
    </div>
  );
}
