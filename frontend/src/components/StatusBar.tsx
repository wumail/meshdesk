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
    <footer className="statusbar flex h-6 w-full shrink-0 items-center justify-between gap-3 px-2.5">
      <div className="flex min-w-0 items-center gap-3">
        <span className="flex items-center gap-1 text-[11px] text-slate-500">
          <Wifi size={9} className="text-emerald-500" />
          <span className="mono">在线 {online}/{snapshot.nodes.length}</span>
        </span>
        <span className="h-2.5 w-px bg-white/10" />
        <span className="mono flex items-center gap-1 text-[11px] text-slate-500">
          <Server size={9} />
          {local ? `${local.addr}:${local.control_port}` : "—"}
        </span>
        <span className="h-2.5 w-px bg-white/10" />
        <span className="flex min-w-0 items-center gap-1 text-[11px] text-slate-500">
          <Crosshair size={9} className={snapshot.kvm_enabled ? "text-emerald-500" : "text-slate-600"} />
          <span className="text-slate-600">KVM</span>
          <span className={snapshot.kvm_enabled ? "truncate text-slate-300" : "truncate text-slate-500"}>
            {focused?.name ?? "未选择"}
          </span>
          {!snapshot.kvm_enabled ? <span className="text-slate-600">已关闭</span> : null}
        </span>
      </div>
      <div className="mono flex shrink-0 items-center gap-2 text-[11px] text-slate-600">
        <span>{mac ? "⌘K" : "Ctrl+K"} 命令面板</span>
        <span className="text-slate-700">·</span>
        <span>{mac ? "⌘1-5" : "Ctrl+1-5"} 切换视图</span>
        <span className="text-slate-700">·</span>
        <span>Ctrl+Alt+Shift+Esc 紧急释放</span>
      </div>
    </footer>
  );
}
