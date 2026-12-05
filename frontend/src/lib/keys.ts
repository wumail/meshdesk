import type {
  KeyChord,
  KeyRemapTestResult,
  LogicalKey,
  ModifierMask,
  ModifierRole,
  ModifierSwap,
  OsKind,
  RemapTarget,
} from "../types/mesh";

export const EMPTY_MODS: ModifierMask = { ctrl: false, alt: false, shift: false, meta: false };

export const MODIFIER_ROLES: ModifierRole[] = ["ctrl", "alt", "shift", "meta"];

export const MODIFIER_ROLE_LABEL: Record<ModifierRole, string> = {
  ctrl: "Ctrl",
  alt: "Alt",
  shift: "Shift",
  meta: "Meta",
};

export const IDENTITY_SWAP: ModifierSwap = {
  ctrl: "ctrl",
  alt: "alt",
  shift: "shift",
  meta: "meta",
};

export const LETTER_KEYS: LogicalKey[] = "abcdefghijklmnopqrstuvwxyz".split("") as LogicalKey[];
export const DIGIT_KEYS: LogicalKey[] = Array.from({ length: 10 }, (_, i) => `key${i}` as LogicalKey);
export const FUNCTION_KEYS: LogicalKey[] = Array.from({ length: 24 }, (_, i) => `f${i + 1}` as LogicalKey);

export const KEY_GROUPS: Array<{ label: string; keys: LogicalKey[] }> = [
  { label: "字母 Letters", keys: LETTER_KEYS },
  { label: "数字 Digits", keys: DIGIT_KEYS },
  { label: "功能键 Function", keys: FUNCTION_KEYS.slice(0, 12) },
  {
    label: "编辑 / 导航",
    keys: [
      "enter", "escape", "backspace", "tab", "space", "delete", "insert",
      "home", "end", "page_up", "page_down",
      "arrow_up", "arrow_down", "arrow_left", "arrow_right",
    ],
  },
  {
    label: "符号 Symbols",
    keys: [
      "minus", "equal", "left_bracket", "right_bracket", "backslash",
      "semicolon", "quote", "grave", "comma", "period", "slash",
    ],
  },
  {
    label: "小键盘 Numpad",
    keys: [
      "num_lock", "numpad0", "numpad1", "numpad2", "numpad3", "numpad4",
      "numpad5", "numpad6", "numpad7", "numpad8", "numpad9",
      "numpad_add", "numpad_subtract", "numpad_multiply", "numpad_divide",
      "numpad_decimal", "numpad_enter",
    ],
  },
];

const KEY_LABELS: Record<LogicalKey, string> = {
  a: "A", b: "B", c: "C", d: "D", e: "E", f: "F", g: "G", h: "H", i: "I", j: "J",
  k: "K", l: "L", m: "M", n: "N", o: "O", p: "P", q: "Q", r: "R", s: "S", t: "T",
  u: "U", v: "V", w: "W", x: "X", y: "Y", z: "Z",
  key0: "0", key1: "1", key2: "2", key3: "3", key4: "4",
  key5: "5", key6: "6", key7: "7", key8: "8", key9: "9",
  f1: "F1", f2: "F2", f3: "F3", f4: "F4", f5: "F5", f6: "F6", f7: "F7", f8: "F8",
  f9: "F9", f10: "F10", f11: "F11", f12: "F12", f13: "F13", f14: "F14", f15: "F15",
  f16: "F16", f17: "F17", f18: "F18", f19: "F19", f20: "F20", f21: "F21", f22: "F22",
  f23: "F23", f24: "F24",
  enter: "Enter", escape: "Esc", backspace: "Backspace", tab: "Tab", space: "Space",
  minus: "-", equal: "=", left_bracket: "[", right_bracket: "]", backslash: "\\",
  semicolon: ";", quote: "'", grave: "`", comma: ",", period: ".", slash: "/",
  caps_lock: "CapsLock",
  insert: "Insert", delete: "Delete", home: "Home", end: "End",
  page_up: "PageUp", page_down: "PageDown",
  arrow_up: "↑", arrow_down: "↓", arrow_left: "←", arrow_right: "→",
  print_screen: "PrintScreen", scroll_lock: "ScrollLock", pause: "Pause",
  num_lock: "NumLock",
  numpad0: "Num0", numpad1: "Num1", numpad2: "Num2", numpad3: "Num3", numpad4: "Num4",
  numpad5: "Num5", numpad6: "Num6", numpad7: "Num7", numpad8: "Num8", numpad9: "Num9",
  numpad_add: "Num+", numpad_subtract: "Num-", numpad_multiply: "Num*",
  numpad_divide: "Num/", numpad_decimal: "Num.", numpad_enter: "NumEnter",
  left_ctrl: "L-Ctrl", right_ctrl: "R-Ctrl", left_alt: "L-Alt", right_alt: "R-Alt",
  left_shift: "L-Shift", right_shift: "R-Shift", left_meta: "L-Meta", right_meta: "R-Meta",
  volume_up: "Vol+", volume_down: "Vol-", volume_mute: "Mute",
  media_play_pause: "Play/Pause", media_next: "Next", media_prev: "Prev",
};

export function keyLabel(key: LogicalKey): string {
  return KEY_LABELS[key] ?? key;
}

const CODE_MAP: Record<string, LogicalKey> = {
  KeyA: "a", KeyB: "b", KeyC: "c", KeyD: "d", KeyE: "e", KeyF: "f", KeyG: "g",
  KeyH: "h", KeyI: "i", KeyJ: "j", KeyK: "k", KeyL: "l", KeyM: "m", KeyN: "n",
  KeyO: "o", KeyP: "p", KeyQ: "q", KeyR: "r", KeyS: "s", KeyT: "t", KeyU: "u",
  KeyV: "v", KeyW: "w", KeyX: "x", KeyY: "y", KeyZ: "z",
  Digit0: "key0", Digit1: "key1", Digit2: "key2", Digit3: "key3", Digit4: "key4",
  Digit5: "key5", Digit6: "key6", Digit7: "key7", Digit8: "key8", Digit9: "key9",
  Numpad0: "numpad0", Numpad1: "numpad1", Numpad2: "numpad2", Numpad3: "numpad3",
  Numpad4: "numpad4", Numpad5: "numpad5", Numpad6: "numpad6", Numpad7: "numpad7",
  Numpad8: "numpad8", Numpad9: "numpad9",
  Minus: "minus", Equal: "equal", BracketLeft: "left_bracket", BracketRight: "right_bracket",
  Backslash: "backslash", Semicolon: "semicolon", Quote: "quote", Backquote: "grave",
  Comma: "comma", Period: "period", Slash: "slash",
  Enter: "enter", NumpadEnter: "numpad_enter", Escape: "escape", Backspace: "backspace",
  Tab: "tab", Space: "space", CapsLock: "caps_lock", Insert: "insert", Delete: "delete",
  Home: "home", End: "end", PageUp: "page_up", PageDown: "page_down",
  ArrowUp: "arrow_up", ArrowDown: "arrow_down", ArrowLeft: "arrow_left", ArrowRight: "arrow_right",
  PrintScreen: "print_screen", ScrollLock: "scroll_lock", Pause: "pause", NumLock: "num_lock",
  NumpadAdd: "numpad_add", NumpadSubtract: "numpad_subtract", NumpadMultiply: "numpad_multiply",
  NumpadDivide: "numpad_divide", NumpadDecimal: "numpad_decimal",
  AudioVolumeUp: "volume_up", AudioVolumeDown: "volume_down", AudioVolumeMute: "volume_mute",
  MediaPlayPause: "media_play_pause", MediaTrackNext: "media_next", MediaTrackPrevious: "media_prev",
};

const KEY_MAP: Record<string, LogicalKey> = {
  " ": "space", Enter: "enter", Escape: "escape", Backspace: "backspace", Tab: "tab",
  Delete: "delete", Insert: "insert", Home: "home", End: "end", PageUp: "page_up",
  PageDown: "page_down", ArrowUp: "arrow_up", ArrowDown: "arrow_down",
  ArrowLeft: "arrow_left", ArrowRight: "arrow_right", CapsLock: "caps_lock",
  PrintScreen: "print_screen", ScrollLock: "scroll_lock", Pause: "pause", NumLock: "num_lock",
  "-": "minus", "=": "equal", "[": "left_bracket", "]": "right_bracket", "\\": "backslash",
  ";": "semicolon", "'": "quote", "`": "grave", ",": "comma", ".": "period", "/": "slash",
};

const MODIFIER_KEYS = new Set([
  "Control", "Alt", "Shift", "Meta", "OS", "AltGraph", "CapsLock", "Fn", "FnLock",
  "Hyper", "Super", "Symbol", "SymbolLock",
]);

/** Converts a DOM keydown event into the frozen LogicalKey vocabulary. */
export function keyboardEventToChord(event: KeyboardEvent): KeyChord | null {
  if (MODIFIER_KEYS.has(event.key)) return null;

  let key: LogicalKey | undefined = CODE_MAP[event.code];
  if (!key && /^F([1-9]|1[0-9]|2[0-4])$/.test(event.key)) {
    key = event.key.toLowerCase() as LogicalKey;
  }
  if (!key && event.key.length === 1) {
    const lower = event.key.toLowerCase();
    if (/^[a-z]$/.test(lower)) key = lower as LogicalKey;
    else if (/^[0-9]$/.test(lower)) key = `key${lower}` as LogicalKey;
    else key = KEY_MAP[event.key];
  }
  if (!key) key = KEY_MAP[event.key];
  if (!key) return null;

  return {
    key,
    mods: {
      ctrl: event.ctrlKey,
      alt: event.altKey,
      shift: event.shiftKey,
      meta: event.metaKey,
    },
  };
}

export function modsEqual(a: ModifierMask, b: ModifierMask): boolean {
  return a.ctrl === b.ctrl && a.alt === b.alt && a.shift === b.shift && a.meta === b.meta;
}

export function chordsEqual(a: KeyChord, b: KeyChord): boolean {
  return a.key === b.key && modsEqual(a.mods, b.mods);
}

export function maskToRoles(mask: ModifierMask): ModifierRole[] {
  return MODIFIER_ROLES.filter((role) => mask[role]);
}

export function rolesToMask(roles: ModifierRole[]): ModifierMask {
  return {
    ctrl: roles.includes("ctrl"),
    alt: roles.includes("alt"),
    shift: roles.includes("shift"),
    meta: roles.includes("meta"),
  };
}

/** Applies a physical modifier -> target role swap to a modifier mask. */
export function applyModifierSwap(mask: ModifierMask, swap: ModifierSwap): ModifierMask {
  const out: ModifierMask = { ...EMPTY_MODS };
  for (const physical of MODIFIER_ROLES) {
    if (mask[physical]) out[swap[physical]] = true;
  }
  return out;
}

export function formatChordParts(chord: KeyChord, os?: OsKind): string[] {
  const mac = os === "mac_os";
  const parts: string[] = [];
  if (chord.mods.ctrl) parts.push(mac ? "⌃" : "Ctrl");
  if (chord.mods.alt) parts.push(mac ? "⌥" : "Alt");
  if (chord.mods.shift) parts.push(mac ? "⇧" : "Shift");
  if (chord.mods.meta) parts.push(mac ? "⌘" : "Meta");
  parts.push(keyLabel(chord.key));
  return parts;
}

export function formatChord(chord: KeyChord, os?: OsKind): string {
  const parts = formatChordParts(chord, os);
  if (os === "mac_os") return parts.join(" ");
  return parts.join(" + ");
}

export function formatTarget(target: RemapTarget, os?: OsKind): string {
  switch (target.kind) {
    case "chord":
      return formatChord(target.value, os);
    case "swallow":
      return "吞掉 / Swallow";
    case "passthrough":
      return "原样透传 / Passthrough";
  }
}

export function chordSummary(result: KeyRemapTestResult, sourceOs: OsKind, targetOs: OsKind): string {
  return `${formatChord(result.output.kind === "chord" ? result.output.value : { key: "escape", mods: EMPTY_MODS }, sourceOs)} → ${formatTarget(result.output, targetOs)}`;
}

export function emptyChord(key: LogicalKey = "c"): KeyChord {
  return { key, mods: { ...EMPTY_MODS } };
}

export function cloneChord(chord: KeyChord): KeyChord {
  return { key: chord.key, mods: { ...chord.mods } };
}
