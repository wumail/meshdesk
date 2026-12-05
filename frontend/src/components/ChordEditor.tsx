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
    <div className={cn("surface-flat p-2", compact && "p-1.5")}>
      <div className="flex flex-wrap items-center gap-1">
        {MODIFIER_ROLES.map((role) => (
          <button
            key={role}
            type="button"
            onClick={() => toggleMod(role)}
            className={cn(
              "h-[22px] rounded-[4px] border px-1.5 font-mono text-[11px] transition",
              value.mods[role]
                ? "border-blue-400/45 bg-blue-500/15 text-blue-100"
                : "border-white/10 bg-white/[0.02] text-slate-500 hover:text-slate-300",
            )}
          >
            {MODIFIER_ROLE_LABEL[role]}
          </button>
        ))}
        <span className="mx-0.5 text-[11px] text-slate-600">+</span>
        <select
          className="native-select h-[24px] w-[100px] py-0 text-[11px]"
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
            "ml-auto inline-flex h-[22px] items-center gap-1 rounded-[4px] border px-1.5 text-[11px] transition",
            capturing
              ? "border-red-400/45 bg-red-500/15 text-red-200"
              : "border-white/10 bg-white/[0.03] text-slate-400 hover:text-slate-200",
          )}
          onClick={() => setCapturing((prev) => !prev)}
        >
          {capturing ? <Radio size={10} className="animate-pulse" /> : <RotateCcw size={10} />}
          {capturing ? "按下组合键…" : "录制"}
        </button>
      </div>
    </div>
  );
}
