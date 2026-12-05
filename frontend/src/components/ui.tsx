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
      className="overlay flex items-start justify-center overflow-y-auto p-6 pt-[12vh]"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div className={cn("native-sheet relative w-full overflow-hidden", width)} role="dialog" aria-modal="true" aria-label={title}>
        <div className="flex items-start gap-3 border-b border-hairline px-4 py-3">
          {icon ? (
            <div className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-md border border-hairline bg-white/[0.04] text-slate-300">
              {icon}
            </div>
          ) : null}
          <div className="min-w-0 flex-1">
            <h2 className="text-[13px] font-semibold text-slate-100">{title}</h2>
            {subtitle ? <p className="mt-0.5 text-[11px] leading-relaxed text-slate-500">{subtitle}</p> : null}
          </div>
          <button type="button" className="icon-btn" onClick={onClose} aria-label="关闭">
            <X size={13} />
          </button>
        </div>
        <div className="max-h-[68vh] overflow-y-auto scroll-thin px-4 py-3">{children}</div>
        {footer ? (
          <div className="flex items-center justify-end gap-2 border-t border-hairline bg-black/15 px-4 py-2.5">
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
  success: <CheckCircle2 size={13} className="text-emerald-400" />,
  error: <XCircle size={13} className="text-red-400" />,
  info: <Info size={13} className="text-blue-400" />,
};

export function ToastStack() {
  const { toasts, dismissToast } = useMesh();
  if (toasts.length === 0) return null;
  return (
    <div className="pointer-events-none fixed bottom-8 right-3 z-[120] flex w-[min(92vw,340px)] flex-col gap-1.5">
      {toasts.map((toast) => (
        <div
          key={toast.id}
          className={cn(
            "toast pointer-events-auto flex items-start gap-2 rounded-md border px-2.5 py-2 shadow-2xl",
            toast.kind === "success" && "border-emerald-400/25 bg-[#111a18]",
            toast.kind === "error" && "border-red-400/25 bg-[#1a1113]",
            toast.kind === "info" && "border-white/10 bg-[#1b1f29]",
          )}
        >
          <div className="mt-0.5">{TOAST_ICON[toast.kind]}</div>
          <p className="flex-1 text-[11px] leading-relaxed text-slate-300">{toast.message}</p>
          <button
            type="button"
            className="text-slate-600 transition hover:text-slate-300"
            onClick={() => dismissToast(toast.id)}
            aria-label="关闭提示"
          >
            <X size={11} />
          </button>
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
      ? "bg-emerald-500"
      : status === "isolated"
        ? "bg-amber-500"
        : status === "pairing"
          ? "bg-blue-500"
          : "bg-slate-600";
  return <span className={cn("inline-block h-[6px] w-[6px] shrink-0 rounded-full", color, className)} />;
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
    <span className="inline-flex flex-wrap items-center gap-0.5">
      {parts.map((part, index) => (
        <span key={`${part}-${index}`} className="inline-flex items-center gap-0.5">
          {!mac && index > 0 ? <span className="text-[11px] text-slate-600">+</span> : null}
          <kbd
            className={cn(
              "native-kbd",
              accent && "native-kbd-accent",
              size === "sm" && "h-[16px] min-w-[16px] px-1 text-[11px]",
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
        compact ? "px-3 py-6" : "px-6 py-12",
      )}
    >
      <div className="mb-2 flex h-8 w-8 items-center justify-center rounded-md border border-hairline bg-white/[0.03] text-slate-500">
        {icon}
      </div>
      <p className="text-[12px] font-medium text-slate-300">{title}</p>
      {description ? (
        <p className="mt-1 max-w-sm text-[11px] leading-relaxed text-slate-600">{description}</p>
      ) : null}
      {action ? <div className="mt-3">{action}</div> : null}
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
      <div className="flex min-w-0 items-center gap-1.5">
        {icon ? <span className="text-slate-500">{icon}</span> : null}
        <span className="truncate text-[11px] font-medium text-slate-300">{title}</span>
      </div>
      {right ? <div className="flex shrink-0 items-center gap-1">{right}</div> : null}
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
        "flex items-start gap-2 rounded-md border px-2.5 py-1.5 text-[11px] leading-relaxed",
        kind === "info" && "border-blue-400/20 bg-blue-400/[0.06] text-blue-200/80",
        kind === "warn" && "border-amber-400/20 bg-amber-400/[0.06] text-amber-200/80",
        kind === "danger" && "border-red-400/20 bg-red-400/[0.06] text-red-200/80",
      )}
    >
      {kind === "info" ? (
        <Info size={12} className="mt-0.5 shrink-0" />
      ) : (
        <AlertCircle size={12} className="mt-0.5 shrink-0" />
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
