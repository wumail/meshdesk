import { useEffect, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { CheckCircle2, Info, X, XCircle } from "lucide-react";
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
      onClick={() => onChange(!checked)}
      className={cn(
        "relative inline-flex h-[22px] w-[38px] shrink-0 items-center rounded-full border transition-all duration-200",
        checked
          ? "border-teal-300/45 bg-teal-400/25 shadow-[0_0_18px_-6px_rgba(94,234,212,0.7)]"
          : "border-slate-500/25 bg-slate-700/40",
        disabled && "opacity-40",
      )}
    >
      <span
        className={cn(
          "inline-block h-[16px] w-[16px] transform rounded-full bg-slate-200 shadow transition-transform duration-200",
          checked ? "translate-x-[18px] bg-teal-100" : "translate-x-[3px] bg-slate-400",
        )}
      />
    </button>
  );
}

// ---------------------------------------------------------------------------
// Modal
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
      className="overlay flex items-start justify-center overflow-y-auto p-4 sm:items-center sm:p-8"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        className={cn(
          "modal-card glass-strong relative w-full overflow-hidden rounded-2xl",
          width,
        )}
        role="dialog"
        aria-modal="true"
        aria-label={title}
      >
        <div className="flex items-start gap-3 border-b border-white/[0.07] px-5 py-4">
          {icon ? (
            <div className="mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-teal-300/20 bg-teal-400/10 text-teal-200">
              {icon}
            </div>
          ) : null}
          <div className="min-w-0 flex-1">
            <h2 className="text-[15px] font-semibold tracking-tight text-slate-100">{title}</h2>
            {subtitle ? <p className="mt-1 text-[11.5px] leading-relaxed text-slate-400">{subtitle}</p> : null}
          </div>
          <button type="button" className="btn btn-ghost btn-icon" onClick={onClose} aria-label="关闭">
            <X size={15} />
          </button>
        </div>
        <div className="max-h-[72vh] overflow-y-auto scroll-thin px-5 py-4">{children}</div>
        {footer ? (
          <div className="flex items-center justify-end gap-2 border-t border-white/[0.07] bg-black/20 px-5 py-3.5">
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
  success: <CheckCircle2 size={15} className="text-teal-300" />,
  error: <XCircle size={15} className="text-rose-300" />,
  info: <Info size={15} className="text-indigo-300" />,
};

export function ToastStack() {
  const { toasts, dismissToast } = useMesh();
  if (toasts.length === 0) return null;
  return (
    <div className="pointer-events-none fixed bottom-5 right-5 z-[120] flex w-[min(92vw,380px)] flex-col gap-2">
      {toasts.map((toast) => (
        <div
          key={toast.id}
          className={cn(
            "toast pointer-events-auto flex items-start gap-2.5 rounded-xl border px-3.5 py-3 shadow-2xl backdrop-blur-xl",
            toast.kind === "success" && "border-teal-300/25 bg-[#0b1a1a]/95",
            toast.kind === "error" && "border-rose-400/25 bg-[#1a0d13]/95",
            toast.kind === "info" && "border-indigo-400/25 bg-[#0d1224]/95",
          )}
        >
          <div className="mt-0.5">{TOAST_ICON[toast.kind]}</div>
          <p className="flex-1 text-[12px] leading-relaxed text-slate-200">{toast.message}</p>
          <button
            type="button"
            className="text-slate-500 transition hover:text-slate-200"
            onClick={() => dismissToast(toast.id)}
            aria-label="关闭提示"
          >
            <X size={13} />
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
  teal: "bg-gradient-to-r from-teal-400 to-emerald-300",
  indigo: "bg-gradient-to-r from-indigo-400 to-violet-400",
  amber: "bg-gradient-to-r from-amber-400 to-orange-400",
  rose: "bg-gradient-to-r from-rose-400 to-pink-400",
  sky: "bg-gradient-to-r from-sky-400 to-cyan-300",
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
      <div className={cn("meter-fill", TONE_CLASS[tone])} style={{ width: `${safe}%` }} />
    </div>
  );
}

// ---------------------------------------------------------------------------
// Status dot
// ---------------------------------------------------------------------------

export function StatusDot({ status, className }: { status: PeerStatus; className?: string }) {
  const color =
    status === "online"
      ? "bg-teal-300 text-teal-300"
      : status === "isolated"
        ? "bg-amber-300 text-amber-300"
        : status === "pairing"
          ? "bg-indigo-300 text-indigo-300"
          : "bg-slate-500 text-slate-500";
  return <span className={cn("pulse-dot inline-block h-[7px] w-[7px] rounded-full", color, className)} />;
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
          {!mac && index > 0 ? <span className="text-[9px] text-slate-600">+</span> : null}
          <kbd className={cn("kbd", accent && "kbd-accent", size === "sm" && "h-[19px] min-w-[19px] text-[9px]")}>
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
        "flex flex-col items-center justify-center rounded-xl border border-dashed border-white/[0.09] bg-white/[0.015] text-center",
        compact ? "px-4 py-8" : "px-6 py-14",
      )}
    >
      <div className="mb-3 flex h-11 w-11 items-center justify-center rounded-xl border border-white/[0.08] bg-white/[0.03] text-slate-400">
        {icon}
      </div>
      <p className="text-[13px] font-medium text-slate-200">{title}</p>
      {description ? (
        <p className="mt-1.5 max-w-sm text-[11.5px] leading-relaxed text-slate-500">{description}</p>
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
  eyebrow,
  right,
  icon,
}: {
  title: string;
  eyebrow?: string;
  right?: ReactNode;
  icon?: ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-3 border-b border-white/[0.06] px-4 py-3">
      <div className="flex min-w-0 items-center gap-2.5">
        {icon ? <span className="text-slate-500">{icon}</span> : null}
        <div className="min-w-0">
          {eyebrow ? <div className="panel-title mb-1">{eyebrow}</div> : null}
          <h3 className="truncate text-[12.5px] font-semibold tracking-tight text-slate-200">{title}</h3>
        </div>
      </div>
      {right ? <div className="flex shrink-0 items-center gap-1.5">{right}</div> : null}
    </div>
  );
}

export function PageHeader({
  eyebrow,
  title,
  description,
  actions,
}: {
  eyebrow: string;
  title: string;
  description: string;
  actions?: ReactNode;
}) {
  return (
    <div className="flex flex-wrap items-end justify-between gap-4">
      <div className="min-w-0">
        <div className="panel-title mb-2 flex items-center gap-2">
          <span className="inline-block h-[1px] w-5 bg-teal-300/60" />
          {eyebrow}
        </div>
        <h1 className="text-[22px] font-semibold tracking-[-0.02em] text-slate-50">{title}</h1>
        <p className="mt-1.5 max-w-2xl text-[12px] leading-relaxed text-slate-400">{description}</p>
      </div>
      {actions ? <div className="flex flex-wrap items-center gap-2">{actions}</div> : null}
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
