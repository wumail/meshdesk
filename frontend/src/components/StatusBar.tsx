import { Crosshair, Server, Wifi } from "lucide-react";
import { isMacPlatform } from "../lib/views";
import { useMesh } from "../store/MeshProvider";

export function StatusBar() {
  const { snapshot } = useMesh();
  if (!snapshot) return null;

  const local = snapshot.nodes.find((node) => node.node_id === snapshot.local_node_id);
  const focused = snapshot.nodes.find((node) => node.node_id === snapshot.focused_node_id);
  const online = snapshot.nodes.filter((node) => node.status === "online").length;
  const mac = isMacPlatform();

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

      <div className="mono hidden shrink-0 items-center gap-3 text-[11px] text-[#7d8696] md:flex">
        <span>{mac ? "⌘K" : "Ctrl+K"} 命令面板</span>
        <span className="text-white/15">·</span>
        <span>{mac ? "⌘1-5" : "Ctrl+1-5"} 切换视图</span>
        <span className="text-white/15">·</span>
        <span>⌃⌥⇧Esc 紧急释放</span>
      </div>
    </footer>
  );
}
