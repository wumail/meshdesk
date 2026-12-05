import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import {
  Activity,
  ArrowDown,
  ArrowUp,
  Clipboard,
  CornerDownLeft,
  Crosshair,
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
import { VIEWS, type ViewKey } from "../lib/views";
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
}: {
  open: boolean;
  onClose: () => void;
  onSelectView: (view: ViewKey) => void;
  onOpenTerminal: (nodeId: string) => void;
  onOpenPairing: () => void;
}) {
  const { snapshot, execute, setSelectedNodeId } = useMesh();
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!open) return;
    setQuery("");
    setIndex(0);
    const timer = window.setTimeout(() => inputRef.current?.focus(), 10);
    return () => window.clearTimeout(timer);
  }, [open]);

  const actions = useMemo<CommandAction[]>(() => {
    const list: CommandAction[] = VIEWS.map((item) => {
      const Icon = VIEW_ICONS[item.key];
      return {
        id: `view-${item.key}`,
        section: "切换视图",
        label: `转到 ${item.label}`,
        detail: item.hint,
        keywords: `${item.label} ${item.hint} ${item.shortcut} view`,
        icon: <Icon size={13} />,
        run: () => onSelectView(item.key),
      };
    });

    if (!snapshot) return list;

    for (const node of snapshot.nodes) {
      list.push({
        id: `focus-${node.node_id}`,
        section: "KVM 焦点",
        label: `聚焦 ${node.name}`,
        detail: `${node.addr} · ${node.status}`,
        keywords: `focus kvm ${node.name} ${node.addr}`,
        icon: <Crosshair size={13} className={node.node_id === snapshot.focused_node_id ? "text-emerald-400" : "text-slate-400"} />,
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
        icon: <NodeGlyph os={node.os} size="sm" />,
        run: () => onOpenTerminal(node.node_id),
      });
    }

    list.push(
      {
        id: "toggle-kvm",
        section: "操作",
        label: snapshot.kvm_enabled ? "关闭 KVM" : "开启 KVM",
        detail: snapshot.kvm_enabled ? "当前已开启" : "当前已关闭",
        keywords: "toggle kvm switch 开关",
        icon: snapshot.kvm_enabled ? (
          <ToggleRight size={14} className="text-emerald-400" />
        ) : (
          <ToggleLeft size={14} className="text-slate-400" />
        ),
        run: () => {
          void execute(() => api.toggleKvmEnabled(!snapshot.kvm_enabled), {
            success: snapshot.kvm_enabled ? "KVM 已关闭" : "KVM 已开启",
          });
        },
      },
      {
        id: "panic",
        section: "操作",
        label: "触发 Panic 紧急释放",
        detail: "Ctrl+Alt+Shift+Esc",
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
        section: "操作",
        label: "打开配对设备",
        detail: "mDNS 发现 / 6 位配对码",
        keywords: "pair join pairing 配对 设备",
        icon: <Plus size={14} />,
        run: onOpenPairing,
      },
    );

    return list;
  }, [snapshot, execute, onOpenPairing, onOpenTerminal, onSelectView, setSelectedNodeId]);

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
      <div className="cmdk-panel w-full max-w-[620px]" role="dialog" aria-modal="true" aria-label="命令面板">
        <div className="flex h-[42px] items-center gap-2 border-b border-hairline px-3">
          <Search size={14} className="shrink-0 text-slate-500" />
          <input
            ref={inputRef}
            className="h-full min-w-0 flex-1 bg-transparent text-[12.5px] text-slate-100 outline-none placeholder:text-slate-600"
            placeholder="搜索视图、节点、终端或操作…"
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
          <span className="native-kbd h-[17px] min-w-[30px] px-1 text-[11px]">ESC</span>
        </div>

        <div className="max-h-[430px] overflow-y-auto scroll-thin p-1.5">
          {filtered.length === 0 ? (
            <p className="px-3 py-8 text-center text-[11px] text-slate-500">没有匹配的命令</p>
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
                    <span className="flex h-5 w-5 shrink-0 items-center justify-center text-slate-400">
                      {action.icon}
                    </span>
                    <span className="min-w-0 flex-1 truncate">{action.label}</span>
                    <span className="mono max-w-[220px] shrink-0 truncate text-[11px] text-slate-500">
                      {action.detail}
                    </span>
                  </button>
                </div>
              );
            })
          )}
        </div>

        <div className="flex h-7 items-center gap-3 border-t border-hairline bg-black/15 px-3 text-[11px] text-slate-600">
          <span className="flex items-center gap-1">
            <ArrowUp size={9} />
            <ArrowDown size={9} />
            导航
          </span>
          <span className="flex items-center gap-1">
            <CornerDownLeft size={9} />
            执行
          </span>
          <span className="ml-auto">Esc 关闭</span>
        </div>
      </div>
    </div>,
    document.body,
  );
}
