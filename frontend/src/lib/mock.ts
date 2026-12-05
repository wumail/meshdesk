import type {
  AuditEvent,
  AuditSeverity,
  AuditSource,
  ClipboardItem,
  ClipboardSyncMode,
  CustomTaskSpec,
  CustomTaskStatus,
  DiscoveredPeer,
  FileMeta,
  FileTransferRecord,
  HostTelemetry,
  KeyChord,
  KeyRemapTestResult,
  LogicalKey,
  MeshEventName,
  MeshStateSnapshot,
  ModifierMask,
  NodeInfo,
  OsKind,
  PairingSessionInfo,
  PtySessionInfo,
  RemapMatrixConfig,
  RemapProfile,
  RemapTarget,
  ShortcutRule,
  TopologyConfig,
} from "../types/mesh";
import { MOCK_IMAGE_PNG_BASE64 } from "./mockImage";
import { applyModifierSwap, chordsEqual, cloneChord, IDENTITY_SWAP, modsEqual } from "./keys";
import {
  clamp,
  fakeSha256,
  formatBytes,
  formatMb,
  sha256Hex,
  textToBase64,
  uid,
} from "./utils";

type Handler = (payload: unknown) => void;

interface MockPty {
  info: PtySessionInfo;
  node: NodeInfo;
  cwd: string;
  buffer: string;
  shell: string;
  alive: boolean;
}

function clone<T>(value: T): T {
  return structuredClone(value);
}

function isoAgo(minutes: number): string {
  return new Date(Date.now() - minutes * 60_000).toISOString();
}

function mask(partial: Partial<ModifierMask> = {}): ModifierMask {
  return { ctrl: false, alt: false, shift: false, meta: false, ...partial };
}

function chord(key: LogicalKey, partial: Partial<ModifierMask> = {}): KeyChord {
  return { key, mods: mask(partial) };
}

function rule(
  id: string,
  description: string,
  from: KeyChord,
  to: RemapTarget,
  appFilter: string | null = null,
  enabled = true,
): ShortcutRule {
  return { id, enabled, description, from, to, app_filter: appFilter };
}

function targetChord(key: LogicalKey, partial: Partial<ModifierMask> = {}): RemapTarget {
  return { kind: "chord", value: chord(key, partial) };
}

function profile(
  id: string,
  name: string,
  sourceOs: OsKind,
  targetOs: OsKind,
  targetNodeId: string | null,
  rules: ShortcutRule[],
  scrollInvert = false,
): RemapProfile {
  return {
    id,
    name,
    source_os: sourceOs,
    target_os: targetOs,
    target_node_id: targetNodeId,
    modifier_swap: { ctrl: "meta", alt: "alt", shift: "shift", meta: "ctrl" },
    shortcut_rules: rules,
    scroll_invert: scrollInvert,
  };
}

function seedKeymap(): RemapMatrixConfig {
  return {
    panic_hotkey_label: "Ctrl + Alt + Shift + Esc",
    profiles: [
      profile("profile-mac-win", "Mac → Windows", "mac_os", "windows", "win-5070ti", [
        rule("rule-mw-copy", "复制 / Copy", chord("c", { meta: true }), targetChord("c", { ctrl: true })),
        rule("rule-mw-paste", "粘贴 / Paste", chord("v", { meta: true }), targetChord("v", { ctrl: true })),
        rule("rule-mw-cut", "剪切 / Cut", chord("x", { meta: true }), targetChord("x", { ctrl: true })),
        rule("rule-mw-undo", "撤销 / Undo", chord("z", { meta: true }), targetChord("z", { ctrl: true })),
        rule("rule-mw-switch", "应用切换 / App Switcher", chord("tab", { meta: true }), targetChord("tab", { alt: true })),
        rule("rule-mw-quit", "退出应用 / Quit", chord("q", { meta: true }), targetChord("f4", { alt: true })),
        rule("rule-mw-close", "关闭窗口 / Close", chord("w", { meta: true }), targetChord("w", { ctrl: true })),
        rule(
          "rule-mw-term-ctrlc",
          "终端 Ctrl+C 透传 / Terminal interrupt",
          chord("c", { ctrl: true }),
          { kind: "passthrough" },
          "terminal|wezterm|wt.exe|iterm2|tabby",
        ),
      ]),
      profile("profile-win-mac", "Windows → Mac", "windows", "mac_os", null, [
        rule("rule-wm-copy", "复制 / Copy", chord("c", { ctrl: true }), targetChord("c", { meta: true })),
        rule("rule-wm-paste", "粘贴 / Paste", chord("v", { ctrl: true }), targetChord("v", { meta: true })),
        rule("rule-wm-undo", "撤销 / Undo", chord("z", { ctrl: true }), targetChord("z", { meta: true })),
        rule("rule-wm-switch", "应用切换 / App Switcher", chord("tab", { alt: true }), targetChord("tab", { meta: true })),
        rule("rule-wm-close", "关闭窗口 / Close", chord("w", { ctrl: true }), targetChord("w", { meta: true })),
      ]),
      profile("profile-mac-linux", "Mac → Linux", "mac_os", "linux", "linux-devbox", [
        rule("rule-ml-copy", "复制 / Copy", chord("c", { meta: true }), targetChord("c", { ctrl: true })),
        rule("rule-ml-paste", "粘贴 / Paste", chord("v", { meta: true }), targetChord("v", { ctrl: true })),
        rule("rule-ml-tab", "新标签页 / New tab", chord("t", { meta: true }), targetChord("t", { ctrl: true })),
        rule("rule-ml-close", "关闭标签 / Close tab", chord("w", { meta: true }), targetChord("w", { ctrl: true })),
        rule(
          "rule-ml-term-ctrlc",
          "终端 Ctrl+C 透传 / Terminal interrupt",
          chord("c", { ctrl: true }),
          { kind: "passthrough" },
          "terminal|wezterm|gnome-terminal|konsole|alacritty",
        ),
      ]),
    ],
  };
}

function seedState(): MeshStateSnapshot {
  const localId = "macbook-pro-m4";
  const nodes: NodeInfo[] = [
    {
      node_id: localId,
      name: "MacBook Pro M4",
      os: "mac_os",
      role: "desktop",
      addr: "192.168.1.10",
      control_port: 29710,
      input_port: 29711,
      displays: [
        { id: "builtin", x: 0, y: 0, width: 1728, height: 1117, scale: 2, primary: true },
        { id: "studio-display", x: 1728, y: -162, width: 2560, height: 1440, scale: 2, primary: false },
      ],
      status: "online",
      rtt_ms: 0,
      clipboard_mode: "bidirectional",
      scroll_invert: false,
      ssh_enabled: true,
      is_local: true,
      is_elevated: true,
      has_accessibility: false,
    },
    {
      node_id: "win-5070ti",
      name: "WIN-5070Ti",
      os: "windows",
      role: "desktop",
      addr: "192.168.1.21",
      control_port: 29710,
      input_port: 29711,
      displays: [
        { id: "primary", x: 0, y: 0, width: 2560, height: 1440, scale: 1, primary: true },
        { id: "portrait", x: 2560, y: 0, width: 1080, height: 1920, scale: 1, primary: false },
      ],
      status: "online",
      rtt_ms: 4.2,
      clipboard_mode: "bidirectional",
      scroll_invert: true,
      ssh_enabled: false,
      is_local: false,
      is_elevated: false,
      has_accessibility: true,
    },
    {
      node_id: "linux-devbox",
      name: "Linux DevBox Headless",
      os: "linux",
      role: "headless",
      addr: "192.168.1.33",
      control_port: 29710,
      input_port: 29711,
      displays: [{ id: "virtual", x: 0, y: 0, width: 1920, height: 1080, scale: 1, primary: true }],
      status: "online",
      rtt_ms: 1.8,
      clipboard_mode: "send_only",
      scroll_invert: false,
      ssh_enabled: true,
      is_local: false,
      is_elevated: true,
      has_accessibility: true,
    },
  ];

  const telemetry: Record<string, HostTelemetry> = {
    [localId]: {
      node_id: localId,
      cpu_pct: 17.8,
      mem_used_mb: 12_820,
      mem_total_mb: 36_864,
      disk_used_gb: 412.6,
      disk_total_gb: 1_000,
      gpus: [{ name: "Apple M4 GPU · 10-core", util_pct: 21, mem_used_mb: 3_240, mem_total_mb: 16_384, temp_c: 46 }],
      active_ssh_sessions: 0,
      sshd_running: true,
      uptime_sec: 164_820,
      updated_at: new Date().toISOString(),
    },
    "win-5070ti": {
      node_id: "win-5070ti",
      cpu_pct: 38.2,
      mem_used_mb: 18_432,
      mem_total_mb: 65_536,
      disk_used_gb: 812.4,
      disk_total_gb: 2_000,
      gpus: [{ name: "NVIDIA GeForce RTX 5070 Ti · 16GB", util_pct: 63, mem_used_mb: 9_850, mem_total_mb: 16_384, temp_c: 61 }],
      active_ssh_sessions: 0,
      sshd_running: false,
      uptime_sec: 86_400 * 3 + 7_200,
      updated_at: new Date().toISOString(),
    },
    "linux-devbox": {
      node_id: "linux-devbox",
      cpu_pct: 8.4,
      mem_used_mb: 6_220,
      mem_total_mb: 32_768,
      disk_used_gb: 210.3,
      disk_total_gb: 512,
      gpus: [{ name: "NVIDIA T400 · 4GB", util_pct: 2, mem_used_mb: 512, mem_total_mb: 4_096, temp_c: 38 }],
      active_ssh_sessions: 2,
      sshd_running: true,
      uptime_sec: 86_400 * 12 + 3_600 * 4,
      updated_at: new Date().toISOString(),
    },
  };

  const clipboard: ClipboardItem[] = [
    {
      id: "clip-code-swap",
      origin_node: localId,
      origin_name: "MacBook Pro M4",
      lamport_ts: 42,
      sha256: fakeSha256("clip-code-swap"),
      created_at: isoAgo(2),
      content: {
        kind: "text",
        text: `const applySwap = (mask, swap) =>\n  Object.fromEntries(\n    Object.entries(mask)\n      .filter(([, on]) => on)\n      .map(([physical]) => [swap[physical], true]),\n  );`,
      },
    },
    {
      id: "clip-terminal",
      origin_node: "linux-devbox",
      origin_name: "Linux DevBox Headless",
      lamport_ts: 41,
      sha256: fakeSha256("clip-terminal"),
      created_at: isoAgo(7),
      content: {
        kind: "text",
        text: "journalctl -u meshdesk-agent -f --no-hostname | rg --color never 'kvm|pty|audit'",
      },
    },
    {
      id: "clip-image",
      origin_node: "win-5070ti",
      origin_name: "WIN-5070Ti",
      lamport_ts: 40,
      sha256: fakeSha256("clip-image"),
      created_at: isoAgo(13),
      content: {
        kind: "image_png",
        width: 240,
        height: 135,
        png_base64: MOCK_IMAGE_PNG_BASE64,
      },
    },
    {
      id: "clip-url",
      origin_node: localId,
      origin_name: "MacBook Pro M4",
      lamport_ts: 39,
      sha256: fakeSha256("clip-url"),
      created_at: isoAgo(24),
      content: {
        kind: "text",
        text: "https://tauri.app/start/create-project/",
      },
    },
    {
      id: "clip-json",
      origin_node: "win-5070ti",
      origin_name: "WIN-5070Ti",
      lamport_ts: 38,
      sha256: fakeSha256("clip-json"),
      created_at: isoAgo(41),
      content: {
        kind: "text",
        text: `{\n  "source_os": "mac_os",\n  "target_os": "windows",\n  "modifier_swap": { "meta": "ctrl", "ctrl": "meta" }\n}`,
      },
    },
  ];

  const transfers: FileTransferRecord[] = [
    {
      id: "xfer-seed-1",
      filename: "dashboard-preview.png",
      size_bytes: 2_418_688,
      source_node: localId,
      target_nodes: ["win-5070ti", "linux-devbox"],
      transferred_bytes: 2_418_688,
      status: "completed",
      sha256: fakeSha256("dashboard-preview.png"),
      saved_path: "~/MeshDesk/Inbox/dashboard-preview.png",
      error: null,
    },
    {
      id: "xfer-seed-2",
      filename: "firmware.bin",
      size_bytes: 8_912_896,
      source_node: localId,
      target_nodes: ["linux-devbox"],
      transferred_bytes: 3_204_000,
      status: "failed",
      sha256: "",
      saved_path: null,
      error: "目标节点磁盘空间不足 / target disk full",
    },
  ];

  const audit: AuditEvent[] = [
    {
      id: "audit-1",
      timestamp: isoAgo(1),
      node_id: localId,
      node_name: "MacBook Pro M4",
      source: "kvm",
      severity: "info",
      actor: "local-input",
      command_or_summary: "KVM focus → WIN-5070Ti",
      detail: "Edge crossing right · hysteresis 12px · slot Opt+2",
      exit_code: null,
      duration_ms: 4,
    },
    {
      id: "audit-2",
      timestamp: isoAgo(4),
      node_id: "win-5070ti",
      node_name: "WIN-5070Ti",
      source: "power_shell",
      severity: "info",
      actor: "meshdesk-agent",
      command_or_summary: "Get-Process | Sort-Object CPU -Descending | Select-Object -First 8",
      detail: "PowerShell 7.5 · non-elevated session",
      exit_code: 0,
      duration_ms: 182,
    },
    {
      id: "audit-3",
      timestamp: isoAgo(8),
      node_id: "linux-devbox",
      node_name: "Linux DevBox Headless",
      source: "open_ssh",
      severity: "info",
      actor: "deploy",
      command_or_summary: "systemctl status meshdesk-agent --no-pager",
      detail: "OpenSSH · 2 active sessions",
      exit_code: 0,
      duration_ms: 74,
    },
    {
      id: "audit-4",
      timestamp: isoAgo(12),
      node_id: localId,
      node_name: "MacBook Pro M4",
      source: "file_transfer",
      severity: "info",
      actor: "clipboard-daemon",
      command_or_summary: "dashboard-preview.png → WIN-5070Ti, Linux DevBox",
      detail: `2.31 MB · SHA-256 ${fakeSha256("dashboard-preview.png").slice(0, 24)}…`,
      exit_code: null,
      duration_ms: 1_240,
    },
    {
      id: "audit-5",
      timestamp: isoAgo(18),
      node_id: "linux-devbox",
      node_name: "Linux DevBox Headless",
      source: "pty_terminal",
      severity: "info",
      actor: "local-user",
      command_or_summary: "journalctl -u meshdesk-agent -f",
      detail: "PTY session pty-linux-01 · 100×28",
      exit_code: 0,
      duration_ms: 8_420,
    },
    {
      id: "audit-6",
      timestamp: isoAgo(26),
      node_id: "win-5070ti",
      node_name: "WIN-5070Ti",
      source: "system",
      severity: "warn",
      actor: "meshdesk-agent",
      command_or_summary: "Windows UAC secure desktop requires elevation",
      detail: "Run MeshDesk as Administrator to capture UAC prompts.",
      exit_code: null,
      duration_ms: null,
    },
    {
      id: "audit-7",
      timestamp: isoAgo(34),
      node_id: localId,
      node_name: "MacBook Pro M4",
      source: "system",
      severity: "warn",
      actor: "permission-check",
      command_or_summary: "macOS Accessibility permission is not granted",
      detail: "System Settings → Privacy & Security → Accessibility → MeshDesk",
      exit_code: null,
      duration_ms: null,
    },
    {
      id: "audit-8",
      timestamp: isoAgo(47),
      node_id: "linux-devbox",
      node_name: "Linux DevBox Headless",
      source: "open_ssh",
      severity: "alert",
      actor: "deploy",
      command_or_summary: "sudo systemctl restart docker",
      detail: "sudo password prompt timed out after 30s.",
      exit_code: 1,
      duration_ms: 30_001,
    },
    {
      id: "audit-9",
      timestamp: isoAgo(63),
      node_id: localId,
      node_name: "MacBook Pro M4",
      source: "system",
      severity: "info",
      actor: "pairing",
      command_or_summary: "Pairing session generated · code 384921",
      detail: "mDNS _meshdesk._tcp.local. · fingerprint SHA256:7C:3A:91:EF",
      exit_code: null,
      duration_ms: null,
    },
    {
      id: "audit-10",
      timestamp: isoAgo(88),
      node_id: "linux-devbox",
      node_name: "Linux DevBox Headless",
      source: "system",
      severity: "info",
      actor: "meshdesk-agent",
      command_or_summary: "sshd enabled on Linux DevBox Headless",
      detail: "authorized_keys synced · 2 sessions admitted",
      exit_code: null,
      duration_ms: 12,
    },
    {
      id: "audit-11",
      timestamp: isoAgo(121),
      node_id: "win-5070ti",
      node_name: "WIN-5070Ti",
      source: "kvm",
      severity: "warn",
      actor: "panic-hotkey",
      command_or_summary: "Panic escape · all held keys released",
      detail: "Ctrl + Alt + Shift + Esc · focus returned to local node",
      exit_code: null,
      duration_ms: 1,
    },
  ];

  const tasks: CustomTaskSpec[] = [
    {
      id: "task-preview-server",
      node_id: "linux-devbox",
      name: "Preview Server",
      cwd: "~/workspace/preview",
      command: "python3 -m http.server 8080",
      watch_port: 8080,
    },
    {
      id: "task-gpu-watch",
      node_id: "win-5070ti",
      name: "GPU Telemetry Watch",
      cwd: "C:\\Users\\meshdesk",
      command: "nvidia-smi --query-gpu=utilization.gpu,memory.used --format=csv -l 2",
      watch_port: null,
    },
  ];

  const taskStatuses: Record<string, CustomTaskStatus> = {
    "task-preview-server": {
      task_id: "task-preview-server",
      running: false,
      pid: null,
      port_open: false,
      last_exit_code: 0,
      recent_output: "[meshdesk] task idle · last exit 0\r\n",
    },
    "task-gpu-watch": {
      task_id: "task-gpu-watch",
      running: false,
      pid: null,
      port_open: null,
      last_exit_code: 0,
      recent_output: "[meshdesk] task idle · last exit 0\r\n",
    },
  };

  const discovered: DiscoveredPeer[] = [
    {
      node_id: "macbook-air-m2",
      name: "MacBook Air M2",
      os: "mac_os",
      role: "desktop",
      addr: "192.168.1.14",
      control_port: 29710,
      input_port: 29711,
      fingerprint: "SHA256:7C:3A:91:EF:02:44:6B:18:AA:0F:32:CD:91:77:E4:20",
    },
    {
      node_id: "ubuntu-build-01",
      name: "Ubuntu Build Server",
      os: "linux",
      role: "headless",
      addr: "192.168.1.42",
      control_port: 29710,
      input_port: 29711,
      fingerprint: "SHA256:41:9B:DE:20:77:AC:1E:52:8F:03:6D:71:2C:BA:55:90",
    },
    {
      node_id: "desktop-9f3k",
      name: "DESKTOP-9F3K",
      os: "windows",
      role: "desktop",
      addr: "192.168.1.51",
      control_port: 29710,
      input_port: 29711,
      fingerprint: "SHA256:E8:22:5A:6C:31:04:BB:9D:74:DE:13:08:FA:66:2E:1B",
    },
  ];

  const topology: TopologyConfig = {
    placements: [
      { node_id: localId, x: 0, y: 162 },
      { node_id: "win-5070ti", x: 4288, y: 0 },
      { node_id: "linux-devbox", x: 8240, y: 360 },
    ],
    edge_hysteresis_px: 12,
    hotkey_slots: {
      1: localId,
      2: "win-5070ti",
      3: "linux-devbox",
    },
  };

  return {
    local_node_id: localId,
    nodes,
    discovered,
    topology,
    focused_node_id: "win-5070ti",
    kvm_enabled: true,
    active_pairing: {
      code: "384921",
      fingerprint: "SHA256:7C:3A:91:EF:02:44:6B:18:AA:0F:32:CD:91:77:E4:20",
      expires_at: new Date(Date.now() + 5 * 60_000).toISOString(),
    },
    telemetry,
    clipboard_history: clipboard,
    transfers,
    pty_sessions: [],
    custom_tasks: tasks,
    task_statuses: taskStatuses,
    audit_events: audit,
  };
}

export class MockBackend {
  private state: MeshStateSnapshot;
  private keymap: RemapMatrixConfig;
  private listeners = new Map<string, Set<Handler>>();
  private ptys = new Map<string, MockPty>();
  private transferTimers = new Map<string, number>();
  private telemetryTimer: number;
  private taskTimer: number;
  private lamport = 42;
  private seq = 0;
  private closeToLightweight = true;
  private miniPinned = false;
  private autostartEnabled = false;
  private edgeCornerDeadzonePx = 48;
  private showSwitchHud = true;

  constructor() {
    this.state = seedState();
    this.keymap = seedKeymap();
    this.telemetryTimer = window.setInterval(() => this.tickTelemetry(), 3_200);
    this.taskTimer = window.setInterval(() => this.tickTasks(), 1_600);
  }

  // -------------------------------------------------------------------------
  // Events & helpers
  // -------------------------------------------------------------------------

  on(event: MeshEventName, handler: Handler): () => void {
    const set = this.listeners.get(event) ?? new Set<Handler>();
    set.add(handler);
    this.listeners.set(event, set);
    return () => set.delete(handler);
  }

  private emit(event: MeshEventName, payload: unknown): void {
    const set = this.listeners.get(event);
    if (!set) return;
    for (const handler of set) {
      try {
        handler(clone(payload));
      } catch (error) {
        console.error(`[mock] listener for ${event} failed`, error);
      }
    }
  }

  private emitState(): void {
    this.emit("mesh:state", this.state);
  }

  private localNode(): NodeInfo {
    return this.state.nodes.find((n) => n.node_id === this.state.local_node_id) ?? this.state.nodes[0];
  }

  private node(nodeId: string): NodeInfo {
    const found = this.state.nodes.find((n) => n.node_id === nodeId);
    if (!found) throw new Error(`节点不存在 / unknown node: ${nodeId}`);
    return found;
  }

  private audit(input: {
    node_id: string;
    source: AuditSource;
    severity?: AuditSeverity;
    actor: string;
    summary: string;
    detail?: string | null;
    exit_code?: number | null;
    duration_ms?: number | null;
  }): AuditEvent {
    const node = this.state.nodes.find((n) => n.node_id === input.node_id);
    const event: AuditEvent = {
      id: uid("audit"),
      timestamp: new Date().toISOString(),
      node_id: input.node_id,
      node_name: node?.name ?? input.node_id,
      source: input.source,
      severity: input.severity ?? "info",
      actor: input.actor,
      command_or_summary: input.summary,
      detail: input.detail ?? null,
      exit_code: input.exit_code ?? null,
      duration_ms: input.duration_ms ?? null,
    };
    this.state.audit_events.unshift(event);
    this.state.audit_events = this.state.audit_events.slice(0, 300);
    this.emit("mesh:audit", event);
    return event;
  }

  private emitFocus(): void {
    this.emit("mesh:focus", {
      focused_node_id: this.state.focused_node_id,
      kvm_enabled: this.state.kvm_enabled,
    });
  }

  private freeSlot(): number {
    for (let slot = 1; slot <= 9; slot += 1) {
      if (!this.state.topology.hotkey_slots[slot]) return slot;
    }
    return 9;
  }

  // -------------------------------------------------------------------------
  // Mesh, pairing, topology
  // -------------------------------------------------------------------------

  async getMeshState(): Promise<MeshStateSnapshot> {
    return clone(this.state);
  }

  async startPairing(): Promise<PairingSessionInfo> {
    const code = String(Math.floor(100_000 + Math.random() * 900_000));
    const fingerprint = `SHA256:${Array.from({ length: 16 }, () =>
      Math.floor(Math.random() * 256).toString(16).padStart(2, "0").toUpperCase(),
    ).join(":")}`;
    const info: PairingSessionInfo = {
      code,
      fingerprint,
      expires_at: new Date(Date.now() + 5 * 60_000).toISOString(),
    };
    this.state.active_pairing = info;
    this.audit({
      node_id: this.state.local_node_id,
      source: "system",
      actor: "pairing",
      summary: `Pairing session generated · code ${code}`,
      detail: `mDNS ${"_meshdesk._tcp.local."} · ${fingerprint.slice(0, 34)}…`,
    });
    this.emitState();
    return clone(info);
  }

  async joinPeer(addr: string, controlPort: number, pairingCode: string): Promise<NodeInfo> {
    if (!addr.trim()) throw new Error("请输入 IP 地址或主机名 / address required");
    if (!Number.isInteger(controlPort) || controlPort < 1 || controlPort > 65_535) {
      throw new Error("控制端口必须在 1..65535 之间 / invalid control port");
    }
    if (!/^\d{6}$/.test(pairingCode.trim())) {
      throw new Error("配对码必须为 6 位数字 / pairing code must be 6 digits");
    }
    if (this.state.nodes.some((n) => n.addr === addr.trim() && n.control_port === controlPort)) {
      throw new Error("该地址已在 Mesh 中 / peer already joined");
    }

    const discovered = this.state.discovered.find(
      (d) => d.addr === addr.trim() && d.control_port === controlPort,
    );
    const nodeId = discovered?.node_id ?? uid("peer");
    if (this.state.nodes.some((n) => n.node_id === nodeId)) {
      throw new Error("该设备已在 Mesh 中 / peer already joined");
    }

    const node: NodeInfo = {
      node_id: nodeId,
      name: discovered?.name ?? `Peer ${addr.trim().split(".").pop() ?? addr.trim()}`,
      os: discovered?.os ?? "linux",
      role: discovered?.role ?? "desktop",
      addr: addr.trim(),
      control_port: controlPort,
      input_port: discovered?.input_port ?? 29711,
      displays: [{ id: "primary", x: 0, y: 0, width: 1920, height: 1080, scale: 1, primary: true }],
      status: "online",
      rtt_ms: Number((2 + Math.random() * 6).toFixed(1)),
      clipboard_mode: "bidirectional",
      scroll_invert: false,
      ssh_enabled: true,
      is_local: false,
      is_elevated: true,
      has_accessibility: true,
    };
    this.state.nodes.push(node);
    this.state.discovered = this.state.discovered.filter((d) => d.node_id !== nodeId);
    const index = this.state.nodes.length - 1;
    this.state.topology.placements.push({
      node_id: node.node_id,
      x: 48 + (index % 3) * 336,
      y: 132 + Math.floor(index / 3) * 280,
    });
    const slot = this.freeSlot();
    this.state.topology.hotkey_slots[slot] = node.node_id;
    this.state.telemetry[node.node_id] = {
      node_id: node.node_id,
      cpu_pct: 12 + Math.random() * 18,
      mem_used_mb: 4_096,
      mem_total_mb: 16_384,
      disk_used_gb: 128,
      disk_total_gb: 512,
      gpus: [],
      active_ssh_sessions: 0,
      sshd_running: true,
      uptime_sec: 3_600,
      updated_at: new Date().toISOString(),
    };
    this.audit({
      node_id: this.state.local_node_id,
      source: "system",
      actor: "pairing",
      summary: `Paired with ${node.name} (${node.addr}:${node.control_port})`,
      detail: `slot Opt+${slot} · ${node.os} · fingerprint accepted`,
    });
    this.emitState();
    return clone(node);
  }

  async removePeer(nodeId: string): Promise<void> {
    const node = this.node(nodeId);
    if (node.is_local) throw new Error("不能移除本机节点 / cannot remove local node");
    this.state.nodes = this.state.nodes.filter((n) => n.node_id !== nodeId);
    delete this.state.telemetry[nodeId];
    this.state.topology.placements = this.state.topology.placements.filter((p) => p.node_id !== nodeId);
    for (const [slot, id] of Object.entries(this.state.topology.hotkey_slots)) {
      if (id === nodeId) delete this.state.topology.hotkey_slots[Number(slot)];
    }
    this.state.custom_tasks = this.state.custom_tasks.filter((t) => t.node_id !== nodeId);
    for (const taskId of Object.keys(this.state.task_statuses)) {
      if (!this.state.custom_tasks.some((t) => t.id === taskId)) delete this.state.task_statuses[taskId];
    }
    for (const session of [...this.state.pty_sessions]) {
      if (session.node_id === nodeId) this.closePty(session.session_id, 0, true);
    }
    if (this.state.focused_node_id === nodeId) this.state.focused_node_id = this.state.local_node_id;
    this.audit({
      node_id: this.state.local_node_id,
      source: "system",
      severity: "warn",
      actor: "operator",
      summary: `Removed peer ${node.name}`,
      detail: `${node.addr}:${node.control_port} · sessions and tasks cleaned up`,
    });
    this.emitFocus();
    this.emitState();
  }

  async setIsolation(nodeId: string, isolated: boolean): Promise<void> {
    const node = this.node(nodeId);
    if (node.is_local) throw new Error("本机节点不可隔离 / local node cannot be isolated");
    node.status = isolated ? "isolated" : "online";
    if (isolated && this.state.focused_node_id === nodeId) {
      this.state.focused_node_id = this.state.local_node_id;
      this.emitFocus();
    }
    this.audit({
      node_id: nodeId,
      source: "kvm",
      severity: isolated ? "warn" : "info",
      actor: "operator",
      summary: isolated ? `${node.name} isolated from KVM + clipboard` : `${node.name} rejoined the mesh`,
      detail: isolated ? "Input, clipboard and file transfer paths suspended." : "All transports restored.",
    });
    this.emitState();
  }

  async updateTopology(topology: TopologyConfig): Promise<TopologyConfig> {
    const placements = topology.placements.filter((p) =>
      this.state.nodes.some((n) => n.node_id === p.node_id),
    );
    for (const node of this.state.nodes) {
      if (!placements.some((p) => p.node_id === node.node_id)) {
        placements.push({ node_id: node.node_id, x: 48, y: 132 });
      }
    }
    this.state.topology = {
      placements,
      edge_hysteresis_px: topology.edge_hysteresis_px || 12,
      hotkey_slots: { ...topology.hotkey_slots },
    };
    this.audit({
      node_id: this.state.local_node_id,
      source: "kvm",
      actor: "operator",
      summary: `Topology layout saved · ${placements.length} nodes`,
      detail: placements.map((p) => `${p.node_id}@${p.x},${p.y}`).join(" · "),
    });
    this.emitState();
    return clone(this.state.topology);
  }

  async focusNode(nodeId: string): Promise<void> {
    const node = this.node(nodeId);
    if (node.status !== "online") throw new Error("节点离线或已隔离，无法聚焦 / node unavailable");
    this.state.focused_node_id = nodeId;
    this.audit({
      node_id: nodeId,
      source: "kvm",
      actor: "local-input",
      summary: `KVM focus → ${node.name}`,
      detail: `rtt ${node.rtt_ms ?? 0}ms · clipboard ${node.clipboard_mode}`,
    });
    this.emitFocus();
    this.emitState();
  }

  async toggleKvmEnabled(enabled: boolean): Promise<boolean> {
    this.state.kvm_enabled = enabled;
    if (enabled) {
      const focused = this.state.nodes.find((n) => n.node_id === this.state.focused_node_id);
      if (!focused || focused.status !== "online") this.state.focused_node_id = this.state.local_node_id;
    }
    this.audit({
      node_id: this.state.local_node_id,
      source: "kvm",
      severity: enabled ? "info" : "warn",
      actor: "operator",
      summary: enabled ? "Global KVM enabled" : "Global KVM disabled",
      detail: enabled ? "Edge transitions and input forwarding armed." : "All remote input suspended.",
    });
    this.emitFocus();
    this.emitState();
    return enabled;
  }

  async triggerPanicRelease(): Promise<void> {
    this.state.kvm_enabled = false;
    this.state.focused_node_id = this.state.local_node_id;
    this.audit({
      node_id: this.state.local_node_id,
      source: "kvm",
      severity: "alert",
      actor: "panic-hotkey",
      summary: "Panic escape · all held keys released",
      detail: "Ctrl + Alt + Shift + Esc · KVM disabled · focus returned to local node",
      duration_ms: 1,
    });
    this.emitFocus();
    this.emitState();
  }

  async setNodeScrollInvert(nodeId: string, invert: boolean): Promise<void> {
    const node = this.node(nodeId);
    node.scroll_invert = invert;
    this.audit({
      node_id: nodeId,
      source: "system",
      actor: "operator",
      summary: `${node.name} scroll ${invert ? "inverted" : "restored"}`,
      detail: "Per-node wheel direction override.",
    });
    this.emitState();
  }

  // -------------------------------------------------------------------------
  // Keymap
  // -------------------------------------------------------------------------

  async getKeymapConfig(): Promise<RemapMatrixConfig> {
    return clone(this.keymap);
  }

  async saveKeymapConfig(config: RemapMatrixConfig): Promise<RemapMatrixConfig> {
    this.keymap = clone(config);
    this.audit({
      node_id: this.state.local_node_id,
      source: "system",
      actor: "operator",
      summary: `Keymap matrix saved · ${config.profiles.length} profiles`,
      detail: `panic hotkey ${config.panic_hotkey_label}`,
    });
    this.emitState();
    return clone(this.keymap);
  }

  async testKeyRemap(
    sourceOs: OsKind,
    targetOs: OsKind,
    targetNodeId: string | null,
    foregroundApp: string | null,
    input: KeyChord,
  ): Promise<KeyRemapTestResult> {
    const exact = this.keymap.profiles.find(
      (p) =>
        p.source_os === sourceOs &&
        p.target_os === targetOs &&
        (targetNodeId ? p.target_node_id === targetNodeId : p.target_node_id === null),
    );
    const fallback = this.keymap.profiles.find(
      (p) => p.source_os === sourceOs && p.target_os === targetOs && p.target_node_id === null,
    );
    const anyMatch = this.keymap.profiles.find(
      (p) => p.source_os === sourceOs && p.target_os === targetOs,
    );
    const selected = exact ?? fallback ?? anyMatch;

    if (!selected) {
      return {
        profile_id: "",
        profile_name: "No matching profile",
        matched_rule_id: null,
        output: { kind: "passthrough" },
      };
    }

    const matched = selected.shortcut_rules.find(
      (r) =>
        r.enabled &&
        chordsEqual(r.from, input) &&
        this.appMatches(r.app_filter, foregroundApp),
    );

    if (matched) {
      return {
        profile_id: selected.id,
        profile_name: selected.name,
        matched_rule_id: matched.id,
        output: clone(matched.to),
      };
    }

    return {
      profile_id: selected.id,
      profile_name: selected.name,
      matched_rule_id: null,
      output: {
        kind: "chord",
        value: { key: input.key, mods: applyModifierSwap(input.mods, selected.modifier_swap) },
      },
    };
  }

  private appMatches(filter: string | null, app: string | null): boolean {
    if (!filter || !filter.trim()) return true;
    if (!app || !app.trim()) return false;
    const needle = app.trim().toLowerCase();
    return filter
      .split(/[|,]/)
      .map((part) => part.trim().toLowerCase())
      .filter(Boolean)
      .some((part) => needle.includes(part));
  }

  // -------------------------------------------------------------------------
  // Clipboard & file transfer
  // -------------------------------------------------------------------------

  async setClipboardMode(nodeId: string, mode: ClipboardSyncMode): Promise<void> {
    const node = this.node(nodeId);
    node.clipboard_mode = mode;
    this.audit({
      node_id: nodeId,
      source: "system",
      actor: "operator",
      summary: `${node.name} clipboard mode → ${mode}`,
      detail: "Bidirectional / send-only / paused.",
    });
    this.emitState();
  }

  async pushClipboardItem(text: string): Promise<ClipboardItem> {
    const trimmed = text.trim();
    if (!trimmed) throw new Error("剪贴板内容为空 / clipboard text is empty");
    const local = this.localNode();
    this.lamport += 1;
    const item: ClipboardItem = {
      id: uid("clip"),
      origin_node: local.node_id,
      origin_name: local.name,
      lamport_ts: this.lamport,
      sha256: await sha256Hex(trimmed),
      created_at: new Date().toISOString(),
      content: { kind: "text", text },
    };
    this.state.clipboard_history.unshift(item);
    this.state.clipboard_history = this.state.clipboard_history.slice(0, 80);
    this.audit({
      node_id: local.node_id,
      source: "system",
      actor: "clipboard-daemon",
      summary: `Clipboard pushed to mesh · ${trimmed.length} chars`,
      detail: `lamport ${item.lamport_ts} · sha256 ${item.sha256.slice(0, 24)}…`,
    });
    this.emit("mesh:clipboard", item);
    this.emitState();
    return clone(item);
  }

  async sendFiles(
    targetNodes: string[],
    filePaths: string[],
    meta?: FileMeta[],
  ): Promise<FileTransferRecord[]> {
    if (targetNodes.length === 0) throw new Error("请选择至少一个目标节点 / select a target node");
    if (filePaths.length === 0) throw new Error("请选择至少一个文件 / select a file");
    for (const nodeId of targetNodes) {
      const node = this.node(nodeId);
      if (node.status !== "online") throw new Error(`${node.name} 当前不可接收文件 / node unavailable`);
    }

    const local = this.localNode();
    const records: FileTransferRecord[] = [];
    for (const path of [...new Set(filePaths)]) {
      const fileMeta = meta?.find((m) => m.path === path);
      const name = fileMeta?.name ?? path.split(/[\\/]/).pop() ?? path;
      const size = fileMeta?.size && fileMeta.size > 0 ? fileMeta.size : 1_200_000 + Math.floor(Math.random() * 18_000_000);
      const record: FileTransferRecord = {
        id: uid("xfer"),
        filename: name,
        size_bytes: size,
        source_node: local.node_id,
        target_nodes: [...targetNodes],
        transferred_bytes: 0,
        status: "pending",
        sha256: "",
        saved_path: null,
        error: null,
      };
      this.state.transfers.unshift(record);
      records.push(record);
      this.emit("mesh:transfer", record);
      this.startTransfer(record.id);
    }
    this.state.transfers = this.state.transfers.slice(0, 60);
    this.audit({
      node_id: local.node_id,
      source: "file_transfer",
      actor: "operator",
      summary: `Queued ${records.length} file(s) → ${targetNodes.length} target(s)`,
      detail: records.map((r) => `${r.filename} (${formatBytes(r.size_bytes)})`).join(" · "),
    });
    this.emitState();
    return clone(records);
  }

  private startTransfer(transferId: string): void {
    if (this.transferTimers.has(transferId)) return;
    const timer = window.setInterval(() => {
      const record = this.state.transfers.find((t) => t.id === transferId);
      if (!record) {
        window.clearInterval(timer);
        this.transferTimers.delete(transferId);
        return;
      }
      if (record.status === "failed" || record.status === "completed") {
        window.clearInterval(timer);
        this.transferTimers.delete(transferId);
        return;
      }
      record.status = "in_progress";
      const step = Math.max(16_384, Math.round(record.size_bytes * (0.07 + Math.random() * 0.09)));
      record.transferred_bytes = Math.min(record.size_bytes, record.transferred_bytes + step);
      if (record.transferred_bytes >= record.size_bytes) {
        record.status = "completed";
        record.sha256 = fakeSha256(`${record.id}:${record.filename}`);
        record.saved_path = `~/MeshDesk/Inbox/${record.filename}`;
        window.clearInterval(timer);
        this.transferTimers.delete(transferId);
        this.audit({
          node_id: record.target_nodes[0] ?? this.state.local_node_id,
          source: "file_transfer",
          actor: "transfer-worker",
          summary: `${record.filename} delivered to ${record.target_nodes.length} node(s)`,
          detail: `${formatBytes(record.size_bytes)} · SHA-256 ${record.sha256.slice(0, 24)}… verified`,
          duration_ms: 900 + Math.floor(Math.random() * 2_000),
        });
        this.emitState();
      }
      this.emit("mesh:transfer", record);
    }, 240);
    this.transferTimers.set(transferId, timer);
  }

  // -------------------------------------------------------------------------
  // PTY
  // -------------------------------------------------------------------------

  async ptyOpen(nodeId: string, title: string | null, cols: number, rows: number): Promise<PtySessionInfo> {
    const node = this.node(nodeId);
    if (node.status !== "online") throw new Error("节点不可用 / node unavailable");
    this.seq += 1;
    const shell = node.os === "windows" ? "powershell" : node.os === "mac_os" ? "zsh" : "bash";
    const sessionId = `pty-${node.node_id.replace(/[^a-z0-9]/gi, "").slice(0, 8)}-${String(this.seq).padStart(2, "0")}`;
    const cwd = node.os === "windows" ? "C:\\Users\\meshdesk" : node.os === "mac_os" ? "~" : "/home/meshdesk";
    const info: PtySessionInfo = {
      session_id: sessionId,
      node_id: nodeId,
      title: title?.trim() || `${node.name} · ${shell}`,
      shell,
      cols: Math.max(20, cols),
      rows: Math.max(5, rows),
      created_at: new Date().toISOString(),
      alive: true,
    };
    this.state.pty_sessions.push(info);
    const pty: MockPty = {
      info,
      node,
      cwd,
      buffer: "",
      shell,
      alive: true,
    };
    this.ptys.set(sessionId, pty);
    this.audit({
      node_id: nodeId,
      source: "pty_terminal",
      actor: "operator",
      summary: `PTY session opened · ${info.title}`,
      detail: `${sessionId} · ${info.cols}×${info.rows} · ${shell}`,
    });
    this.emitState();

    window.setTimeout(() => {
      const live = this.ptys.get(sessionId);
      if (!live?.alive) return;
      const banner =
        `\x1b[38;5;79mMeshDesk PTY\x1b[0m \x1b[90m·\x1b[0m ${node.name} \x1b[90m·\x1b[0m ${shell}\r\n` +
        `\x1b[90mEncrypted mock transport · type 'help' for available commands\x1b[0m\r\n\r\n` +
        this.promptFor(live);
      this.writePty(live, banner);
    }, 120);

    return clone(info);
  }

  async ptyWrite(sessionId: string, dataBase64: string): Promise<void> {
    const pty = this.ptys.get(sessionId);
    if (!pty?.alive) return;
    const text = new TextDecoder().decode(
      Uint8Array.from(atob(dataBase64), (c) => c.charCodeAt(0)),
    );
    let lastWasCR = false;
    for (const char of Array.from(text)) {
      if (char === "\r" || char === "\n") {
        if (char === "\n" && lastWasCR) {
          lastWasCR = false;
          continue;
        }
        lastWasCR = char === "\r";
        this.writePty(pty, "\r\n");
        const command = pty.buffer;
        pty.buffer = "";
        this.runCommand(pty, command);
        continue;
      }
      lastWasCR = false;
      if (char === "\x7f" || char === "\b") {
        if (pty.buffer.length > 0) {
          pty.buffer = pty.buffer.slice(0, -1);
          this.writePty(pty, "\b \b");
        }
        continue;
      }
      if (char === "\x03") {
        pty.buffer = "";
        this.writePty(pty, "^C\r\n");
        this.writePty(pty, this.promptFor(pty));
        continue;
      }
      if (char === "\x04") {
        this.writePty(pty, "\r\n");
        this.closePty(sessionId, 0, false);
        continue;
      }
      if (char === "\t") {
        pty.buffer += "  ";
        this.writePty(pty, "  ");
        continue;
      }
      if (char < " " || char === "\x1b") continue;
      pty.buffer += char;
      this.writePty(pty, char);
    }
  }

  async ptyResize(sessionId: string, cols: number, rows: number): Promise<void> {
    const pty = this.ptys.get(sessionId);
    if (!pty) return;
    pty.info.cols = cols;
    pty.info.rows = rows;
  }

  async ptyClose(sessionId: string): Promise<void> {
    this.closePty(sessionId, 0, true);
  }

  private closePty(sessionId: string, exitCode: number | null, remove: boolean): void {
    const pty = this.ptys.get(sessionId);
    if (pty) {
      pty.alive = false;
      pty.info.alive = false;
    }
    this.ptys.delete(sessionId);
    if (remove) {
      this.state.pty_sessions = this.state.pty_sessions.filter((s) => s.session_id !== sessionId);
    }
    this.emit("mesh:pty-exit", { session_id: sessionId, exit_code: exitCode });
    const nodeId = pty?.node.node_id ?? this.state.local_node_id;
    this.audit({
      node_id: nodeId,
      source: "pty_terminal",
      severity: exitCode && exitCode !== 0 ? "warn" : "info",
      actor: "operator",
      summary: `PTY session closed · ${sessionId}`,
      detail: `exit code ${exitCode ?? "—"}`,
      exit_code: exitCode,
    });
    this.emitState();
  }

  private writePty(pty: MockPty, text: string): void {
    this.emit("mesh:pty-output", {
      session_id: pty.info.session_id,
      data_base64: textToBase64(text),
    });
  }

  private promptFor(pty: MockPty): string {
    if (pty.shell === "powershell") {
      return `\x1b[38;5;117mPS\x1b[0m ${pty.cwd}> `;
    }
    const host = pty.node.node_id
      .replace(/^macbook-/, "macbook-")
      .replace(/-pro.*$/, "")
      .replace(/-devbox$/, "-devbox");
    const user = "meshdesk";
    return `\x1b[38;5;79m${user}@${host}\x1b[0m:\x1b[38;5;111m${pty.cwd}\x1b[0m${pty.shell === "zsh" ? " % " : " $ "}`;
  }

  private runCommand(pty: MockPty, raw: string): void {
    const command = raw.trim();
    const [head, ...rest] = command.split(/\s+/);
    const arg = rest.join(" ");
    const out = (text: string) => this.writePty(pty, text);

    if (!command) {
      out(this.promptFor(pty));
      return;
    }
    if (command === "clear") {
      out("\x1b[2J\x1b[3J\x1b[H");
      out(this.promptFor(pty));
      return;
    }
    if (command === "exit" || command === "logout") {
      out(`\r\n\x1b[90m[meshdesk] session closed\x1b[0m\r\n`);
      this.closePty(pty.info.session_id, 0, false);
      return;
    }
    if (head === "help") {
      out(
        [
          "MeshDesk mock PTY · available commands",
          "  help                 show this help",
          "  ls / pwd / cd <dir>  inspect the remote filesystem",
          "  whoami / hostname    identity of the remote session",
          "  uname -a             kernel / OS details",
          "  date / echo <text>   basic shell utilities",
          "  neofetch             node summary",
          "  npm run dev          simulate a generic dev server",
          "  clear / exit         clear screen / close session",
          "",
        ].join("\r\n"),
      );
    } else if (head === "ls" || head === "dir") {
      if (pty.node.os === "windows") {
        out(
          [
            "    Directory: C:\\Users\\meshdesk",
            "",
            "Mode   LastWriteTime       Length Name",
            "----   -------------       ------ ----",
            "d----  2025-12-05 09:14          Desktop",
            "d----  2025-12-05 09:14          Documents",
            "d----  2025-12-05 09:14          Downloads",
            "d----  2025-12-05 10:02          workspace",
            "-a---  2025-12-05 10:21     1842  README.md",
            "",
          ].join("\r\n"),
        );
      } else {
        out(
          [
            "Desktop  Documents  Downloads  workspace  .config",
            "README.md  Makefile  package.json  scripts/",
            "",
          ].join("\r\n"),
        );
      }
    } else if (head === "pwd") {
      out(`${pty.cwd}\r\n`);
    } else if (head === "cd") {
      if (!arg || arg === "~") {
        pty.cwd = pty.node.os === "windows" ? "C:\\Users\\meshdesk" : "~";
      } else if (arg === "..") {
        const separator = pty.node.os === "windows" ? "\\" : "/";
        const parts = pty.cwd.split(separator);
        parts.pop();
        pty.cwd = parts.join(separator) || separator;
      } else if (arg.startsWith("/") || /^[A-Za-z]:/.test(arg)) {
        pty.cwd = arg;
      } else {
        pty.cwd = `${pty.cwd}${pty.node.os === "windows" ? "\\" : "/"}${arg}`;
      }
    } else if (head === "whoami") {
      out("meshdesk\r\n");
    } else if (head === "hostname") {
      out(`${pty.node.name}\r\n`);
    } else if (head === "uname") {
      out(
        pty.node.os === "mac_os"
          ? "Darwin meshbook.local 25.0.0 arm64\r\n"
          : pty.node.os === "linux"
            ? "Linux devbox 6.12.8-generic #1 SMP x86_64 GNU/Linux\r\n"
            : "Microsoft Windows 11 Pro 10.0.26100\r\n",
      );
    } else if (head === "date") {
      out(`${new Date().toString()}\r\n`);
    } else if (head === "echo") {
      out(`${arg}\r\n`);
    } else if (head === "neofetch") {
      out(
        [
          `\x1b[38;5;79m      /\\      \x1b[0m  ${pty.node.name}`,
          `\x1b[38;5;79m     /  \\     \x1b[0m  OS: ${pty.node.os}`,
          `\x1b[38;5;79m    / /\\ \\    \x1b[0m  Shell: ${pty.shell}`,
          `\x1b[38;5;79m   / ____ \\   \x1b[0m  Uptime: ${Math.floor(3 + Math.random() * 200)}h`,
          `\x1b[38;5;79m  /_/    \\_\\  \x1b[0m  Role: ${pty.node.role}`,
          "",
        ].join("\r\n"),
      );
    } else if (command === "npm run dev" || command === "npm run start") {
      out(
        [
          "",
          "> dev",
          "> vite",
          "",
          "\x1b[38;5;79m  VITE v6.0.0\x1b[0m  ready in 287 ms",
          "",
          "  ➜  Local:   http://localhost:5173/",
          "  ➜  Network: use --host to expose",
          "",
        ].join("\r\n"),
      );
    } else if (head === "python3" && arg.includes("http.server")) {
      out("Serving HTTP on 0.0.0.0 port 8000 (http://0.0.0.0:8000/) ...\r\n");
    } else if (head === "sudo") {
      out("sudo: a terminal is required to read the password (mock PTY)\r\n");
    } else {
      out(
        pty.node.os === "windows"
          ? `'${command}' is not recognized as an internal or external command.\r\n`
          : `${pty.shell}: command not found: ${head}\r\n`,
      );
    }
    out(this.promptFor(pty));
  }

  // -------------------------------------------------------------------------
  // Generic custom tasks
  // -------------------------------------------------------------------------

  async saveCustomTask(spec: CustomTaskSpec): Promise<CustomTaskSpec> {
    if (!spec.name.trim()) throw new Error("任务名称不能为空 / task name required");
    if (!spec.command.trim()) throw new Error("命令不能为空 / command required");
    this.node(spec.node_id);
    const next: CustomTaskSpec = {
      ...spec,
      id: spec.id || uid("task"),
      name: spec.name.trim(),
      cwd: spec.cwd.trim() || "~",
      command: spec.command.trim(),
      watch_port:
        spec.watch_port == null || Number.isNaN(spec.watch_port) ? null : Math.max(1, Math.min(65_535, spec.watch_port)),
    };
    const index = this.state.custom_tasks.findIndex((t) => t.id === next.id);
    if (index >= 0) {
      this.state.custom_tasks[index] = next;
    } else {
      this.state.custom_tasks.push(next);
      this.state.task_statuses[next.id] = {
        task_id: next.id,
        running: false,
        pid: null,
        port_open: null,
        last_exit_code: null,
        recent_output: "",
      };
    }
    this.audit({
      node_id: next.node_id,
      source: "system",
      actor: "operator",
      summary: `Custom task saved · ${next.name}`,
      detail: `${next.command} · cwd ${next.cwd}${next.watch_port ? ` · watch :${next.watch_port}` : ""}`,
    });
    this.emitState();
    return clone(next);
  }

  async deleteCustomTask(taskId: string): Promise<void> {
    const task = this.state.custom_tasks.find((t) => t.id === taskId);
    this.state.custom_tasks = this.state.custom_tasks.filter((t) => t.id !== taskId);
    delete this.state.task_statuses[taskId];
    if (task) {
      this.audit({
        node_id: task.node_id,
        source: "system",
        severity: "warn",
        actor: "operator",
        summary: `Custom task deleted · ${task.name}`,
        detail: task.command,
      });
    }
    this.emitState();
  }

  async runCustomTask(taskId: string): Promise<CustomTaskStatus> {
    const task = this.state.custom_tasks.find((t) => t.id === taskId);
    if (!task) throw new Error("任务不存在 / task not found");
    const pid = 4_000 + Math.floor(Math.random() * 50_000);
    const status: CustomTaskStatus = {
      task_id: taskId,
      running: true,
      pid,
      port_open: task.watch_port ? true : null,
      last_exit_code: null,
      recent_output:
        `$ ${task.command}\r\n` +
        `[meshdesk] started ${new Date().toLocaleTimeString("zh-CN", { hour12: false })} · pid ${pid} · cwd ${task.cwd}\r\n`,
    };
    this.state.task_statuses[taskId] = status;
    this.audit({
      node_id: task.node_id,
      source: "system",
      actor: "task-runner",
      summary: `Task started · ${task.name}`,
      detail: `${task.command} · pid ${pid}${task.watch_port ? ` · :${task.watch_port}` : ""}`,
    });
    this.emitState();
    return clone(status);
  }

  async stopCustomTask(taskId: string): Promise<CustomTaskStatus> {
    const task = this.state.custom_tasks.find((t) => t.id === taskId);
    const status = this.state.task_statuses[taskId];
    if (!task || !status) throw new Error("任务不存在 / task not found");
    status.running = false;
    status.pid = null;
    status.port_open = false;
    status.last_exit_code = 0;
    status.recent_output = `${status.recent_output}\r\n[meshdesk] SIGTERM sent · process stopped\r\n`.slice(-6_000);
    this.audit({
      node_id: task.node_id,
      source: "system",
      actor: "task-runner",
      summary: `Task stopped · ${task.name}`,
      detail: "SIGTERM · exit code 0",
      exit_code: 0,
    });
    this.emitState();
    return clone(status);
  }

  private tickTasks(): void {
    let changed = false;
    for (const task of this.state.custom_tasks) {
      const status = this.state.task_statuses[task.id];
      if (!status?.running) continue;
      changed = true;
      const line = task.watch_port
        ? `[watch] :${task.watch_port} listening · ${Math.floor(Math.random() * 6) + 1} conns · pid ${status.pid}`
        : `[task] heartbeat · pid ${status.pid} · cpu ${(2 + Math.random() * 12).toFixed(1)}% · mem ${formatMb(
            40 + Math.random() * 180,
          )}`;
      status.recent_output = `${status.recent_output}${line}\r\n`.slice(-6_000);
    }
    if (changed) this.emitState();
  }

  // -------------------------------------------------------------------------
  // Audit & services
  // -------------------------------------------------------------------------

  async getAuditEvents(
    nodeId: string | null,
    source: AuditSource | null,
    limit: number | null,
  ): Promise<AuditEvent[]> {
    const events = this.state.audit_events
      .filter((event) => (nodeId ? event.node_id === nodeId : true))
      .filter((event) => (source ? event.source === source : true))
      .slice()
      .sort((a, b) => new Date(b.timestamp).getTime() - new Date(a.timestamp).getTime());
    return clone(limit ? events.slice(0, limit) : events);
  }

  async clearAuditEvents(): Promise<void> {
    this.state.audit_events = [];
    this.emitState();
  }

  async toggleNodeSshd(nodeId: string, enable: boolean): Promise<void> {
    const node = this.node(nodeId);
    node.ssh_enabled = enable;
    const telemetry = this.state.telemetry[nodeId];
    if (telemetry) {
      telemetry.sshd_running = enable;
      if (!enable) telemetry.active_ssh_sessions = 0;
    }
    this.audit({
      node_id: nodeId,
      source: "system",
      severity: enable ? "info" : "warn",
      actor: "operator",
      summary: `sshd ${enable ? "enabled" : "disabled"} on ${node.name}`,
      detail: enable ? "OpenSSH listener armed on :22" : "Existing sessions drained · listener stopped",
    });
    this.emitState();
  }

  // -------------------------------------------------------------------------
  // Live telemetry
  // -------------------------------------------------------------------------

  private tickTelemetry(): void {
    if (typeof document !== "undefined" && document.hidden) return;
    const now = new Date().toISOString();
    for (const node of this.state.nodes) {
      const telemetry = this.state.telemetry[node.node_id];
      if (!telemetry) continue;
      telemetry.cpu_pct = clamp(telemetry.cpu_pct + (Math.random() - 0.5) * 7, 1.5, 97);
      telemetry.mem_used_mb = Math.round(
        clamp(telemetry.mem_used_mb + (Math.random() - 0.5) * 420, 1_024, telemetry.mem_total_mb * 0.94),
      );
      telemetry.gpus = telemetry.gpus.map((gpu) => ({
        ...gpu,
        util_pct: clamp(gpu.util_pct + (Math.random() - 0.5) * 9, 0, 100),
        mem_used_mb: Math.round(
          clamp(gpu.mem_used_mb + (Math.random() - 0.5) * 280, 128, gpu.mem_total_mb),
        ),
        temp_c: gpu.temp_c == null ? null : clamp(gpu.temp_c + (Math.random() - 0.5) * 1.8, 28, 92),
      }));
      telemetry.uptime_sec += 3;
      telemetry.updated_at = now;
      this.emit("mesh:telemetry", telemetry);
    }
  }

  async getRuntimeStats(): Promise<{
    processRssMb: number;
    lightweightMode: boolean;
    closeToLightweight: boolean;
    miniPinned: boolean;
    autostartEnabled: boolean;
    edgeCornerDeadzonePx: number;
    showSwitchHud: boolean;
    receiveDir: string;
    connectedPeers: number;
  }> {
    return {
      processRssMb: 22.4,
      lightweightMode: true,
      closeToLightweight: this.closeToLightweight,
      miniPinned: this.miniPinned,
      autostartEnabled: this.autostartEnabled,
      edgeCornerDeadzonePx: this.edgeCornerDeadzonePx,
      showSwitchHud: this.showSwitchHud,
      receiveDir: "~/Downloads/MeshDesk",
      connectedPeers: this.state.nodes.filter((n) => !n.is_local && n.status === "online").length,
    };
  }

  async setCloseToLightweight(enabled: boolean): Promise<boolean> {
    this.closeToLightweight = enabled;
    return enabled;
  }

  async setMiniPinned(pinned: boolean): Promise<boolean> {
    this.miniPinned = pinned;
    return pinned;
  }

  async setAutostartEnabled(enabled: boolean): Promise<boolean> {
    this.autostartEnabled = enabled;
    return enabled;
  }

  async setDesktopPreferences(patch: {
    closeToLightweight?: boolean;
    miniPinned?: boolean;
    edgeCornerDeadzonePx?: number;
    showSwitchHud?: boolean;
  }) {
    if (patch.closeToLightweight !== undefined) {
      this.closeToLightweight = patch.closeToLightweight;
    }
    if (patch.miniPinned !== undefined) {
      this.miniPinned = patch.miniPinned;
    }
    if (patch.edgeCornerDeadzonePx !== undefined) {
      this.edgeCornerDeadzonePx = patch.edgeCornerDeadzonePx;
    }
    if (patch.showSwitchHud !== undefined) {
      this.showSwitchHud = patch.showSwitchHud;
    }
    return this.getRuntimeStats();
  }

  async openAccessibilitySettings(): Promise<void> {
    /* preview stub */
  }

  async relaunchAsAdmin(): Promise<void> {
    /* preview stub */
  }

  async revealPath(_path?: string | null): Promise<void> {
    /* preview stub */
  }

  async enterLightweightMode(_showMini = true): Promise<void> {
    /* preview stub */
  }

  async openMainWindow(_target?: unknown): Promise<void> {
    /* preview stub */
  }

  async dismissMiniWindow(): Promise<void> {
    /* preview stub */
  }

  async quitApp(): Promise<void> {
    /* preview stub */
  }

  // -------------------------------------------------------------------------
  // Small helpers used by UI status text
  // -------------------------------------------------------------------------

  describeTransfer(record: FileTransferRecord): string {
    return `${record.filename} · ${formatBytes(record.transferred_bytes)} / ${formatBytes(record.size_bytes)}`;
  }
}

// Keep these helpers referenced so future mock rules can reuse them without
// importing from multiple modules.
export const MOCK_KEYMAP_HELPERS = { IDENTITY_SWAP, cloneChord, modsEqual };
