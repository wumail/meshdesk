import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowLeftRight,
  CheckCircle2,
  ClipboardCopy,
  ClipboardPaste,
  Clock3,
  Copy,
  File as FileIcon,
  FileText,
  Hash,
  Image as ImageIcon,
  Loader2,
  Pause,
  RefreshCw,
  Search,
  Send,
  ShieldCheck,
  Trash2,
  Upload,
  XCircle,
} from "lucide-react";
import type { ClipboardItem, ClipboardSyncMode, FileMeta } from "../types/mesh";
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
import { NodeGlyph, OsBadge } from "../components/NodeVisuals";
import { EmptyState, Meter, PageHeader, StatusDot } from "../components/ui";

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

export function ClipboardTransferPage() {
  const { snapshot, execute, toast } = useMesh();
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState<HistoryFilter>("all");
  const [composer, setComposer] = useState("");
  const [targets, setTargets] = useState<string[]>(() =>
    snapshot ? snapshot.nodes.filter((node) => !node.is_local).map((node) => node.node_id) : [],
  );
  const [files, setFiles] = useState<SelectedFile[]>([]);
  const [dragOver, setDragOver] = useState(false);
  const [sending, setSending] = useState(false);
  const inputRef = useRef<HTMLInputElement | null>(null);

  const nodeKey = snapshot?.nodes.map((node) => node.node_id).join("|") ?? "";

  useEffect(() => {
    if (!snapshot) return;
    const ids = snapshot.nodes.filter((node) => !node.is_local).map((node) => node.node_id);
    setTargets((prev) => {
      const kept = prev.filter((id) => ids.includes(id));
      const added = ids.filter((id) => !prev.includes(id));
      return [...kept, ...added];
    });
  }, [nodeKey]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void listenFileDrop((paths) => {
      if (cancelled) return;
      const next = paths.map((path) => ({
        path,
        name: basename(path),
        size: 0,
      }));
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

  if (!snapshot) return null;

  const local = snapshot.nodes.find((node) => node.node_id === snapshot.local_node_id);
  const remoteNodes = snapshot.nodes.filter((node) => !node.is_local);
  const activeTransfers = snapshot.transfers.filter(
    (transfer) => transfer.status === "in_progress" || transfer.status === "pending",
  );
  const syncedNodes = snapshot.nodes.filter((node) => node.clipboard_mode !== "paused").length;

  const filteredHistory = snapshot.clipboard_history.filter((item) => {
    if (filter === "image" && item.content.kind !== "image_png") return false;
    if (filter === "text" && (item.content.kind !== "text" || isCode(item))) return false;
    if (filter === "code" && !isCode(item)) return false;
    if (!search.trim()) return true;
    const haystack = `${item.origin_name} ${itemText(item)} ${item.sha256}`.toLowerCase();
    return haystack.includes(search.trim().toLowerCase());
  });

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
      toast("请先选择文件", "error");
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
      { success: `已开始向 ${targets.length} 个节点传输 ${files.length} 个文件 · send_files` },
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
      success: "剪贴板内容已推送到 Mesh · push_clipboard_item",
    });
  };

  const copyItem = async (item: ClipboardItem) => {
    if (item.content.kind === "text") {
      const ok = await copyText(item.content.text);
      toast(ok ? "已复制到本机剪贴板" : "复制失败：浏览器未授予剪贴板权限", ok ? "success" : "error");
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
    toast("浏览器不支持图片写入，已下载 PNG", "info");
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
    <div className="page-enter flex flex-col gap-4">
      <PageHeader
        eyebrow="03 · Clipboard & Files"
        title="多机剪贴板 & 文件直传"
        description="逐节点控制剪贴板同步方向，检索带来源与 SHA-256 的历史内容，并将文件以多目标并行方式直传到任意节点。"
        actions={
          <>
            <span className="badge h-[26px] border-teal-300/20 bg-teal-400/10 px-2.5 text-teal-200">
              {syncedNodes} NODES SYNCED
            </span>
            <span className="badge h-[26px] px-2.5">
              LAMPORT {snapshot.clipboard_history[0]?.lamport_ts ?? 0}
            </span>
          </>
        }
      />

      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        <Stat label="History items" value={String(snapshot.clipboard_history.length)} hint="mesh:clipboard" />
        <Stat label="Active transfers" value={String(activeTransfers.length)} hint="mesh:transfer" />
        <Stat
          label="Bytes in flight"
          value={formatBytes(
            activeTransfers.reduce((sum, transfer) => sum + transfer.transferred_bytes, 0),
          )}
          hint="live progress"
        />
        <Stat label="Local origin" value={local?.name ?? "—"} hint="push source" />
      </div>

      <section className="glass overflow-hidden rounded-2xl">
        <div className="flex items-center justify-between border-b border-white/[0.06] px-4 py-3">
          <div>
            <div className="panel-title mb-1">Per-node sync mode</div>
            <h3 className="text-[13px] font-semibold text-slate-100">节点剪贴板同步策略</h3>
          </div>
          <span className="font-mono text-[8.5px] uppercase tracking-[0.12em] text-slate-600">
            set_clipboard_mode
          </span>
        </div>
        <div className="grid gap-2.5 p-3 md:grid-cols-3">
          {snapshot.nodes.map((node) => {
            const unavailable = node.status !== "online";
            return (
              <div
                key={node.node_id}
                className={cn(
                  "rounded-xl border p-3 transition",
                  node.status === "isolated"
                    ? "border-amber-300/15 bg-amber-400/[0.03]"
                    : "border-white/[0.07] bg-white/[0.02]",
                )}
              >
                <div className="flex items-center gap-2.5">
                  <NodeGlyph os={node.os} local={node.is_local} size="sm" />
                  <div className="min-w-0 flex-1">
                    <p className="truncate text-[11.5px] font-medium text-slate-200">{node.name}</p>
                    <div className="mt-0.5 flex items-center gap-1.5">
                      <StatusDot status={node.status} />
                      <span className="font-mono text-[8px] uppercase tracking-[0.1em] text-slate-500">
                        {node.status} · {clipboardModeLabel(node.clipboard_mode)}
                      </span>
                    </div>
                  </div>
                  <OsBadge os={node.os} />
                </div>
                <div className="mt-2.5 grid grid-cols-3 gap-1">
                  {(
                    [
                      ["bidirectional", "双向同步", ArrowLeftRight],
                      ["send_only", "仅发不收", Send],
                      ["paused", "暂停", Pause],
                    ] as Array<[ClipboardSyncMode, string, typeof Send]>
                  ).map(([mode, label, Icon]) => (
                    <button
                      key={mode}
                      type="button"
                      disabled={unavailable}
                      className={cn(
                        "flex h-[28px] items-center justify-center gap-1 rounded-md border text-[9.5px] transition",
                        node.clipboard_mode === mode
                          ? "border-teal-300/35 bg-teal-400/12 text-teal-100"
                          : "border-white/[0.07] bg-black/20 text-slate-500 hover:text-slate-300",
                        unavailable && "opacity-40",
                      )}
                      onClick={() =>
                        void execute(() => api.setClipboardMode(node.node_id, mode), {
                          success: `${node.name} 剪贴板模式 → ${label}`,
                        })
                      }
                    >
                      <Icon size={10} />
                      {label}
                    </button>
                  ))}
                </div>
              </div>
            );
          })}
        </div>
      </section>

      <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_380px]">
        <section className="glass flex min-w-0 flex-col overflow-hidden rounded-2xl">
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-white/[0.06] px-4 py-3">
            <div>
              <div className="panel-title mb-1">Clipboard history</div>
              <h3 className="text-[13px] font-semibold text-slate-100">可检索剪贴板历史</h3>
            </div>
            <div className="relative w-full max-w-[260px]">
              <Search size={12} className="absolute left-2.5 top-1/2 -translate-y-1/2 text-slate-600" />
              <input
                className="field h-[31px] pl-8 text-[11.5px]"
                placeholder="搜索文本 / 来源 / SHA…"
                value={search}
                onChange={(event) => setSearch(event.target.value)}
              />
            </div>
          </div>

          <div className="flex flex-wrap items-center gap-1.5 border-b border-white/[0.05] px-4 py-2">
            {(
              [
                ["all", "全部", snapshot.clipboard_history.length],
                ["text", "文本", snapshot.clipboard_history.filter((item) => item.content.kind === "text" && !isCode(item)).length],
                ["code", "代码", snapshot.clipboard_history.filter((item) => isCode(item)).length],
                ["image", "图片", snapshot.clipboard_history.filter((item) => item.content.kind === "image_png").length],
              ] as Array<[HistoryFilter, string, number]>
            ).map(([key, label, count]) => (
              <button
                key={key}
                type="button"
                className={cn("seg-btn", filter === key && "seg-btn-active")}
                onClick={() => setFilter(key)}
              >
                {label}
                <span className="ml-1 font-mono text-[8px] opacity-60">{count}</span>
              </button>
            ))}
            <span className="ml-auto font-mono text-[8.5px] text-slate-600">
              {filteredHistory.length} shown
            </span>
          </div>

          <div className="max-h-[660px] flex-1 space-y-2.5 overflow-y-auto scroll-thin p-3">
            {filteredHistory.length === 0 ? (
              <EmptyState
                icon={<ClipboardPaste size={18} />}
                title="没有匹配的剪贴板记录"
                description="调整搜索词或过滤器，或在右侧输入内容推送到 Mesh。"
                compact
              />
            ) : (
              filteredHistory.map((item) => {
                const code = isCode(item);
                return (
                  <article
                    key={item.id}
                    className="group rounded-xl border border-white/[0.07] bg-white/[0.018] p-3 transition hover:border-white/[0.13] hover:bg-white/[0.028]"
                  >
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="badge border-indigo-300/20 bg-indigo-400/10 text-indigo-200">
                        {item.origin_name}
                      </span>
                      <span className="badge h-[18px] border-white/[0.08] px-1.5 text-[8px] text-slate-500">
                        {item.content.kind === "text" ? (code ? "CODE" : "TEXT") : "PNG"}
                      </span>
                      <span className="flex items-center gap-1 font-mono text-[8.5px] text-slate-600">
                        <Clock3 size={9} />
                        {relativeTime(item.created_at)}
                      </span>
                      <span className="ml-auto flex items-center gap-1 font-mono text-[8px] text-slate-600">
                        <Hash size={9} />
                        {shortSha(item.sha256)}
                      </span>
                    </div>

                    {item.content.kind === "text" ? (
                      <pre
                        className={cn(
                          "mt-2 max-h-[150px] overflow-auto scroll-thin whitespace-pre-wrap break-words rounded-lg border border-white/[0.05] bg-black/25 px-2.5 py-2 font-mono text-[10.5px] leading-relaxed text-slate-300",
                          !code && "font-sans text-[11.5px]",
                        )}
                      >
                        {item.content.text}
                      </pre>
                    ) : (
                      <div className="checkerboard mt-2 overflow-hidden rounded-lg border border-white/[0.06]">
                        <img
                          src={`data:image/png;base64,${item.content.png_base64}`}
                          alt={`${item.origin_name} clipboard PNG`}
                          className="max-h-[190px] w-full object-contain"
                        />
                        <div className="flex items-center justify-between border-t border-white/[0.05] bg-black/40 px-2.5 py-1 font-mono text-[8px] text-slate-500">
                          <span>
                            {item.content.width}×{item.content.height} PNG
                          </span>
                          <span>{Math.round((item.content.png_base64.length * 3) / 4 / 1024)} KB</span>
                        </div>
                      </div>
                    )}

                    <div className="mt-2 flex items-center gap-1.5">
                      <button type="button" className="btn btn-xs" onClick={() => void copyItem(item)}>
                        <Copy size={10} />
                        复制到本机
                      </button>
                      <button
                        type="button"
                        className="btn btn-xs"
                        disabled={item.content.kind !== "text"}
                        title={item.content.kind !== "text" ? "图片推送暂不支持，请复制到本机" : "推送到 Mesh"}
                        onClick={() => void pushText(itemText(item))}
                      >
                        <Send size={10} />
                        推送到 Mesh
                      </button>
                      <span className="ml-auto font-mono text-[8px] text-slate-600">
                        lamport {item.lamport_ts}
                      </span>
                    </div>
                  </article>
                );
              })
            )}
          </div>
        </section>

        <aside className="min-w-0 space-y-4">
          <section className="glass overflow-hidden rounded-2xl">
            <div className="border-b border-white/[0.06] px-4 py-3">
              <div className="panel-title mb-1">Push composer</div>
              <h3 className="flex items-center gap-1.5 text-[13px] font-semibold text-slate-100">
                <ClipboardCopy size={13} className="text-teal-300" />
                推送本机剪贴板
              </h3>
            </div>
            <div className="space-y-2.5 p-3.5">
              <textarea
                className="field min-h-[110px] font-mono text-[11.5px]"
                placeholder="粘贴或输入要同步到所有节点的文本…"
                value={composer}
                onChange={(event) => setComposer(event.target.value)}
              />
              <div className="flex items-center justify-between">
                <span className="font-mono text-[8.5px] text-slate-600">{composer.length} chars</span>
                <button type="button" className="btn btn-sm" onClick={() => void readLocalClipboard()}>
                  <ClipboardPaste size={11} />
                  读取本机
                </button>
              </div>
              <button
                type="button"
                className="btn btn-primary w-full"
                disabled={!composer.trim()}
                onClick={async () => {
                  await pushText(composer);
                  setComposer("");
                }}
              >
                <Send size={12} />
                推送到 Mesh
              </button>
              <p className="text-center font-mono text-[8px] uppercase tracking-[0.1em] text-slate-600">
                push_clipboard_item(text)
              </p>
            </div>
          </section>

          <section className="glass overflow-hidden rounded-2xl">
            <div className="flex items-center justify-between border-b border-white/[0.06] px-4 py-3">
              <div>
                <div className="panel-title mb-1">Multi-target drop</div>
                <h3 className="flex items-center gap-1.5 text-[13px] font-semibold text-slate-100">
                  <Upload size={13} className="text-indigo-300" />
                  文件直传
                </h3>
              </div>
              <span className="badge border-indigo-300/20 bg-indigo-400/10 text-indigo-200">send_files</span>
            </div>

            <div className="space-y-3 p-3.5">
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
                  "flex cursor-pointer flex-col items-center justify-center rounded-xl border border-dashed px-3 py-7 text-center transition",
                  dragOver
                    ? "border-teal-300/60 bg-teal-400/[0.07]"
                    : "border-white/[0.12] bg-black/20 hover:border-indigo-300/35 hover:bg-indigo-400/[0.025]",
                )}
              >
                <div className="flex h-9 w-9 items-center justify-center rounded-xl border border-white/[0.08] bg-white/[0.03]">
                  {dragOver ? (
                    <Upload size={16} className="text-teal-300" />
                  ) : (
                    <FileIcon size={16} className="text-slate-400" />
                  )}
                </div>
                <p className="mt-2 text-[11.5px] font-medium text-slate-300">
                  {dragOver ? "松开以添加文件" : "拖入文件或点击选择"}
                </p>
                <p className="mt-1 font-mono text-[8.5px] uppercase tracking-[0.1em] text-slate-600">
                  {isTauri ? "tauri webview drag-drop" : "html5 drop · multi-file"}
                </p>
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

              {files.length > 0 ? (
                <div className="space-y-1.5">
                  {files.map((file) => (
                    <div
                      key={file.path}
                      className="flex items-center gap-2 rounded-lg border border-white/[0.06] bg-white/[0.02] px-2 py-1.5"
                    >
                      <FileText size={11} className="shrink-0 text-slate-500" />
                      <div className="min-w-0 flex-1">
                        <p className="truncate text-[10.5px] text-slate-300">{file.name}</p>
                        <p className="font-mono text-[8px] text-slate-600">
                          {file.size > 0 ? formatBytes(file.size) : "size pending"}
                        </p>
                      </div>
                      <button
                        type="button"
                        className="text-slate-600 transition hover:text-rose-300"
                        onClick={() => setFiles((prev) => prev.filter((item) => item.path !== file.path))}
                      >
                        <Trash2 size={11} />
                      </button>
                    </div>
                  ))}
                </div>
              ) : null}

              <div>
                <div className="mb-1.5 flex items-center justify-between">
                  <span className="panel-title">Target nodes</span>
                  <span className="font-mono text-[8px] text-slate-600">{targets.length} selected</span>
                </div>
                <div className="space-y-1">
                  {remoteNodes.length === 0 ? (
                    <p className="text-[10px] text-slate-500">暂无远端节点，请先配对。</p>
                  ) : (
                    remoteNodes.map((node) => {
                      const checked = targets.includes(node.node_id);
                      const unavailable = node.status !== "online";
                      return (
                        <label
                          key={node.node_id}
                          className={cn(
                            "flex cursor-pointer items-center gap-2 rounded-lg border px-2 py-1.5 transition",
                            checked
                              ? "border-indigo-300/20 bg-indigo-400/[0.05]"
                              : "border-white/[0.05] bg-white/[0.015]",
                            unavailable && "opacity-45",
                          )}
                        >
                          <input
                            type="checkbox"
                            className="h-3 w-3"
                            checked={checked}
                            disabled={unavailable}
                            onChange={() => toggleTarget(node.node_id)}
                          />
                          <NodeGlyph os={node.os} size="sm" />
                          <span className="min-w-0 flex-1 truncate text-[10.5px] text-slate-300">
                            {node.name}
                          </span>
                          <span className="font-mono text-[8px] text-slate-600">
                            {node.rtt_ms != null ? `${node.rtt_ms.toFixed(1)}ms` : "—"}
                          </span>
                        </label>
                      );
                    })
                  )}
                </div>
              </div>

              <button
                type="button"
                className="btn btn-primary w-full"
                disabled={sending || files.length === 0 || targets.length === 0}
                onClick={() => void sendFiles()}
              >
                {sending ? <Loader2 size={12} className="spin" /> : <Upload size={12} />}
                发送到 {targets.length} 个节点
              </button>
            </div>
          </section>
        </aside>
      </div>

      <section className="glass overflow-hidden rounded-2xl">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-white/[0.06] px-4 py-3">
          <div>
            <div className="panel-title mb-1">Transfer monitor</div>
            <h3 className="text-[13px] font-semibold text-slate-100">实时进度与 SHA-256 校验</h3>
          </div>
          <div className="flex items-center gap-2 font-mono text-[8.5px] uppercase tracking-[0.1em] text-slate-600">
            <RefreshCw size={10} className={activeTransfers.length > 0 ? "spin text-teal-300" : ""} />
            {activeTransfers.length} active · {snapshot.transfers.length} records
          </div>
        </div>
        <div className="grid gap-2.5 p-3 md:grid-cols-2 xl:grid-cols-3">
          {snapshot.transfers.length === 0 ? (
            <div className="col-span-full">
              <EmptyState
                icon={<Upload size={18} />}
                title="还没有文件传输记录"
                description="从上方选择文件与目标节点，即可看到逐节点进度和校验结果。"
                compact
              />
            </div>
          ) : (
            snapshot.transfers.slice(0, 9).map((transfer) => {
              const progress =
                transfer.size_bytes > 0
                  ? Math.min(100, (transfer.transferred_bytes / transfer.size_bytes) * 100)
                  : 0;
              const targetNames = transfer.target_nodes
                .map((id) => snapshot.nodes.find((node) => node.node_id === id)?.name ?? id)
                .join(" · ");
              return (
                <div
                  key={transfer.id}
                  className="rounded-xl border border-white/[0.07] bg-white/[0.018] p-2.5"
                >
                  <div className="flex items-center gap-2">
                    <div
                      className={cn(
                        "flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border",
                        transfer.status === "completed"
                          ? "border-teal-300/25 bg-teal-400/10 text-teal-200"
                          : transfer.status === "failed"
                            ? "border-rose-300/25 bg-rose-400/10 text-rose-200"
                            : "border-indigo-300/25 bg-indigo-400/10 text-indigo-200",
                      )}
                    >
                      {transfer.status === "completed" ? (
                        <CheckCircle2 size={13} />
                      ) : transfer.status === "failed" ? (
                        <XCircle size={13} />
                      ) : (
                        <Loader2 size={13} className="spin" />
                      )}
                    </div>
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-[10.5px] font-medium text-slate-200">{transfer.filename}</p>
                      <p className="truncate font-mono text-[8px] text-slate-600">{targetNames}</p>
                    </div>
                    <span className="font-mono text-[9px] text-slate-400">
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
                          : "indigo"
                    }
                    className="mt-2"
                  />
                  <div className="mt-1.5 flex items-center justify-between font-mono text-[8px] text-slate-600">
                    <span>
                      {formatBytes(transfer.transferred_bytes)} / {formatBytes(transfer.size_bytes)}
                    </span>
                    <span>
                      {transfer.status === "completed" ? "SHA-256 verified" : transfer.status}
                    </span>
                  </div>
                  {transfer.status === "completed" ? (
                    <div className="mt-1 flex items-center gap-1 font-mono text-[7.5px] text-teal-300/70">
                      <ShieldCheck size={9} />
                      {shortSha(transfer.sha256, 20)}… · {transfer.saved_path}
                    </div>
                  ) : null}
                  {transfer.error ? (
                    <p className="mt-1 line-clamp-2 text-[8.5px] text-rose-300/80">{transfer.error}</p>
                  ) : null}
                </div>
              );
            })
          )}
        </div>
      </section>

      <div className="flex items-center justify-between px-1 font-mono text-[8.5px] uppercase tracking-[0.1em] text-slate-600">
        <span className="flex items-center gap-1.5">
          <ImageIcon size={9} /> PNG preview · base64 inline
        </span>
        <span>search · origin · sha256 · lamport ordering</span>
      </div>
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
