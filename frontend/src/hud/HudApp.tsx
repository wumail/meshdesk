import { useEffect, useRef, useState } from "react";
import { ArrowRight, ShieldAlert } from "lucide-react";
import "../mini/mini.css";
import { OsIcon } from "../components/NodeVisuals";
import { api, isTauri } from "../lib/ipc";
import type { OsKind } from "../types/mesh";

interface HudPayload {
  nodeId?: string;
  name: string;
  os: OsKind;
  slot?: number | null;
  isLocal?: boolean;
  kvmEnabled: boolean;
}

function initialHudState(): HudPayload {
  if (typeof window === "undefined") {
    return { name: "MeshDesk", os: "mac_os", kvmEnabled: true };
  }
  const p = new URLSearchParams(window.location.search);
  const rawOs = p.get("os");
  const os: OsKind =
    rawOs === "windows" || rawOs === "linux" || rawOs === "mac_os" ? rawOs : "mac_os";
  const slotNum = Number(p.get("slot"));
  return {
    name: p.get("name") || "MeshDesk",
    os,
    slot: Number.isFinite(slotNum) && slotNum >= 1 && slotNum <= 9 ? slotNum : null,
    isLocal: p.get("local") === "1",
    kvmEnabled: p.get("kvm") !== "0",
  };
}

export default function HudApp() {
  const [hud, setHud] = useState<HudPayload>(initialHudState);
  const readySentRef = useRef(false);

  useEffect(() => {
    document.title = "MeshDesk HUD";
    if (!isTauri) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen<HudPayload>("mesh:hud", (event) => {
          if (!cancelled && event.payload) {
            setHud(event.payload);
          }
        }),
      )
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    if (readySentRef.current) return;
    readySentRef.current = true;
    let cancelled = false;
    const raf1 = window.requestAnimationFrame(() => {
      if (cancelled) return;
      window.requestAnimationFrame(() => {
        if (!cancelled) {
          void api.hudReady();
        }
      });
    });
    return () => {
      cancelled = true;
      window.cancelAnimationFrame(raf1);
    };
  }, []);

  return (
    <div className="mini-hud-pill flex h-screen w-screen items-center justify-between gap-2.5 overflow-hidden px-3.5 select-none">
      <div className="flex min-w-0 items-center gap-2">
        <span
          className={
            hud.kvmEnabled
              ? "mini-hero-icon-active flex h-6 w-6 shrink-0 items-center justify-center rounded-full border"
              : "mini-hero-icon-idle flex h-6 w-6 shrink-0 items-center justify-center rounded-full border"
          }
        >
          {hud.kvmEnabled ? <OsIcon os={hud.os} size={13} /> : <ShieldAlert size={12} />}
        </span>
        <ArrowRight size={12} className="mini-ink-muted shrink-0" />
        <span className="mini-ink truncate text-[12.5px] font-semibold tracking-tight">
          {hud.name}
        </span>
      </div>

      <div className="flex shrink-0 items-center gap-1.5">
        {!hud.kvmEnabled ? (
          <span className="mini-tag mono inline-flex h-[20px] items-center rounded-md px-1.5 text-[10px] font-medium leading-none">
            已暂停
          </span>
        ) : hud.isLocal ? (
          <span className="mini-tag inline-flex h-[20px] items-center rounded-md px-1.5 text-[10.5px] font-medium leading-none">
            本机
          </span>
        ) : (
          <span className="mini-ink-muted mono text-[9.5px]">Esc×3 回本机</span>
        )}
        {hud.slot ? <span className="native-kbd native-kbd-sm">⌥{hud.slot}</span> : null}
      </div>
    </div>
  );
}
