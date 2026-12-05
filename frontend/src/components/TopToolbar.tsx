import {
  Activity,
  Clipboard,
  Crosshair,
  Feather,
  Keyboard,
  Network,
  Plus,
  Search,
  ShieldAlert,
  SquareTerminal,
} from "lucide-react";
import type { ViewKey } from "../lib/views";
import { VIEWS, isMacPlatform } from "../lib/views";
import { api } from "../lib/ipc";
import { cn } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { BrandMark } from "./BrandMark";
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
  onEnterLightweight,
}: {
  view: ViewKey;
  onChangeView: (view: ViewKey) => void;
  onOpenPalette: () => void;
  onOpenPairing: () => void;
  onEnterLightweight: () => void;
}) {
  const { snapshot, execute, setSelectedNodeId } = useMesh();
  const mac = isMacPlatform();
  const focused = snapshot?.nodes.find((node) => node.node_id === snapshot.focused_node_id);
  const slot = focused
    ? Object.entries(snapshot?.topology.hotkey_slots ?? {}).find(([, id]) => id === focused.node_id)?.[0]
    : null;
  const kvmOn = Boolean(snapshot?.kvm_enabled);

  return (
    <header className="toolbar relative z-30 flex h-[44px] w-full shrink-0 items-center gap-2">
      {mac ? (
        <div className="absolute inset-y-0 left-0 w-[80px]" data-tauri-drag-region />
      ) : null}

      <div className={cn("flex h-full shrink-0 items-center gap-2.5", mac ? "pl-[80px]" : "pl-3")}>
        {!mac ? (
          <div className="flex items-center gap-2 pr-1" data-tauri-drag-region>
            <BrandMark size={24} />
            <span className="text-[12.5px] font-semibold tracking-tight text-slate-200">MeshDesk</span>
          </div>
        ) : null}

        <nav className="seg h-[32px]" aria-label="主视图">
          {VIEWS.map((item, idx) => {
            const Icon = VIEW_ICONS[item.key];
            const active = item.key === view;
            return (
              <button
                key={item.key}
                type="button"
                title={`${item.hint} (${mac ? "⌘" : "Ctrl+"}${idx + 1})`}
                onClick={() => onChangeView(item.key)}
                className={cn("seg-btn h-[24px] px-2.5", active && "seg-btn-active")}
              >
                <Icon size={13} className={active ? "text-blue-400" : "text-[#8f97a6]"} />
                <span>{item.label}</span>
              </button>
            );
          })}
        </nav>
      </div>

      <div className="flex h-full min-w-0 flex-1 items-center justify-center gap-2">
        <div className="h-full min-w-[16px] flex-1" data-tauri-drag-region />

        <div
          className={cn(
            "flex h-[30px] items-center gap-2 rounded-full border pl-2.5 pr-1.5 transition",
            kvmOn
              ? "border-emerald-500/30 bg-emerald-500/[0.08] shadow-[inset_0_1px_0_rgba(255,255,255,0.05)]"
              : "border-white/10 bg-[#0d0f13]",
          )}
        >
          <button
            type="button"
            className="flex min-w-0 items-center gap-2 rounded-full py-0.5 text-left transition hover:opacity-90"
            title="KVM 当前焦点节点 · 点击在拓扑中选中"
            onClick={() => {
              if (snapshot?.focused_node_id) setSelectedNodeId(snapshot.focused_node_id);
            }}
          >
            <span className="relative flex h-2 w-2 shrink-0 items-center justify-center">
              {kvmOn ? (
                <span className="absolute inline-flex h-2.5 w-2.5 animate-ping rounded-full bg-emerald-400/50" />
              ) : null}
              <span
                className={cn(
                  "relative h-2 w-2 rounded-full",
                  kvmOn ? "bg-emerald-400" : "bg-slate-500",
                )}
              />
            </span>
            <Crosshair size={12} className={kvmOn ? "text-emerald-300" : "text-[#7d8696]"} />
            <span
              className={cn(
                "max-w-[156px] truncate text-[12px] font-medium",
                kvmOn ? "text-slate-100" : "text-[#8f97a6]",
              )}
            >
              {focused?.name ?? "未聚焦"}
            </span>
            {slot ? (
              <span className="native-kbd native-kbd-sm hidden sm:inline-flex">
                {mac ? `⌥${slot}` : `Alt+${slot}`}
              </span>
            ) : null}
          </button>

          <span className="h-3.5 w-px bg-white/10" />
          <Switch
            checked={kvmOn}
            label="KVM 总开关"
            onChange={(next) =>
              void execute(() => api.toggleKvmEnabled(next), {
                success: next ? "KVM 已开启" : "KVM 已关闭",
              })
            }
          />
        </div>

        <div className="h-full min-w-[16px] flex-1" data-tauri-drag-region />
      </div>

      <div className="flex h-full shrink-0 items-center gap-2 pr-3">
        <button
          type="button"
          onClick={onOpenPalette}
          title="打开命令面板"
          className="native-btn h-[28px] gap-2 px-2.5 text-[#a3aab8]"
        >
          <Search size={12} />
          <span className="hidden text-[11.5px] text-[#7d8696] xl:inline">命令</span>
          <span className="native-kbd native-kbd-sm">{mac ? "⌘K" : "Ctrl+K"}</span>
        </button>

        <button type="button" className="native-btn h-[28px] px-2.5" onClick={onOpenPairing}>
          <Plus size={13} className="text-blue-400" />
          <span>配对</span>
        </button>

        <button
          type="button"
          className="native-btn h-[28px] px-2.5 text-[#a3aab8]"
          title="释放界面内存，转入系统托盘后台轻量运行（KVM、剪贴板与 SSH 保持在线）"
          onClick={onEnterLightweight}
        >
          <Feather size={13} className="text-emerald-400" />
          <span className="hidden xl:inline">轻量后台</span>
        </button>

        <button
          type="button"
          className="native-btn native-btn-danger h-[28px] px-2.5"
          title="Panic · 立即释放所有输入并停止 KVM (Ctrl+Alt+Shift+Esc)"
          onClick={() =>
            void execute(() => api.triggerPanicRelease(), {
              success: "Panic 已触发：已释放全部按键并停止 KVM",
            })
          }
        >
          <ShieldAlert size={13} />
          <span>Panic</span>
        </button>
      </div>
    </header>
  );
}
