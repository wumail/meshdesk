import { useEffect, useState } from "react";
import { Radio, RotateCcw } from "lucide-react";
import type { KeyChord, LogicalKey, ModifierMask } from "../types/mesh";
import { KEY_GROUPS, MODIFIER_ROLES, MODIFIER_ROLE_LABEL, keyboardEventToChord, keyLabel } from "../lib/keys";
import { cn } from "../lib/utils";

export function ChordEditor({
  value,
  onChange,
  compact = false,
}: {
  value: KeyChord;
  onChange: (next: KeyChord) => void;
  compact?: boolean;
}) {
  const [capturing, setCapturing] = useState(false);

  useEffect(() => {
    if (!capturing) return;
    const onKeyDown = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.key === "Escape" && !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey) {
        setCapturing(false);
        return;
      }
      const chord = keyboardEventToChord(event);
      if (!chord) return;
      onChange(chord);
      setCapturing(false);
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [capturing, onChange]);

  const toggleMod = (role: keyof ModifierMask) => {
    onChange({ ...value, mods: { ...value.mods, [role]: !value.mods[role] } });
  };

  return (
    <div className={cn("rounded-xl border border-white/[0.08] bg-black/20 p-2.5", compact && "p-2")}>
      <div className="flex flex-wrap items-center gap-1.5">
        {MODIFIER_ROLES.map((role) => (
          <button
            key={role}
            type="button"
            onClick={() => toggleMod(role)}
            className={cn(
              "h-[24px] rounded-md border px-2 font-mono text-[10px] transition",
              value.mods[role]
                ? "border-teal-300/40 bg-teal-400/15 text-teal-100"
                : "border-white/10 bg-white/[0.025] text-slate-500 hover:text-slate-300",
            )}
          >
            {MODIFIER_ROLE_LABEL[role]}
          </button>
        ))}
        <span className="mx-0.5 text-[10px] text-slate-600">+</span>
        <select
          className="field field-mono h-[28px] w-[112px] py-0 text-[11px]"
          value={value.key}
          onChange={(event) => onChange({ ...value, key: event.target.value as LogicalKey })}
        >
          {KEY_GROUPS.map((group) => (
            <optgroup key={group.label} label={group.label}>
              {group.keys.map((key) => (
                <option key={key} value={key}>
                  {keyLabel(key)}
                </option>
              ))}
            </optgroup>
          ))}
        </select>
        <button
          type="button"
          className={cn(
            "ml-auto inline-flex h-[26px] items-center gap-1.5 rounded-md border px-2 text-[10px] transition",
            capturing
              ? "border-rose-300/45 bg-rose-400/15 text-rose-100"
              : "border-white/10 bg-white/[0.03] text-slate-400 hover:text-slate-200",
          )}
          onClick={() => setCapturing((prev) => !prev)}
        >
          {capturing ? <Radio size={11} className="animate-pulse" /> : <RotateCcw size={11} />}
          {capturing ? "按下组合键…" : "录制"}
        </button>
      </div>
    </div>
  );
}
