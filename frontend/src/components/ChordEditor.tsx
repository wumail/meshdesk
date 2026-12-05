import { useEffect, useState } from "react";
import { Radio } from "lucide-react";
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
    <div className={cn("surface-flat p-2.5", compact && "p-2")}>
      <div className="flex flex-wrap items-center gap-1.5">
        {MODIFIER_ROLES.map((role) => (
          <button
            key={role}
            type="button"
            onClick={() => toggleMod(role)}
            className={cn(
              "h-[26px] rounded-[6px] border px-2 font-mono text-[11.5px] font-medium transition",
              value.mods[role]
                ? "border-blue-400/50 bg-blue-500/20 text-blue-100 shadow-[inset_0_1px_0_rgba(255,255,255,0.1)]"
                : "border-white/10 bg-[#191d26] text-[#8f97a6] hover:border-white/18 hover:text-slate-200",
            )}
          >
            {MODIFIER_ROLE_LABEL[role]}
          </button>
        ))}
        <span className="mx-0.5 text-[12px] text-[#727a8a]">+</span>
        <select
          className="native-select h-[26px] w-[112px] py-0 text-[12px]"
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
            "ml-auto inline-flex h-[26px] items-center gap-1.5 rounded-[6px] border px-2.5 text-[11.5px] font-medium transition",
            capturing
              ? "border-red-400/50 bg-red-500/18 text-red-200"
              : "border-white/12 bg-[#191d26] text-slate-300 hover:border-white/20 hover:text-white",
          )}
          onClick={() => setCapturing((prev) => !prev)}
        >
          <Radio size={12} className={capturing ? "animate-pulse text-red-300" : "text-blue-400"} />
          {capturing ? "按下组合键…" : "录制按键"}
        </button>
      </div>
    </div>
  );
}
