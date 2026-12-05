import {
  Activity,
  Clipboard,
  Command,
  Crosshair,
  Keyboard,
  Network,
  Plus,
  ShieldAlert,
  SquareTerminal,
} from "lucide-react";
import type { ViewKey } from "../lib/views";
import { VIEWS, isMacPlatform } from "../lib/views";
import { api } from "../lib/ipc";
import { cn, osLabel } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { NodeGlyph } from "./NodeVisuals";
import { Switch } from "./ui";

const VIEW_ICONS: Record<ViewKey, typeof Network> = {
  topology: Network,
  keymap: Keyboard,
  clipboard: Clipboard,
  terminal: SquareTerminal,
  audit: Activity,
};

export function TopToolbar({
  view,
  onChangeView,
  onOpenPalette,
  onOpenPairing,
}: {
  view: ViewKey;
  onChangeView: (view: ViewKey) => void;
  onOpenPalette: () => void;
  onOpenPairing: () => void;
}) {
  const { snapshot, execute, setSelectedNodeId } = useMesh();
  const mac = isMacPlatform();
  const focused = snapshot?.nodes.find((node) => node.node_id === snapshot.focused_node_id);
  const slot = focused
    ? Object.entries(snapshot?.topology.hotkey_slots ?? {}).find(([, id]) => id === focused.node_id)?.[0]
    : null;

  return (
    <header className="toolbar relative z-30 flex h-[38px] shrink-0 w-full items-center gap-2">
      {mac ? <div className="absolute inset-y-0 left-0 w-[76px]" data-tauri-drag-region /> : null}
      <div className={cn("flex h-full shrink-0 items-center", mac ? "pl-[76px]" : "pl-2.5")}>
        <div className="seg h-[28px]">
          {VIEWS.map((item) => {
            const Icon = VIEW_ICONS[item.key];
            const active = item.key === view;
            return (
              <button
                key={item.key}
                type="button"
                title={`${item.hint} (${mac ? "⌘" : "Ctrl+"}${VIEWS.indexOf(item) + 1})`}
                onClick={() => onChangeView(item.key)}
                className={cn("seg-btn h-[22px] px-2", active && "seg-btn-active")}
              >
                <Icon size={11} />
                <span>{item.label}</span>
              </button>
            );
          })}
        </div>
      </div>

      <div className="flex min-w-0 flex-1 items-center justify-center gap-2">
        <div className="h-full min-w-[12px] flex-1" data-tauri-drag-region />
        <div
          role="button"
          tabIndex={0}
          className="flex h-[26px] items-center gap-1.5 rounded-[5px] border border-hairline bg-black/20 px-2 hover:bg-white/[0.04]"
          title="KVM 焦点节点 · 点击在拓扑中选中"
          onClick={() => {
            if (snapshot?.focused_node_id) setSelectedNodeId(snapshot.focused_node_id);
          }}
          onKeyDown={(event) => {
            if ((event.key === "Enter" || event.key === " ") && snapshot?.focused_node_id) {
              event.preventDefault();
              setSelectedNodeId(snapshot.focused_node_id);
            }
          }}
        >
          <Crosshair size={11} className={snapshot?.kvm_enabled ? "text-emerald-400" : "text-slate-600"} />
          <span className="panel-label text-[11px] text-slate-500">KVM</span>
          <span
            className={cn(
              "max-w-[140px] truncate text-[11px] font-medium",
              snapshot?.kvm_enabled ? "text-slate-200" : "text-slate-500",
            )}
          >
            {focused?.name ?? "—"}
          </span>
          {focused ? (
            <span className="hidden items-center gap-1 md:flex">
              <NodeGlyph os={focused.os} size="sm" />
              <span className="mono text-[11px] text-slate-600">{osLabel(focused.os)}</span>
            </span>
          ) : null}
          {slot ? <span className="native-badge h-[15px] px-1 text-[11px]">Opt+{slot}</span> : null}
          <span
            className={cn(
              "mono text-[11px] font-medium",
              snapshot?.kvm_enabled ? "text-emerald-400" : "text-slate-600",
            )}
          >
            {snapshot?.kvm_enabled ? "ON" : "OFF"}
          </span>
          <Switch
            checked={Boolean(snapshot?.kvm_enabled)}
            label="KVM 开关"
            onChange={(next) =>
              void execute(() => api.toggleKvmEnabled(next), {
                success: next ? "KVM 已开启" : "KVM 已关闭",
              })
            }
          />
        </div>
        <div className="h-full min-w-[12px] flex-1" data-tauri-drag-region />
      </div>

      <div className="flex h-full shrink-0 items-center gap-1.5 pr-2.5">
        <button
          type="button"
          onClick={onOpenPalette}
          title="命令面板"
          className="native-btn h-[26px] px-2 text-slate-400"
        >
          <Command size={11} />
          <span className="mono text-[11px]">{mac ? "⌘K" : "Ctrl+K"}</span>
        </button>
        <button type="button" className="native-btn h-[26px]" onClick={onOpenPairing}>
          <Plus size={12} />
          配对节点
        </button>
        <button
          type="button"
          className="native-btn native-btn-danger h-[26px] px-2"
          title="Panic · 立即释放所有输入并停止 KVM (Ctrl+Alt+Shift+Esc)"
          onClick={() =>
            void execute(() => api.triggerPanicRelease(), {
              success: "Panic 已触发：已释放全部按键并停止 KVM",
            })
          }
        >
          <ShieldAlert size={11} />
          Panic
        </button>
      </div>
    </header>
  );
}
