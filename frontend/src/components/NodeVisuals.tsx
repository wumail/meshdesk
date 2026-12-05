import { Apple, Monitor, Server } from "lucide-react";
import type { OsKind } from "../types/mesh";
import { cn, osLabel } from "../lib/utils";

export function OsIcon({
  os,
  size = 13,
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
      <OsIcon os={os} size={9} />
      {osLabel(os)}
    </span>
  );
}

export function NodeGlyph({
  os,
  focused = false,
  local = false,
  size = "md",
}: {
  os: OsKind;
  focused?: boolean;
  local?: boolean;
  size?: "sm" | "md";
}) {
  return (
    <div
      className={cn(
        "relative flex shrink-0 items-center justify-center rounded-[5px] border",
        size === "md" ? "h-7 w-7" : "h-5 w-5",
        focused
          ? "border-emerald-500/45 bg-emerald-500/10 text-emerald-300"
          : "border-white/10 bg-white/[0.035] text-slate-400",
      )}
    >
      <OsIcon os={os} size={size === "md" ? 13 : 10} />
      {local ? (
        <span className="absolute -right-0.5 -top-0.5 h-1.5 w-1.5 rounded-full border border-[#151820] bg-emerald-500" />
      ) : null}
    </div>
  );
}
