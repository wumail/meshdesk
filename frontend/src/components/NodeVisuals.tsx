import { Apple, Monitor, Server } from "lucide-react";
import type { OsKind } from "../types/mesh";
import { osLabel } from "../lib/utils";
import { cn } from "../lib/utils";

export function OsIcon({
  os,
  size = 15,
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
    <span
      className={cn(
        "badge",
        os === "mac_os" && "border-slate-300/15 bg-slate-300/[0.06] text-slate-300",
        os === "windows" && "border-sky-300/20 bg-sky-400/[0.08] text-sky-200",
        os === "linux" && "border-amber-300/20 bg-amber-400/[0.08] text-amber-200",
        className,
      )}
    >
      <OsIcon os={os} size={10} />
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
        "relative flex shrink-0 items-center justify-center rounded-xl border",
        size === "md" ? "h-9 w-9" : "h-7 w-7",
        focused
          ? "border-teal-300/40 bg-teal-400/12 text-teal-200 shadow-[0_0_20px_-6px_rgba(94,234,212,0.6)]"
          : "border-white/[0.09] bg-white/[0.03] text-slate-300",
      )}
    >
      <OsIcon os={os} size={size === "md" ? 16 : 13} />
      {local ? (
        <span className="absolute -right-1 -top-1 flex h-3 w-3 items-center justify-center rounded-full border border-[#0b111d] bg-teal-300">
          <span className="h-1 w-1 rounded-full bg-[#062c28]" />
        </span>
      ) : null}
    </div>
  );
}
