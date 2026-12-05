import { Apple, Monitor, Server } from "lucide-react";
import type { OsKind, PeerStatus } from "../types/mesh";
import { cn, osLabel } from "../lib/utils";

export function OsIcon({
  os,
  size = 14,
  className,
}: {
  os: OsKind;
  size?: number;
  className?: string;
}) {
  const Icon = os === "mac_os" ? Apple : os === "windows" ? Monitor : Server;
  return <Icon size={size} className={className} />;
}

export function OsBadge({ os, className }: { os: OsKind; className?: string }) {
  return (
    <span className={cn("native-badge", className)}>
      <OsIcon os={os} size={11} />
      {osLabel(os)}
    </span>
  );
}

const SIZE_BOX: Record<"sm" | "md" | "lg", string> = {
  sm: "h-[22px] w-[22px] rounded-[6px]",
  md: "h-7 w-7 rounded-[7px]",
  lg: "h-[34px] w-[34px] rounded-[8px]",
};

const SIZE_ICON: Record<"sm" | "md" | "lg", number> = {
  sm: 12,
  md: 14,
  lg: 17,
};

export function NodeGlyph({
  os,
  focused = false,
  local = false,
  status,
  size = "md",
}: {
  os: OsKind;
  focused?: boolean;
  local?: boolean;
  status?: PeerStatus;
  size?: "sm" | "md" | "lg";
}) {
  const dotColor = status
    ? status === "online"
      ? "bg-emerald-500"
      : status === "isolated"
        ? "bg-amber-500"
        : status === "pairing"
          ? "bg-blue-500"
          : "bg-slate-500"
    : local
      ? "bg-emerald-500"
      : null;

  return (
    <div
      className={cn(
        "node-glyph relative flex shrink-0 items-center justify-center border shadow-[inset_0_1px_0_rgba(255,255,255,0.06)]",
        SIZE_BOX[size],
        focused
          ? "node-glyph-focused border-emerald-500/50 bg-emerald-500/15 text-emerald-300"
          : os === "mac_os"
            ? "node-glyph-mac border-white/12 bg-white/[0.05] text-slate-200"
            : os === "windows"
              ? "node-glyph-win border-blue-400/20 bg-blue-500/[0.08] text-blue-200"
              : "node-glyph-linux border-amber-400/20 bg-amber-500/[0.08] text-amber-200",
      )}
    >
      <OsIcon os={os} size={SIZE_ICON[size]} />
      {dotColor ? (
        <span
          className={cn(
            "node-glyph-dot absolute -bottom-0.5 -right-0.5 rounded-full border-[1.5px] border-[#13161c]",
            size === "sm" ? "h-2 w-2" : "h-2.5 w-2.5",
            dotColor,
          )}
        />
      ) : null}
    </div>
  );
}
