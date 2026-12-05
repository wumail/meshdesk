import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import {
  Activity,
  ArrowDown,
  ArrowDownToLine,
  ArrowUp,
  Clipboard,
  CornerDownLeft,
  Crosshair,
  Feather,
  Keyboard,
  Network,
  Plus,
  Search,
  ShieldAlert,
  SquareTerminal,
  ToggleLeft,
  ToggleRight,
} from "lucide-react";
import { api } from "../lib/ipc";
import { VIEWS, isMacPlatform, type ViewKey } from "../lib/views";
import { cn } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { NodeGlyph } from "./NodeVisuals";

const VIEW_ICONS: Record<ViewKey, typeof Network> = {
  topology: Network,
  keymap: Keyboard,
  clipboard: Clipboard,
  terminal: SquareTerminal,
  audit: Activity,
};

interface CommandAction {
  id: string;
  section: string;
  label: string;
  detail: string;
  shortcut?: string;
  keywords: string;
  icon: ReactNode;
  run: () => void;
}

export function CommandPalette({
  open,
  onClose,
  onSelectView,
  onOpenTerminal,
  onOpenPairing,
  onOpenUpdates,
  onEnterLightweight,
}: {
  open: boolean;
  onClose: () => void;
  onSelectView: (view: ViewKey) => void;
  onOpenTerminal: (nodeId: string) => void;
  onOpenPairing: () => void;
  onOpenUpdates: () => void;
  onEnterLightweight: () => void;
}) {
  const { snapshot, execute, setSelectedNodeId } = useMesh();
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const mac = isMacPlatform();

  useEffect(() => {
    if (!open) return;
    setQuery("");
    setIndex(0);
    const timer = window.setTimeout(() => inputRef.current?.focus(), 10);
    return () => window.clearTimeout(timer);
  }, [open]);

  const actions = useMemo<CommandAction[]>(() => {
    const list: CommandAction[] = VIEWS.map((item, idx) => {
      const Icon = VIEW_ICONS[item.key];
      return {
        id: `view-${item.key}`,
        section: "切换视图",
        label: `转到 ${item.label}`,
        detail: item.hint,
        shortcut: mac ? `⌘${idx + 1}` : `Ctrl+${idx + 1}`,
        keywords: `${item.label} ${item.hint} ${item.shortcut} view`,
        icon: <Icon size={14} className="text-blue-400" />,
        run: () => onSelectView(item.key),
      };
    });

    if (!snapshot) return list;

    for (const node of snapshot.nodes) {
      const focused = node.node_id === snapshot.focused_node_id;
      list.push({
        id: `focus-${node.node_id}`,
        section: "KVM 焦点",
        label: `聚焦 ${node.name}`,
        detail: `${node.addr} · ${focused ? "当前焦点" : node.status}`,
        keywords: `focus kvm ${node.name} ${node.addr}`,
        icon: (
          <Crosshair
            size={14}
            className={focused ? "text-emerald-400" : "text-[#8f97a6]"}
          />
        ),
        run: () => {
          setSelectedNodeId(node.node_id);
          void execute(() => api.focusNode(node.node_id), {
            success: `KVM 焦点 → ${node.name}`,
          });
        },
      });
    }

    for (const node of snapshot.nodes.filter((item) => item.status === "online")) {
      list.push({
        id: `pty-${node.node_id}`,
        section: "远程终端",
        label: `在 ${node.name} 打开终端`,
        detail: `${node.addr}:${node.control_port}`,
        keywords: `terminal pty shell ${node.name} ${node.addr}`,
        icon: <NodeGlyph os={node.os} size="sm" status={node.status} />,
        run: () => onOpenTerminal(node.node_id),
      });
    }

    list.push(
      {
        id: "toggle-kvm",
        section: "系统操作",
        label: snapshot.kvm_enabled ? "关闭 KVM 键鼠共享" : "开启 KVM 键鼠共享",
        detail: snapshot.kvm_enabled ? "当前已开启" : "当前已关闭",
        keywords: "toggle kvm switch 开关",
        icon: snapshot.kvm_enabled ? (
          <ToggleRight size={15} className="text-emerald-400" />
        ) : (
          <ToggleLeft size={15} className="text-[#8f97a6]" />
        ),
        run: () => {
          void execute(() => api.toggleKvmEnabled(!snapshot.kvm_enabled), {
            success: snapshot.kvm_enabled ? "KVM 已关闭" : "KVM 已开启",
          });
        },
      },
      {
        id: "panic",
        section: "系统操作",
        label: "触发 Panic 紧急释放",
        detail: "释放全部修饰键并停止 KVM",
        shortcut: "⌃⌥⇧Esc",
        keywords: "panic release escape emergency 紧急释放",
        icon: <ShieldAlert size={14} className="text-red-400" />,
        run: () => {
          void execute(() => api.triggerPanicRelease(), {
            success: "Panic 已触发：已释放全部按键并停止 KVM",
          });
        },
      },
      {
        id: "pairing",
        section: "系统操作",
        label: "配对新设备",
        detail: "mDNS 自动发现 / 6 位配对码",
        keywords: "pair join pairing 配对 设备",
        icon: <Plus size={14} className="text-blue-400" />,
        run: onOpenPairing,
      },
      {
        id: "check-update",
        section: "系统操作",
        label: "检查应用更新",
        detail: "检查 GitHub Releases 新版并原地升级",
        keywords: "update upgrade check version release 更新 升级 版本",
        icon: <ArrowDownToLine size={14} className="text-emerald-400" />,
        run: onOpenUpdates,
      },
      {
        id: "lightweight",
        section: "系统操作",
        label: "进入后台轻量模式",
        detail: "释放界面 WebView 内存，保留托盘与后端运行",
        keywords: "lightweight background tray memory ram 轻量 后台 低内存 托盘",
        icon: <Feather size={14} className="text-emerald-400" />,
        run: onEnterLightweight,
      },
    );

    return list;
  }, [
    snapshot,
    execute,
    mac,
    onEnterLightweight,
    onOpenPairing,
    onOpenTerminal,
    onOpenUpdates,
    onSelectView,
    setSelectedNodeId,
  ]);

  const needle = query.trim().toLowerCase();
  const filtered = useMemo(
    () =>
      actions.filter((action) =>
        needle
          ? `${action.label} ${action.detail} ${action.keywords} ${action.section}`
              .toLowerCase()
              .includes(needle)
          : true,
      ),
    [actions, needle],
  );

  useEffect(() => {
    setIndex(0);
  }, [query]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose]);

  useEffect(() => {
    if (!open) return;
    const selected = document.querySelector<HTMLElement>("[data-cmd-active='true']");
    selected?.scrollIntoView({ block: "nearest" });
  }, [index, open, filtered.length]);

  if (!open) return null;

  const runAt = (next: number) => {
    const action = filtered[next];
    if (!action) return;
    action.run();
    onClose();
  };

  let lastSection = "";

  return createPortal(
    <div
      className="overlay flex items-start justify-center p-6 pt-[9vh]"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div className="cmdk-panel w-full max-w-[600px]" role="dialog" aria-modal="true" aria-label="命令面板">
        <div className="flex h-[48px] items-center gap-3 border-b border-hairline px-4">
          <Search size={16} className="shrink-0 text-[#7d8696]" />
          <input
            ref={inputRef}
            className="h-full min-w-0 flex-1 bg-transparent text-[13.5px] text-slate-100 outline-none placeholder:text-[#646c7b]"
            placeholder="搜索视图、节点焦点、远程终端或操作…"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "ArrowDown") {
                event.preventDefault();
                setIndex((prev) => (filtered.length ? (prev + 1) % filtered.length : 0));
              } else if (event.key === "ArrowUp") {
                event.preventDefault();
                setIndex((prev) => (filtered.length ? (prev - 1 + filtered.length) % filtered.length : 0));
              } else if (event.key === "Enter") {
                event.preventDefault();
                runAt(index);
              } else if (event.key === "Escape") {
                event.preventDefault();
                onClose();
              }
            }}
          />
          <span className="native-kbd native-kbd-sm">ESC</span>
        </div>

        <div className="max-h-[420px] overflow-y-auto scroll-thin p-2">
          {filtered.length === 0 ? (
            <p className="px-3 py-10 text-center text-[12px] text-[#7d8696]">没有匹配的命令</p>
          ) : (
            filtered.map((action, actionIndex) => {
              const showSection = action.section !== lastSection;
              lastSection = action.section;
              return (
                <div key={action.id}>
                  {showSection ? <div className="cmdk-section">{action.section}</div> : null}
                  <button
                    type="button"
                    data-cmd-active={actionIndex === index}
                    data-cmd-index={actionIndex}
                    onMouseEnter={() => setIndex(actionIndex)}
                    onClick={() => runAt(actionIndex)}
                    className={cn("cmdk-item w-full text-left", actionIndex === index && "cmdk-item-active")}
                  >
                    <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-md border border-white/[0.06] bg-white/[0.03]">
                      {action.icon}
                    </span>
                    <span className="min-w-0 flex-1 truncate font-medium">{action.label}</span>
                    <span className="mono max-w-[200px] shrink-0 truncate text-[11px] text-[#7d8696]">
                      {action.detail}
                    </span>
                    {action.shortcut ? (
                      <span className="native-kbd native-kbd-sm ml-1 shrink-0">{action.shortcut}</span>
                    ) : null}
                  </button>
                </div>
              );
            })
          )}
        </div>

        <div className="flex h-8 items-center gap-4 border-t border-hairline bg-black/25 px-4 text-[11px] text-[#7d8696]">
          <span className="flex items-center gap-1.5">
            <ArrowUp size={11} />
            <ArrowDown size={11} />
            选择
          </span>
          <span className="flex items-center gap-1.5">
            <CornerDownLeft size={11} />
            执行
          </span>
          <span className="ml-auto">Esc 关闭</span>
        </div>
      </div>
    </div>,
    document.body,
  );
}
