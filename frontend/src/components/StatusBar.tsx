import {
  ArrowDownToLine,
  Crosshair,
  Feather,
  Loader2,
  Rocket,
  Server,
  Sparkles,
  Wifi,
} from "lucide-react";
import type { RuntimeStats } from "../lib/ipc";
import type { UpdaterSnapshot } from "../lib/updater";
import { cn } from "../lib/utils";
import { isMacPlatform } from "../lib/views";
import { useMesh } from "../store/MeshProvider";

export function StatusBar({
  updater,
  runtimeStats,
  onOpenUpdates,
  onToggleCloseToLightweight,
  onToggleAutostart,
}: {
  updater: UpdaterSnapshot;
  runtimeStats: RuntimeStats | null;
  onOpenUpdates: () => void;
  onToggleCloseToLightweight: () => void;
  onToggleAutostart: () => void;
}) {
  const { snapshot } = useMesh();
  if (!snapshot) return null;

  const local = snapshot.nodes.find((node) => node.node_id === snapshot.local_node_id);
  const focused = snapshot.nodes.find((node) => node.node_id === snapshot.focused_node_id);
  const online = snapshot.nodes.filter((node) => node.status === "online").length;
  const mac = isMacPlatform();
  const hasUpdate = updater.status === "available" && Boolean(updater.latestVersion);
  const checking = updater.status === "checking";
  const closeToLight = runtimeStats?.closeToLightweight ?? true;
  const autostartEnabled = runtimeStats?.autostartEnabled ?? false;

  return (
    <footer className="statusbar flex h-[26px] w-full shrink-0 items-center justify-between gap-3 px-3">
      <div className="flex min-w-0 items-center gap-3">
        <span className="flex items-center gap-1.5 text-[11px] text-[#8f97a6]">
          <Wifi size={11} className="text-emerald-400" />
          <span className="mono">在线 {online}/{snapshot.nodes.length}</span>
        </span>
        <span className="h-3 w-px bg-white/10" />
        <span className="mono flex items-center gap-1.5 text-[11px] text-[#8f97a6]">
          <Server size={11} className="text-[#727a8a]" />
          {local ? `${local.addr}:${local.control_port}` : "—"}
        </span>
        <span className="h-3 w-px bg-white/10" />
        <span className="flex min-w-0 items-center gap-1.5 text-[11px]">
          <Crosshair
            size={11}
            className={snapshot.kvm_enabled ? "text-emerald-400" : "text-[#727a8a]"}
          />
          <span className="text-[#7d8696]">KVM</span>
          <span
            className={
              snapshot.kvm_enabled
                ? "truncate font-medium text-slate-200"
                : "truncate text-[#7d8696]"
            }
          >
            {focused?.name ?? "未选择"}
          </span>
          {!snapshot.kvm_enabled ? <span className="text-[#727a8a]">· 已暂停</span> : null}
        </span>
      </div>

      <div className="flex shrink-0 items-center gap-2">
        <div className="mono hidden items-center gap-2 text-[11px] text-[#7d8696] xl:flex">
          <span>{mac ? "⌘K" : "Ctrl+K"} 命令面板</span>
          <span className="text-white/15">·</span>
          <span>{mac ? "⌘1-5" : "Ctrl+1-5"} 视图</span>
          <span className="text-white/15">·</span>
          <span>⌃⌥⇧Esc 紧急释放</span>
        </div>

        {runtimeStats ? (
          <>
            <span className="hidden h-3 w-px bg-white/10 xl:block" />
            <span
              className="mono hidden text-[11px] text-[#8f97a6] sm:inline"
              title="MeshDesk 进程物理内存占用"
            >
              内存 {Math.round(runtimeStats.processRssMb)} MB
            </span>
            <button
              type="button"
              onClick={onToggleAutostart}
              title={
                autostartEnabled
                  ? "已开启开机静默自启（后台轻量），点击关闭"
                  : "点击开启开机静默自启（以低内存后台模式启动，不弹出窗口）"
              }
              className={cn(
                "mono hidden h-[19px] items-center gap-1 rounded px-1.5 text-[10.5px] transition lg:flex",
                autostartEnabled
                  ? "text-blue-300 hover:bg-blue-500/12"
                  : "text-[#7d8696] hover:bg-white/[0.06] hover:text-slate-200",
              )}
            >
              <Rocket size={10} />
              <span>{autostartEnabled ? "开机自启" : "手动启动"}</span>
            </button>
            <button
              type="button"
              onClick={onToggleCloseToLightweight}
              title={
                closeToLight
                  ? "当前关闭窗口时自动进入后台轻量模式（释放 WebView 内存），点击改为直接退出"
                  : "当前关闭窗口时直接退出，点击改为转入后台轻量模式"
              }
              className={cn(
                "mono hidden h-[19px] items-center gap-1 rounded px-1.5 text-[10.5px] transition md:flex",
                closeToLight
                  ? "text-emerald-300/90 hover:bg-emerald-500/12"
                  : "text-[#7d8696] hover:bg-white/[0.06] hover:text-slate-200",
              )}
            >
              <Feather size={10} />
              <span>{closeToLight ? "关闭→轻量" : "关闭→退出"}</span>
            </button>
          </>
        ) : null}

        <span className="h-3 w-px bg-white/10" />

        <button
          type="button"
          onClick={onOpenUpdates}
          title="检查应用更新"
          className={cn(
            "mono flex h-[19px] items-center gap-1.5 rounded px-1.5 text-[11px] transition",
            hasUpdate
              ? "border border-emerald-500/35 bg-emerald-500/15 font-medium text-emerald-300 hover:bg-emerald-500/22"
              : "text-[#8f97a6] hover:bg-white/[0.06] hover:text-slate-200",
          )}
        >
          {checking ? (
            <Loader2 size={10} className="spin text-blue-400" />
          ) : hasUpdate ? (
            <Sparkles size={10} className="text-emerald-300" />
          ) : (
            <ArrowDownToLine size={10} className="text-[#727a8a]" />
          )}
          <span>
            {checking
              ? "检查更新…"
              : hasUpdate
                ? `可更新 v${updater.latestVersion}`
                : `v${updater.currentVersion}`}
          </span>
        </button>
      </div>
    </footer>
  );
}
