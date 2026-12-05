import { useEffect, useState } from "react";
import { Check, Copy, Fingerprint, Plus, RefreshCw, Wifi } from "lucide-react";
import type { DiscoveredPeer } from "../types/mesh";
import { api, isTauri } from "../lib/ipc";
import { cn, copyText, osLabel } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { NodeGlyph } from "./NodeVisuals";
import { Modal } from "./ui";

export function PairingModal({
  open,
  onClose,
  initialPeer,
}: {
  open: boolean;
  onClose: () => void;
  initialPeer?: DiscoveredPeer | null;
}) {
  const { snapshot, execute, toast } = useMesh();
  const [joinAddr, setJoinAddr] = useState("");
  const [joinPort, setJoinPort] = useState("29710");
  const [joinCode, setJoinCode] = useState("");
  const [joining, setJoining] = useState(false);
  const [starting, setStarting] = useState(false);

  const pairing = snapshot?.active_pairing ?? null;

  useEffect(() => {
    if (!open) return;
    if (initialPeer) {
      setJoinAddr(initialPeer.addr);
      setJoinPort(String(initialPeer.control_port));
      if (!isTauri && snapshot?.active_pairing) setJoinCode(snapshot.active_pairing.code);
    }
    if (!snapshot?.active_pairing) {
      setStarting(true);
      void execute(() => api.startPairing(), { silent: true }).finally(() => setStarting(false));
    }
  }, [open, initialPeer?.node_id]);

  const refreshPairing = async () => {
    setStarting(true);
    await execute(() => api.startPairing(), { success: "新的 6 位配对码已生成" });
    setStarting(false);
  };

  const fillPeer = (peer: DiscoveredPeer) => {
    setJoinAddr(peer.addr);
    setJoinPort(String(peer.control_port));
    if (!isTauri && pairing) setJoinCode(pairing.code);
    toast(
      isTauri
        ? `已填入 ${peer.name} 的地址，请输入目标设备上的 6 位配对码`
        : `已填入 ${peer.name} 的地址与预览配对码`,
      "info",
    );
  };

  const submitJoin = async () => {
    const port = Number(joinPort);
    if (!joinAddr.trim()) {
      toast("请输入目标 IP 或主机名", "error");
      return;
    }
    if (!Number.isInteger(port) || port < 1 || port > 65_535) {
      toast("控制端口必须在 1..65535 之间", "error");
      return;
    }
    if (!/^\d{6}$/.test(joinCode.trim())) {
      toast("配对码必须为 6 位数字", "error");
      return;
    }
    setJoining(true);
    const node = await execute(() => api.joinPeer(joinAddr.trim(), port, joinCode.trim()), {
      success: "设备已加入 Mesh · join_peer",
    });
    setJoining(false);
    if (node) {
      onClose();
      setJoinAddr("");
      setJoinCode("");
    }
  };

  const groupedCode = pairing ? `${pairing.code.slice(0, 3)} ${pairing.code.slice(3)}` : "— — —";

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="配对设备"
      subtitle="6 位配对码 + SHA-256 证书指纹，局域网内端到端加密直连。"
      icon={<Plus size={14} />}
      width="max-w-3xl"
      footer={
        <>
          <button type="button" className="native-btn" onClick={onClose}>
            取消
          </button>
          <button
            type="button"
            className="native-btn native-btn-primary"
            disabled={joining}
            onClick={() => void submitJoin()}
          >
            {joining ? <RefreshCw size={11} className="spin" /> : <Check size={11} />}
            加入 Mesh
          </button>
        </>
      }
    >
      <div className="grid gap-3 md:grid-cols-[0.85fr_1.15fr]">
        <div className="surface p-3">
          <div className="flex items-center justify-between">
            <span className="panel-label">本机配对码</span>
            <button
              type="button"
              className="native-btn native-btn-xs"
              disabled={starting}
              onClick={() => void refreshPairing()}
            >
              <RefreshCw size={9} className={starting ? "spin" : ""} />
              刷新
            </button>
          </div>
          <div className="mt-2 rounded-[5px] border border-hairline bg-black/25 px-3 py-3 text-center">
            <div className="mono text-[26px] font-semibold tracking-[0.24em] text-slate-100">{groupedCode}</div>
            <div className="mono mt-1 text-[11px] uppercase tracking-[0.08em] text-slate-600">
              有效期至{" "}
              {pairing
                ? new Date(pairing.expires_at).toLocaleTimeString("zh-CN", { hour12: false })
                : "—"}
            </div>
          </div>
          <div className="mt-2 flex items-start gap-2 border-t border-hairline pt-2">
            <Fingerprint size={11} className="mt-0.5 shrink-0 text-slate-500" />
            <div className="min-w-0 flex-1">
              <p className="panel-label text-[11px]">SHA-256 指纹</p>
              <p className="mono mt-1 break-all text-[11px] leading-relaxed text-slate-400">
                {pairing?.fingerprint ?? "—"}
              </p>
            </div>
            <button
              type="button"
              className="icon-btn shrink-0"
              title="复制指纹"
              onClick={async () => {
                const ok = await copyText(pairing?.fingerprint ?? "");
                toast(ok ? "指纹已复制" : "复制失败", ok ? "success" : "error");
              }}
            >
              <Copy size={11} />
            </button>
          </div>
          <p className="mt-2 border-t border-hairline pt-2 text-[11px] leading-relaxed text-slate-500">
            在另一台设备打开配对面板，输入此 6 位码即可完成双向认证。
          </p>
        </div>

        <div className="space-y-3">
          <div>
            <div className="mb-1.5 flex items-center justify-between">
              <span className="panel-label flex items-center gap-1">
                <Wifi size={9} className="text-blue-400" />
                mDNS 发现
              </span>
              <span className="mono text-[11px] text-slate-600">
                {snapshot?.discovered.length ?? 0} peers
              </span>
            </div>
            <div className="space-y-1">
              {(snapshot?.discovered ?? []).length === 0 ? (
                <p className="rounded-[5px] border border-dashed border-white/10 px-3 py-3 text-center text-[11px] text-slate-500">
                  局域网内暂未发现其他 MeshDesk 设备
                </p>
              ) : (
                snapshot?.discovered.map((peer) => (
                  <div
                    key={peer.node_id}
                    className="flex items-center gap-2 rounded-[5px] border border-hairline bg-white/[0.02] px-2 py-1.5"
                  >
                    <NodeGlyph os={peer.os} size="sm" />
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-[11px] font-medium text-slate-200">{peer.name}</p>
                      <p className="mono text-[11px] text-slate-600">
                        {peer.addr}:{peer.control_port} · {osLabel(peer.os)}
                      </p>
                    </div>
                    <button type="button" className="native-btn native-btn-xs" onClick={() => fillPeer(peer)}>
                      填入
                    </button>
                  </div>
                ))
              )}
            </div>
          </div>

          <div className="surface-flat p-2.5">
            <div className="panel-label mb-1.5">手动 IP : Port + 配对码</div>
            <div className="grid grid-cols-[1fr_82px] gap-1.5">
              <input
                className="native-input mono text-[11px]"
                placeholder="192.168.1.42"
                value={joinAddr}
                onChange={(event) => setJoinAddr(event.target.value)}
              />
              <input
                className="native-input mono text-[11px]"
                placeholder="29710"
                value={joinPort}
                onChange={(event) => setJoinPort(event.target.value.replace(/[^\d]/g, ""))}
              />
            </div>
            <input
              className={cn(
                "native-input mono mt-1.5 text-center text-[14px] tracking-[0.28em]",
                joinCode.length > 0 && "text-slate-100",
              )}
              placeholder="000000"
              maxLength={6}
              value={joinCode}
              onChange={(event) => setJoinCode(event.target.value.replace(/[^\d]/g, "").slice(0, 6))}
            />
            <p className="mono mt-1.5 text-[11px] text-slate-600">joinPeer(addr, controlPort, pairingCode)</p>
          </div>
        </div>
      </div>
    </Modal>
  );
}
