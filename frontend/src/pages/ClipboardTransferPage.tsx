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
import { Meter, StatusDot } from "../components/ui";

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
      prev && filteredHistory.some((item) => item.id === prev) ? prev : (filteredHistory[0]?.id ?? null),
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
      toast("请先选择文件", "error");
      return;
    }
    if (targets.length === 0) {
      toast("请至少选择一个目标节点", "error");
      return;
    }
    setSending(true);
    const meta: FileMeta[] = files.map((file) => ({ path: file.path, name: file.name, size: file.size }));
    const result = await execute(() => api.sendFiles(targets, files.map((file) => file.path), meta), {
      success: `已开始向 ${targets.length} 个节点传输 ${files.length} 个文件`,
    });
    setSending(false);
    if (result) setFiles([]);
  };

  const pushText = async (text: string) => {
    if (!text.trim()) {
      toast("剪贴板内容为空", "error");
      return;
    }
    await execute(() => api.pushClipboardItem(text), {
      success: "剪贴板内容已推送到 Mesh",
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
    <div className="flex h-full min-h-0 w-full overflow-hidden">
      <aside className="flex w-[290px] shrink-0 flex-col border-r border-hairline bg-sidebar">
        <div className="pane-head">
          <span className="font-medium">剪贴板历史</span>
          <span className="native-badge">{history.length}</span>
        </div>

        <div className="border-b border-hairline px-2 py-2">
          <div className="flex items-center gap-1.5">
            <span className="panel-label shrink-0 text-[11px]">节点</span>
            <select
              className="native-select h-[23px] min-w-0 flex-1 text-[11px]"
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
          <div className="seg mt-1.5 w-full">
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
                  "seg-btn flex-1",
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
                <Icon size={9} />
                {label}
              </button>
            ))}
          </div>
        </div>

        <div className="border-b border-hairline px-2 py-1.5">
          <div className="relative">
            <Search size={10} className="absolute left-2 top-1/2 -translate-y-1/2 text-slate-600" />
            <input
              className="native-input h-[25px] pl-6 text-[11px]"
              placeholder="搜索文本 / 来源 / SHA…"
              value={search}
              onChange={(event) => setSearch(event.target.value)}
            />
          </div>
          <div className="mt-1.5 flex items-center gap-1">
            <div className="seg flex-1">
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
                  className={cn("seg-btn flex-1 px-0", filter === key && "seg-btn-active")}
                  onClick={() => setFilter(key)}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>
          <div className="mono mt-1 flex items-center gap-1 text-[11px] text-slate-600">
            <span className="truncate">来源: {originFilter === "all" ? "全部" : selectedNode?.name ?? originFilter}</span>
            {originFilter !== "all" ? (
              <button
                type="button"
                className="ml-auto text-slate-500 hover:text-slate-300"
                onClick={() => setOriginFilter("all")}
              >
                <X size={9} />
              </button>
            ) : null}
          </div>
        </div>

        <div className="min-h-0 flex-1 overflow-y-auto scroll-thin">
          {filteredHistory.length === 0 ? (
            <div className="px-4 py-10 text-center">
              <ClipboardPaste size={16} className="mx-auto text-slate-600" />
              <p className="mt-2 text-[11px] text-slate-500">没有匹配的剪贴板记录</p>
            </div>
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
                    "relative flex w-full flex-col gap-1 border-b border-white/[0.04] px-2.5 py-2 text-left",
                    active ? "bg-blue-500/[0.13]" : "hover:bg-white/[0.035]",
                  )}
                >
                  {active ? <span className="absolute bottom-1 left-0 top-1 w-[2px] rounded-r bg-blue-500" /> : null}
                  <span className="flex w-full items-center gap-1.5">
                    {item.content.kind === "image_png" ? (
                      <ImageIcon size={10} className="text-amber-400" />
                    ) : code ? (
                      <FileText size={10} className="text-cyan-400" />
                    ) : (
                      <FileText size={10} className="text-slate-500" />
                    )}
                    <span className="min-w-0 flex-1 truncate text-[11px] text-slate-300">
                      {item.content.kind === "image_png"
                        ? `${item.content.width}×${item.content.height} PNG`
                        : item.content.text.slice(0, 42) || "(空)"}
                    </span>
                    <span className="mono shrink-0 text-[11px] text-slate-600">{relativeTime(item.created_at)}</span>
                  </span>
                  <span className="mono flex w-full items-center gap-1.5 pl-[16px] text-[11px] text-slate-600">
                    <span className="truncate">{item.origin_name}</span>
                    <span className="text-slate-700">·</span>
                    <span>{item.content.kind === "image_png" ? "PNG" : code ? "CODE" : "TEXT"}</span>
                    <span className="ml-auto flex items-center gap-0.5">
                      <Hash size={7} />
                      {shortSha(item.sha256, 8)}
                    </span>
                  </span>
                </button>
              );
            })
          )}
        </div>
      </aside>

      <section className="flex min-w-0 flex-1 flex-col">
        <div className="flex min-h-0 flex-1 flex-col">
          <div className="pane-head">
            <span className="flex min-w-0 items-center gap-1.5">
              <ClipboardCopy size={11} className="text-slate-500" />
              <span className="font-medium">内容预览</span>
            </span>
            {selectedItem ? (
              <div className="flex items-center gap-1">
                <span className="native-badge">{selectedItem.origin_name}</span>
                <span className="mono text-[11px] text-slate-600">{shortSha(selectedItem.sha256, 12)}</span>
              </div>
            ) : null}
          </div>

          <div className="min-h-0 flex-1 overflow-auto scroll-thin bg-[#0f1116] p-3">
            {!selectedItem ? (
              <div className="flex h-full items-center justify-center">
                <div className="text-center">
                  <ClipboardPaste size={18} className="mx-auto text-slate-600" />
                  <p className="mt-2 text-[11px] text-slate-500">从左侧选择一条剪贴板记录</p>
                </div>
              </div>
            ) : selectedItem.content.kind === "text" ? (
              <pre className="select-text min-h-full whitespace-pre-wrap break-words rounded-[5px] border border-hairline bg-black/25 px-3 py-2.5 font-mono text-[11px] leading-relaxed text-slate-300">
                {selectedItem.content.text}
              </pre>
            ) : (
              <div className="flex h-full flex-col items-center justify-center gap-2">
                <div className="hatch max-h-full overflow-hidden rounded-[5px] border border-hairline">
                  <img
                    src={`data:image/png;base64,${selectedItem.content.png_base64}`}
                    alt={`${selectedItem.origin_name} clipboard PNG`}
                    className="max-h-[calc(100%-28px)] max-w-full object-contain"
                  />
                </div>
                <span className="mono text-[11px] text-slate-500">
                  {selectedItem.content.width}×{selectedItem.content.height} PNG ·{" "}
                  {Math.round((selectedItem.content.png_base64.length * 3) / 4 / 1024)} KB
                </span>
              </div>
            )}
          </div>

          <div className="flex h-[34px] shrink-0 items-center gap-1.5 border-t border-hairline px-2.5">
            <button
              type="button"
              className="native-btn native-btn-sm"
              disabled={!selectedItem}
              onClick={() => selectedItem && void copyItem(selectedItem)}
            >
              <Copy size={10} />
              复制
            </button>
            <button
              type="button"
              className="native-btn native-btn-sm native-btn-primary"
              disabled={!selectedItem || selectedItem.content.kind !== "text"}
              onClick={() => selectedItem && void pushText(itemText(selectedItem))}
            >
              <Send size={10} />
              推送到全网
            </button>
            <span className="mx-1 h-3.5 w-px bg-white/10" />
            <input
              className="native-input h-[24px] min-w-0 flex-1 text-[11px]"
              placeholder="快速组合一段文本并推送…"
              value={composer}
              onChange={(event) => setComposer(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && composer.trim()) {
                  void pushText(composer);
                  setComposer("");
                }
              }}
            />
            <button type="button" className="icon-btn" title="读取本机剪贴板" onClick={() => void readLocalClipboard()}>
              <ClipboardPaste size={11} />
            </button>
            <button
              type="button"
              className="native-btn native-btn-xs"
              disabled={!composer.trim()}
              onClick={async () => {
                await pushText(composer);
                setComposer("");
              }}
            >
              <Send size={9} />
              推送
            </button>
          </div>
        </div>

        <div className="flex h-[220px] shrink-0 flex-col border-t border-hairline bg-sidebar">
          <div className="pane-head">
            <span className="flex items-center gap-1.5 font-medium">
              <Upload size={11} className="text-slate-500" />
              文件直传
            </span>
            <span className="mono text-[11px] text-slate-600">
              {activeTransfers.length} active · {snapshot.transfers.length} records
            </span>
          </div>

          <div className="flex min-h-0 flex-1">
            <div className="flex w-[232px] shrink-0 flex-col gap-1 border-r border-hairline p-2">
              <div className="flex max-h-[38px] flex-wrap gap-1 overflow-y-auto scroll-thin">
                {remoteNodes.map((node) => {
                  const checked = targets.includes(node.node_id);
                  return (
                    <button
                      key={node.node_id}
                      type="button"
                      disabled={node.status !== "online"}
                      onClick={() => toggleTarget(node.node_id)}
                      className={cn(
                        "flex h-[17px] items-center gap-1 rounded-[3px] border px-1 text-[11px] transition",
                        checked
                          ? "border-blue-400/35 bg-blue-500/15 text-blue-200"
                          : "border-white/10 bg-black/20 text-slate-500",
                        node.status !== "online" && "opacity-40",
                      )}
                    >
                      <span className={cn("h-1 w-1 rounded-full", checked ? "bg-blue-400" : "bg-slate-600")} />
                      {node.name}
                    </button>
                  );
                })}
                {remoteNodes.length === 0 ? (
                  <span className="text-[11px] text-slate-600">暂无远端节点</span>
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
                  "flex h-[48px] cursor-pointer items-center justify-center gap-1.5 rounded-[4px] border border-dashed text-center transition",
                  dragOver
                    ? "border-blue-400/60 bg-blue-500/[0.08]"
                    : "border-white/12 bg-black/20 hover:border-blue-400/30",
                )}
              >
                <FileIcon size={12} className={dragOver ? "text-blue-400" : "text-slate-500"} />
                <span className="text-[11px] text-slate-400">{dragOver ? "松开以添加" : "拖入或选择文件"}</span>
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
                {files.map((file) => (
                  <div key={file.path} className="flex items-center gap-1 py-0.5">
                    <FileText size={9} className="shrink-0 text-slate-500" />
                    <span className="min-w-0 flex-1 truncate text-[11px] text-slate-400">{file.name}</span>
                    <span className="mono shrink-0 text-[11px] text-slate-600">
                      {file.size > 0 ? formatBytes(file.size, 0) : "—"}
                    </span>
                    <button
                      type="button"
                      className="text-slate-600 hover:text-red-300"
                      onClick={() => setFiles((prev) => prev.filter((item) => item.path !== file.path))}
                    >
                      <Trash2 size={8} />
                    </button>
                  </div>
                ))}
                {files.length === 0 ? (
                  <p className="mono text-[11px] text-slate-600">未选择文件{isTauri ? " · webview drag-drop" : ""}</p>
                ) : null}
              </div>

              <button
                type="button"
                className="native-btn native-btn-sm native-btn-primary w-full"
                disabled={sending || files.length === 0 || targets.length === 0}
                onClick={() => void sendFiles()}
              >
                {sending ? <Loader2 size={10} className="spin" /> : <Upload size={10} />}
                发送到 {targets.length} 个节点
              </button>
            </div>

            <div className="min-w-0 flex-1 overflow-y-auto scroll-thin p-2">
              {snapshot.transfers.length === 0 ? (
                <div className="flex h-full items-center justify-center">
                  <p className="text-[11px] text-slate-600">传输队列为空</p>
                </div>
              ) : (
                <div className="space-y-1">
                  {snapshot.transfers.slice(0, 12).map((transfer) => {
                    const progress =
                      transfer.size_bytes > 0
                        ? Math.min(100, (transfer.transferred_bytes / transfer.size_bytes) * 100)
                        : 0;
                    const targetNames = transfer.target_nodes
                      .map((id) => nodes.find((node) => node.node_id === id)?.name ?? id)
                      .join(" · ");
                    return (
                      <div key={transfer.id} className="rounded-[4px] border border-white/[0.06] bg-black/15 px-2 py-1">
                        <div className="flex items-center gap-1.5">
                          {transfer.status === "completed" ? (
                            <CheckCircle2 size={10} className="shrink-0 text-emerald-400" />
                          ) : transfer.status === "failed" ? (
                            <XCircle size={10} className="shrink-0 text-red-400" />
                          ) : (
                            <Loader2 size={10} className="spin shrink-0 text-blue-400" />
                          )}
                          <span className="min-w-0 flex-1 truncate text-[11px] text-slate-300">{transfer.filename}</span>
                          <span className="mono shrink-0 text-[11px] text-slate-500">{Math.round(progress)}%</span>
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
                          className="mt-1 h-[3px]"
                        />
                        <div className="mono mt-0.5 flex items-center justify-between gap-2 text-[11px] text-slate-600">
                          <span className="truncate">
                            {formatBytes(transfer.transferred_bytes)} / {formatBytes(transfer.size_bytes)} · {targetNames}
                          </span>
                          <span className="shrink-0">
                            {transfer.status === "completed" ? (
                              <span className="flex items-center gap-0.5 text-emerald-400/80">
                                <ShieldCheck size={8} />
                                SHA-256 {shortSha(transfer.sha256, 10)}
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
