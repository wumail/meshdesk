import { useEffect, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { AlertCircle, CheckCircle2, Info, X, XCircle } from "lucide-react";
import type { KeyChord, OsKind, PeerStatus } from "../types/mesh";
import { formatChordParts } from "../lib/keys";
import { cn } from "../lib/utils";
import { useMesh, type ToastKind } from "../store/MeshProvider";

// ---------------------------------------------------------------------------
// Switch
// ---------------------------------------------------------------------------

export function Switch({
  checked,
  onChange,
  disabled = false,
  label,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
  label?: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      data-checked={checked}
      onClick={() => onChange(!checked)}
      className="switch"
    >
      <span className="switch-thumb" />
    </button>
  );
}

// ---------------------------------------------------------------------------
// Native sheet / modal
// ---------------------------------------------------------------------------

export function Modal({
  open,
  onClose,
  title,
  subtitle,
  icon,
  children,
  footer,
  width = "max-w-2xl",
}: {
  open: boolean;
  onClose: () => void;
  title: string;
  subtitle?: string;
  icon?: ReactNode;
  children: ReactNode;
  footer?: ReactNode;
  width?: string;
}) {
  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose]);

  if (!open) return null;

  return createPortal(
    <div
      className="overlay flex items-start justify-center overflow-y-auto p-6 pt-[10vh]"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        className={cn("native-sheet relative w-full overflow-hidden", width)}
        role="dialog"
        aria-modal="true"
        aria-label={title}
      >
        <div className="flex items-start gap-3 border-b border-hairline px-5 py-4">
          {icon ? (
            <div className="mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-white/10 bg-white/[0.05] text-slate-200">
              {icon}
            </div>
          ) : null}
          <div className="min-w-0 flex-1">
            <h2 className="text-[14px] font-semibold text-slate-100">{title}</h2>
            {subtitle ? <p className="mt-0.5 text-[12px] leading-relaxed text-[#8f97a6]">{subtitle}</p> : null}
          </div>
          <button type="button" className="icon-btn" onClick={onClose} aria-label="关闭">
            <X size={15} />
          </button>
        </div>
        <div className="max-h-[70vh] overflow-y-auto scroll-thin px-5 py-4">{children}</div>
        {footer ? (
          <div className="flex items-center justify-end gap-2 border-t border-hairline bg-black/20 px-5 py-3">
            {footer}
          </div>
        ) : null}
      </div>
    </div>,
    document.body,
  );
}

// ---------------------------------------------------------------------------
// Toasts
// ---------------------------------------------------------------------------

const TOAST_ICON: Record<ToastKind, ReactNode> = {
  success: <CheckCircle2 size={15} className="text-emerald-400" />,
  error: <XCircle size={15} className="text-red-400" />,
  info: <Info size={15} className="text-blue-400" />,
};

export function ToastStack({ compact = false }: { compact?: boolean }) {
  const { toasts, dismissToast } = useMesh();
  const visible = compact ? toasts.slice(-1) : toasts;
  if (visible.length === 0) return null;
  return (
    <div
      className={cn(
        "pointer-events-none fixed z-[120] flex flex-col gap-2",
        compact
          ? "left-3 right-3 top-[48px]"
          : "bottom-9 right-4 w-[min(92vw,360px)]",
      )}
    >
      {visible.map((toast) => (
        <div
          key={toast.id}
          className={cn(
            "toast flex items-center gap-2 rounded-lg border shadow-2xl backdrop-blur-md",
            compact
              ? `mini-toast mini-toast-${toast.kind} pointer-events-none px-2.5 py-1.5`
              : "pointer-events-auto items-start gap-2.5 px-3 py-2.5",
            !compact && toast.kind === "success" && "border-emerald-400/25 bg-[#111c19]/95",
            !compact && toast.kind === "error" && "border-red-400/25 bg-[#1d1215]/95",
            !compact && toast.kind === "info" && "border-white/12 bg-[#191d26]/95",
          )}
        >
          <div className={cn("shrink-0", !compact && "mt-0.5")}>{TOAST_ICON[toast.kind]}</div>
          <p
            className={cn(
              compact
                ? "mini-toast-text flex-1 truncate text-[11px]"
                : "flex-1 text-[12px] leading-relaxed text-slate-200",
            )}
          >
            {toast.message}
          </p>
          {!compact && (
            <button
              type="button"
              className="mt-0.5 text-[#7d8696] transition hover:text-slate-200"
              onClick={() => dismissToast(toast.id)}
              aria-label="关闭提示"
            >
              <X size={13} />
            </button>
          )}
        </div>
      ))}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Meter
// ---------------------------------------------------------------------------

const TONE_CLASS: Record<string, string> = {
  teal: "bg-emerald-500",
  emerald: "bg-emerald-500",
  blue: "bg-blue-500",
  indigo: "bg-blue-500",
  amber: "bg-amber-500",
  rose: "bg-red-500",
  red: "bg-red-500",
  sky: "bg-cyan-500",
  gray: "bg-slate-500",
};

export function Meter({
  value,
  tone = "teal",
  className,
}: {
  value: number;
  tone?: keyof typeof TONE_CLASS;
  className?: string;
}) {
  const safe = Math.max(0, Math.min(100, Number.isFinite(value) ? value : 0));
  return (
    <div className={cn("meter", className)}>
      <div className={cn("meter-fill", TONE_CLASS[tone] ?? TONE_CLASS.teal)} style={{ width: `${safe}%` }} />
    </div>
  );
}

// ---------------------------------------------------------------------------
// Status dot
// ---------------------------------------------------------------------------

export function StatusDot({ status, className }: { status: PeerStatus; className?: string }) {
  const color =
    status === "online"
      ? "bg-emerald-500 shadow-[0_0_0_2px_rgba(16,185,129,0.2)]"
      : status === "isolated"
        ? "bg-amber-500 shadow-[0_0_0_2px_rgba(245,158,11,0.2)]"
        : status === "pairing"
          ? "bg-blue-500 shadow-[0_0_0_2px_rgba(59,130,246,0.2)]"
          : "bg-slate-500";
  return <span className={cn("inline-block h-2 w-2 shrink-0 rounded-full", color, className)} />;
}

// ---------------------------------------------------------------------------
// Keycaps
// ---------------------------------------------------------------------------

export function Keycaps({
  chord,
  os,
  accent = false,
  size = "md",
}: {
  chord: KeyChord;
  os?: OsKind;
  accent?: boolean;
  size?: "sm" | "md";
}) {
  const parts = formatChordParts(chord, os);
  const mac = os === "mac_os";
  return (
    <span className="inline-flex flex-wrap items-center gap-1">
      {parts.map((part, index) => (
        <span key={`${part}-${index}`} className="inline-flex items-center gap-1">
          {!mac && index > 0 ? <span className="text-[11px] text-[#727a8a]">+</span> : null}
          <kbd
            className={cn(
              "native-kbd",
              size === "sm" && "native-kbd-sm",
              accent && "native-kbd-accent",
            )}
          >
            {part}
          </kbd>
        </span>
      ))}
    </span>
  );
}

// ---------------------------------------------------------------------------
// Empty state
// ---------------------------------------------------------------------------

export function EmptyState({
  icon,
  title,
  description,
  action,
  compact = false,
}: {
  icon: ReactNode;
  title: string;
  description?: string;
  action?: ReactNode;
  compact?: boolean;
}) {
  return (
    <div
      className={cn(
        "flex flex-col items-center justify-center text-center",
        compact ? "px-4 py-7" : "px-6 py-12",
      )}
    >
      <div className="mb-3 flex h-10 w-10 items-center justify-center rounded-xl border border-hairline bg-white/[0.04] text-[#8f97a6]">
        {icon}
      </div>
      <p className="text-[13px] font-semibold text-slate-200">{title}</p>
      {description ? (
        <p className="mt-1.5 max-w-sm text-[12px] leading-relaxed text-[#7d8696]">{description}</p>
      ) : null}
      {action ? <div className="mt-4">{action}</div> : null}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Small layout helpers
// ---------------------------------------------------------------------------

export function PanelHeader({
  title,
  right,
  icon,
}: {
  title: string;
  eyebrow?: string;
  right?: ReactNode;
  icon?: ReactNode;
}) {
  return (
    <div className="pane-head">
      <div className="flex min-w-0 items-center gap-2">
        {icon ? <span className="text-[#8f97a6]">{icon}</span> : null}
        <span className="truncate text-[12.5px] font-semibold text-slate-200">{title}</span>
      </div>
      {right ? <div className="flex shrink-0 items-center gap-1.5">{right}</div> : null}
    </div>
  );
}

export function InlineNotice({
  kind = "info",
  children,
}: {
  kind?: "info" | "warn" | "danger";
  children: ReactNode;
}) {
  return (
    <div
      className={cn(
        "flex items-start gap-2 rounded-lg border px-3 py-2 text-[12px] leading-relaxed",
        kind === "info" && "border-blue-400/25 bg-blue-400/[0.07] text-blue-200/90",
        kind === "warn" && "border-amber-400/25 bg-amber-400/[0.07] text-amber-200/90",
        kind === "danger" && "border-red-400/25 bg-red-400/[0.07] text-red-200/90",
      )}
    >
      {kind === "info" ? (
        <Info size={14} className="mt-0.5 shrink-0" />
      ) : (
        <AlertCircle size={14} className="mt-0.5 shrink-0" />
      )}
      <div className="min-w-0">{children}</div>
    </div>
  );
}

export function useAutoFocus<T extends HTMLElement>(active: boolean) {
  const ref = useRef<T | null>(null);
  useEffect(() => {
    if (active) ref.current?.focus();
  }, [active]);
  return ref;
}
