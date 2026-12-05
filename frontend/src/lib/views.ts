export type ViewKey = "topology" | "keymap" | "clipboard" | "terminal" | "audit";

export interface ViewDefinition {
  key: ViewKey;
  label: string;
  hint: string;
  shortcut: string;
}

export const VIEWS: ViewDefinition[] = [
  { key: "topology", label: "拓扑", hint: "多机拓扑与监视器排布", shortcut: "⌘1" },
  { key: "keymap", label: "键位", hint: "键位映射工作室", shortcut: "⌘2" },
  { key: "clipboard", label: "剪贴板", hint: "剪贴板与文件直传", shortcut: "⌘3" },
  { key: "terminal", label: "终端", hint: "远程终端与通用任务", shortcut: "⌘4" },
  { key: "audit", label: "审计", hint: "审计与设备监控", shortcut: "⌘5" },
];

export interface TerminalRequest {
  nodeId: string;
  nonce: number;
}

export interface DesktopPageProps {
  onOpenTerminal: (nodeId: string) => void;
  terminalRequest?: TerminalRequest | null;
}

export function isMacPlatform(): boolean {
  if (typeof navigator === "undefined") return false;
  const platform = navigator.platform ?? "";
  return /mac/i.test(platform) || /mac os x/i.test(navigator.userAgent);
}
