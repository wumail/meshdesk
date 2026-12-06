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
  if (os === "mac_os") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 24 24"
        fill="currentColor"
        aria-hidden="true"
        className={cn("shrink-0", className)}
      >
        <path d="M18.71 19.5c-.83 1.24-1.71 2.45-3.05 2.47-1.34.03-1.77-.79-3.29-.79-1.53 0-2 .77-3.27.82-1.31.05-2.3-1.32-3.14-2.53C4.25 17 2.94 12.45 4.7 9.39c.87-1.52 2.43-2.48 4.12-2.51 1.28-.02 2.5.87 3.29.87.78 0 2.26-1.07 3.81-.91.65.03 2.47.26 3.64 1.98-.09.06-2.17 1.28-2.15 3.81.03 3.02 2.65 4.03 2.68 4.04-.03.07-.42 1.44-1.38 2.83M15.97 6.33c.64-.78 1.08-1.86.96-2.94-.93.04-2.06.62-2.72 1.4-.58.68-1.1 1.79-.96 2.84 1.04.08 2.09-.52 2.72-1.3z" />
      </svg>
    );
  }
  if (os === "windows") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 24 24"
        fill="currentColor"
        aria-hidden="true"
        className={cn("shrink-0", className)}
      >
        <path d="M4 3.5A2.5 2.5 0 0 0 1.5 6v9.5A2.5 2.5 0 0 0 4 18h6.25l-.65 2H7.5a.75.75 0 0 0 0 1.5h9a.75.75 0 0 0 0-1.5h-2.1l-.65-2H20a2.5 2.5 0 0 0 2.5-2.5V6A2.5 2.5 0 0 0 20 3.5H4Zm0 1.75h16c.41 0 .75.34.75.75v8.25H3.25V6c0-.41.34-.75.75-.75Z" />
        <rect x="4.25" y="6.25" width="15.5" height="7" rx="0.5" fill="currentColor" fillOpacity="0.9" />
      </svg>
    );
  }
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="currentColor"
      aria-hidden="true"
      className={cn("shrink-0", className)}
    >
      <path
        fillRule="evenodd"
        clipRule="evenodd"
        d="M4.5 3.5A2 2 0 0 0 2.5 5.5v3a2 2 0 0 0 2 2h15a2 2 0 0 0 2-2v-3a2 2 0 0 0-2-2h-15Zm2 2.5a1 1 0 1 0 0 2 1 1 0 0 0 0-2Zm3 1a.75.75 0 0 1 .75-.75h7.25a.75.75 0 0 1 0 1.5h-7.25A.75.75 0 0 1 9.5 7Zm-5 6.5a2 2 0 0 0-2 2v3a2 2 0 0 0 2 2h15a2 2 0 0 0 2-2v-3a2 2 0 0 0-2-2h-15Zm2 2.5a1 1 0 1 0 0 2 1 1 0 0 0 0-2Zm3 1a.75.75 0 0 1 .75-.75h7.25a.75.75 0 0 1 0 1.5h-7.25a.75.75 0 0 1-.75-.75Z"
      />
    </svg>
  );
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
