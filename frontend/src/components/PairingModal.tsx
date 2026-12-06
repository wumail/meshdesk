import { useEffect, useState } from "react";
import { Check, Copy, Fingerprint, Plus, RefreshCw, ShieldCheck, Wifi } from "lucide-react";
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
    const expiresAt = snapshot?.active_pairing
      ? new Date(snapshot.active_pairing.expires_at).getTime()
      : 0;
    const isExpired = !snapshot?.active_pairing || !Number.isFinite(expiresAt) || expiresAt <= Date.now();
    if (isExpired) {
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
      success: "设备已安全加入 Mesh",
    });
    setJoining(false);
    if (node) {
      onClose();
      setJoinAddr("");
      setJoinCode("");
    }
  };

  const codeDigits = pairing ? pairing.code.slice(0, 6).split("") : ["—", "—", "—", "—", "—", "—"];

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="配对设备"
      subtitle="6 位一次一密配对码配合 TLS SHA-256 证书指纹，局域网内端到端加密直连。"
      icon={<Plus size={16} className="text-blue-400" />}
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
            {joining ? <RefreshCw size={12} className="spin" /> : <Check size={12} />}
            <span>加入 Mesh</span>
          </button>
        </>
      }
    >
      <div className="grid gap-4 md:grid-cols-[0.95fr_1.05fr]">
        <div className="inspector-card flex flex-col justify-between gap-3">
          <div>
            <div className="flex items-center justify-between">
              <span className="panel-label flex items-center gap-1.5">
                <ShieldCheck size={12} className="text-emerald-400" />
                本机配对码
              </span>
              <button
                type="button"
                className="native-btn native-btn-xs"
                disabled={starting}
                onClick={() => void refreshPairing()}
              >
                <RefreshCw size={11} className={starting ? "spin" : ""} />
                刷新
              </button>
            </div>

            <div className="mt-3 rounded-lg border border-white/[0.08] bg-[#0d0f13] px-3 py-4">
              <div className="flex items-center justify-center gap-1.5">
                {codeDigits.slice(0, 3).map((digit, i) => (
                  <span
                    key={`d1-${i}`}
                    className="mono flex h-11 w-9 items-center justify-center rounded-md border border-white/12 bg-[#1a1f29] text-[22px] font-semibold text-slate-100 shadow-[inset_0_1px_0_rgba(255,255,255,0.06)]"
                  >
                    {digit}
                  </span>
                ))}
                <span className="mx-1 text-[#727a8a]">—</span>
                {codeDigits.slice(3, 6).map((digit, i) => (
                  <span
                    key={`d2-${i}`}
                    className="mono flex h-11 w-9 items-center justify-center rounded-md border border-white/12 bg-[#1a1f29] text-[22px] font-semibold text-slate-100 shadow-[inset_0_1px_0_rgba(255,255,255,0.06)]"
                  >
                    {digit}
                  </span>
                ))}
              </div>
              <div className="mono mt-2.5 text-center text-[11px] text-[#7d8696]">
                有效期至{" "}
                {pairing
                  ? new Date(pairing.expires_at).toLocaleTimeString("zh-CN", { hour12: false })
                  : "—"}
              </div>
            </div>
          </div>

          <div className="border-t border-hairline pt-3">
            <div className="flex items-start gap-2">
              <Fingerprint size={14} className="mt-0.5 shrink-0 text-[#8f97a6]" />
              <div className="min-w-0 flex-1">
                <p className="panel-label">SHA-256 证书指纹</p>
                <p className="mono mt-1 break-all text-[11px] leading-relaxed text-[#a3aab8]">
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
                <Copy size={13} />
              </button>
            </div>
            <p className="mt-2.5 text-[11.5px] leading-relaxed text-[#7d8696]">
              在另一台设备输入上方 6 位数字即可自动完成证书固定与双向信任。
            </p>
          </div>
        </div>

        <div className="flex flex-col gap-3">
          <div className="inspector-card">
            <div className="mb-2 flex items-center justify-between">
              <span className="panel-label flex items-center gap-1.5">
                <Wifi size={12} className="text-blue-400" />
                mDNS 局域网发现
              </span>
              <span className="native-badge h-[18px]">
                {snapshot?.discovered.length ?? 0} 台在线
              </span>
            </div>
            <div className="space-y-1.5">
              {(snapshot?.discovered ?? []).length === 0 ? (
                <p className="rounded-md border border-dashed border-white/10 px-3 py-4 text-center text-[12px] text-[#7d8696]">
                  局域网内暂未发现未配对的 MeshDesk 设备
                </p>
              ) : (
                snapshot?.discovered.map((peer) => (
                  <div
                    key={peer.node_id}
                    className="flex items-center gap-2.5 rounded-lg border border-white/[0.07] bg-[#11141b] px-2.5 py-2"
                  >
                    <NodeGlyph os={peer.os} size="sm" />
                    <div className="min-w-0 flex-1">
                      <p className="truncate text-[12px] font-medium text-slate-200">{peer.name}</p>
                      <p className="mono text-[11px] text-[#7d8696]">
                        {peer.addr}:{peer.control_port} · {osLabel(peer.os)}
                      </p>
                    </div>
                    <button
                      type="button"
                      className="native-btn native-btn-xs"
                      onClick={() => fillPeer(peer)}
                    >
                      填入地址
                    </button>
                  </div>
                ))
              )}
            </div>
          </div>

          <div className="inspector-card">
            <div className="panel-label mb-2.5">连接目标设备</div>
            <div className="grid grid-cols-[1fr_92px] gap-2">
              <label className="block">
                <span className="mb-1 block text-[11px] text-[#8f97a6]">IP / 主机名</span>
                <input
                  className="native-input mono"
                  placeholder="192.168.1.42"
                  value={joinAddr}
                  onChange={(event) => setJoinAddr(event.target.value)}
                />
              </label>
              <label className="block">
                <span className="mb-1 block text-[11px] text-[#8f97a6]">控制端口</span>
                <input
                  className="native-input mono"
                  placeholder="29710"
                  value={joinPort}
                  onChange={(event) => setJoinPort(event.target.value.replace(/[^\d]/g, ""))}
                />
              </label>
            </div>
            <label className="mt-2.5 block">
              <span className="mb-1 block text-[11px] text-[#8f97a6]">对方配对码</span>
              <input
                className={cn(
                  "native-input mono h-9 text-center text-[16px] font-semibold tracking-[0.34em]",
                  joinCode.length > 0 && "text-slate-100",
                )}
                placeholder="000000"
                maxLength={6}
                value={joinCode}
                onChange={(event) => setJoinCode(event.target.value.replace(/[^\d]/g, "").slice(0, 6))}
              />
            </label>
          </div>
        </div>
      </div>
    </Modal>
  );
}
