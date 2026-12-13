/**
 * Exact TypeScript mirror of `crates/meshdesk-proto/src/lib.rs`.
 *
 * Rust structs serialize with their native snake_case field names. Enums use
 * `#[serde(rename_all = "snake_case")]`; adjacently/internally tagged enums are
 * represented with the same tag names (`kind`, `type`, `msg_type`, `action`).
 */

export type NodeId = string;

export const DEFAULT_CONTROL_PORT = 29710;
export const DEFAULT_INPUT_PORT = 29711;
export const MDNS_SERVICE_TYPE = "_meshdesk._tcp.local.";
export const PROTOCOL_VERSION = 1;

// ---------------------------------------------------------------------------
// 1. Node & Topology
// ---------------------------------------------------------------------------

export type OsKind = "mac_os" | "windows" | "linux";
export type NodeRole = "desktop" | "headless";
export type PeerStatus = "online" | "offline" | "pairing" | "isolated";
export type EdgeSide = "left" | "right" | "top" | "bottom";

export interface DisplayRect {
  id: string;
  x: number;
  y: number;
  width: number;
  height: number;
  scale: number;
  primary: boolean;
}

export interface NodePlacement {
  node_id: NodeId;
  /** Virtual canvas top-left X coordinate (logical pixels). */
  x: number;
  /** Virtual canvas top-left Y coordinate (logical pixels). */
  y: number;
}

export interface NodeInfo {
  node_id: NodeId;
  name: string;
  os: OsKind;
  role: NodeRole;
  addr: string;
  control_port: number;
  input_port: number;
  displays: DisplayRect[];
  status: PeerStatus;
  rtt_ms: number | null;
  clipboard_mode: ClipboardSyncMode;
  scroll_invert: boolean;
  ssh_enabled: boolean;
  is_local: boolean;
  is_elevated: boolean;
  has_accessibility: boolean;
  supports_mac_raw_events?: boolean;
}

export interface TopologyConfig {
  placements: NodePlacement[];
  edge_hysteresis_px: number;
  /** Maps slot 1..=9 (e.g. Opt+1..9) to a target NodeId. JSON keys are strings. */
  hotkey_slots: Record<number, NodeId>;
  /** Monotonic last-write timestamp (ms) for LWW sync across offline peers. */
  updated_at_ms?: number;
}

// ---------------------------------------------------------------------------
// 2. Input & Matrix Keymap
// ---------------------------------------------------------------------------

export type LogicalKey =
  | "a" | "b" | "c" | "d" | "e" | "f" | "g" | "h" | "i" | "j" | "k" | "l" | "m"
  | "n" | "o" | "p" | "q" | "r" | "s" | "t" | "u" | "v" | "w" | "x" | "y" | "z"
  | "key0" | "key1" | "key2" | "key3" | "key4" | "key5" | "key6" | "key7" | "key8" | "key9"
  | "f1" | "f2" | "f3" | "f4" | "f5" | "f6" | "f7" | "f8" | "f9" | "f10" | "f11" | "f12"
  | "f13" | "f14" | "f15" | "f16" | "f17" | "f18" | "f19" | "f20" | "f21" | "f22" | "f23" | "f24"
  | "enter" | "escape" | "backspace" | "tab" | "space"
  | "minus" | "equal" | "left_bracket" | "right_bracket" | "backslash"
  | "semicolon" | "quote" | "grave" | "comma" | "period" | "slash"
  | "caps_lock"
  | "insert" | "delete" | "home" | "end" | "page_up" | "page_down"
  | "arrow_up" | "arrow_down" | "arrow_left" | "arrow_right"
  | "print_screen" | "scroll_lock" | "pause"
  | "num_lock" | "numpad0" | "numpad1" | "numpad2" | "numpad3" | "numpad4"
  | "numpad5" | "numpad6" | "numpad7" | "numpad8" | "numpad9"
  | "numpad_add" | "numpad_subtract" | "numpad_multiply" | "numpad_divide"
  | "numpad_decimal" | "numpad_enter"
  | "left_ctrl" | "right_ctrl"
  | "left_alt" | "right_alt"
  | "left_shift" | "right_shift"
  | "left_meta" | "right_meta"
  | "volume_up" | "volume_down" | "volume_mute" | "media_play_pause" | "media_next" | "media_prev";

export type ModifierRole = "ctrl" | "alt" | "shift" | "meta";

export interface ModifierMask {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  meta: boolean;
}

export interface KeyChord {
  key: LogicalKey;
  mods: ModifierMask;
}

export type RemapTarget =
  | { kind: "chord"; value: KeyChord }
  | { kind: "swallow" }
  | { kind: "passthrough" };

export interface ShortcutRule {
  id: string;
  enabled: boolean;
  description: string;
  from: KeyChord;
  to: RemapTarget;
  /** Optional substring/glob match on the foreground app/process name. */
  app_filter: string | null;
}

export interface ModifierSwap {
  ctrl: ModifierRole;
  alt: ModifierRole;
  shift: ModifierRole;
  meta: ModifierRole;
}

export interface RemapProfile {
  id: string;
  name: string;
  source_os: OsKind;
  target_os: OsKind;
  target_node_id: NodeId | null;
  modifier_swap: ModifierSwap;
  shortcut_rules: ShortcutRule[];
  scroll_invert: boolean;
}

export interface RemapMatrixConfig {
  profiles: RemapProfile[];
  panic_hotkey_label: string;
}

export type MouseButton = "left" | "right" | "middle" | "back" | "forward";

export type InputEvent =
  | { type: "mouse_move_rel"; dx: number; dy: number }
  | { type: "mouse_move_abs"; nx: number; ny: number }
  | { type: "mouse_button"; button: MouseButton; down: boolean }
  | { type: "mouse_scroll"; dx: number; dy: number; pixel?: boolean }
  | { type: "mac_raw_event"; event_type: number; data_base64: string }
  | { type: "key"; key: LogicalKey; down: boolean; mods: ModifierMask }
  | { type: "release_all" }
  | { type: "enter_edge"; edge: EdgeSide; norm_pos: number }
  | { type: "leave_focus" };

export interface InputDatagram {
  seq: number;
  source_node: NodeId;
  target_node: NodeId;
  event: InputEvent;
}

export interface KeyRemapTestResult {
  profile_id: string;
  profile_name: string;
  matched_rule_id: string | null;
  output: RemapTarget;
}

// ---------------------------------------------------------------------------
// 3. Clipboard & File Transfer
// ---------------------------------------------------------------------------

export type ClipboardSyncMode = "bidirectional" | "send_only" | "paused";

export type ClipboardContent =
  | { kind: "text"; text: string }
  | { kind: "image_png"; width: number; height: number; png_base64: string };

export interface ClipboardItem {
  id: string;
  origin_node: NodeId;
  origin_name: string;
  lamport_ts: number;
  sha256: string;
  created_at: string;
  content: ClipboardContent;
}

export type TransferStatus = "pending" | "in_progress" | "completed" | "failed";

export interface FileTransferRecord {
  id: string;
  filename: string;
  size_bytes: number;
  source_node: NodeId;
  target_nodes: NodeId[];
  transferred_bytes: number;
  status: TransferStatus;
  sha256: string;
  saved_path: string | null;
  error: string | null;
}

// ---------------------------------------------------------------------------
// 4. Remote PTY Terminal & Generic Custom Tasks
// ---------------------------------------------------------------------------

export interface PtySessionInfo {
  session_id: string;
  node_id: NodeId;
  title: string;
  shell: string;
  cols: number;
  rows: number;
  created_at: string;
  alive: boolean;
}

export interface CustomTaskSpec {
  id: string;
  node_id: NodeId;
  name: string;
  cwd: string;
  command: string;
  watch_port: number | null;
}

export interface CustomTaskStatus {
  task_id: string;
  running: boolean;
  pid: number | null;
  port_open: boolean | null;
  last_exit_code: number | null;
  recent_output: string;
}

// ---------------------------------------------------------------------------
// 5. Unified Audit & Fleet Telemetry
// ---------------------------------------------------------------------------

export type AuditSource =
  | "pty_terminal"
  | "open_ssh"
  | "power_shell"
  | "file_transfer"
  | "kvm"
  | "system";

export type AuditSeverity = "info" | "warn" | "alert";

export interface AuditEvent {
  id: string;
  timestamp: string;
  node_id: NodeId;
  node_name: string;
  source: AuditSource;
  severity: AuditSeverity;
  actor: string;
  command_or_summary: string;
  detail: string | null;
  exit_code: number | null;
  duration_ms: number | null;
}

export interface GpuStats {
  name: string;
  util_pct: number;
  mem_used_mb: number;
  mem_total_mb: number;
  temp_c: number | null;
}

export interface HostTelemetry {
  node_id: NodeId;
  cpu_pct: number;
  mem_used_mb: number;
  mem_total_mb: number;
  disk_used_gb: number;
  disk_total_gb: number;
  gpus: GpuStats[];
  active_ssh_sessions: number;
  sshd_running: boolean | null;
  uptime_sec: number;
  updated_at: string;
}

// ---------------------------------------------------------------------------
// 6. Wire Protocol & Snapshot State
// ---------------------------------------------------------------------------

export type NodeControlAction =
  | { action: "set_isolated"; isolated: boolean }
  | { action: "toggle_sshd"; enable: boolean }
  | { action: "set_clipboard_mode"; mode: ClipboardSyncMode }
  | { action: "panic_release" };

export type TaskAction =
  | { action: "upsert"; spec: CustomTaskSpec }
  | { action: "delete"; task_id: string }
  | { action: "run"; task_id: string }
  | { action: "stop"; task_id: string }
  | { action: "list" };

export type MeshWireMessage =
  | { msg_type: "hello"; protocol_version: number; node: NodeInfo; cert_fingerprint: string }
  | { msg_type: "pair_request"; node: NodeInfo; pairing_code: string; cert_fingerprint: string }
  | { msg_type: "pair_accept"; accepted: boolean; node: NodeInfo; reason: string | null }
  | { msg_type: "heartbeat"; node_id: NodeId; sent_at_ms: number; ack_at_ms: number | null }
  | { msg_type: "telemetry"; telemetry: HostTelemetry }
  | { msg_type: "topology_sync"; topology: TopologyConfig }
  | { msg_type: "clipboard_push"; item: ClipboardItem }
  | {
      msg_type: "file_offer";
      transfer_id: string;
      filename: string;
      size_bytes: number;
      sha256: string;
      source_node: NodeId;
      target_nodes: NodeId[];
    }
  | { msg_type: "file_chunk"; transfer_id: string; offset: number; data_base64: string; eof: boolean }
  | {
      msg_type: "file_ack";
      transfer_id: string;
      node_id: NodeId;
      accepted: boolean;
      received_bytes: number;
      saved_path: string | null;
      error: string | null;
    }
  | { msg_type: "pty_open"; session_id: string; title: string; cols: number; rows: number }
  | { msg_type: "pty_input"; session_id: string; data_base64: string }
  | { msg_type: "pty_resize"; session_id: string; cols: number; rows: number }
  | { msg_type: "pty_output"; session_id: string; data_base64: string }
  | { msg_type: "pty_close"; session_id: string; exit_code: number | null }
  | { msg_type: "audit_push"; event: AuditEvent }
  | { msg_type: "node_control"; action: NodeControlAction }
  | { msg_type: "task_command"; request_id: string; action: TaskAction }
  | { msg_type: "task_result"; request_id: string; statuses: CustomTaskStatus[]; error: string | null };

export interface PairingSessionInfo {
  code: string;
  fingerprint: string;
  expires_at: string;
}

export interface DiscoveredPeer {
  node_id: NodeId;
  name: string;
  os: OsKind;
  role: NodeRole;
  addr: string;
  control_port: number;
  input_port: number;
  fingerprint: string;
}

export interface MeshStateSnapshot {
  local_node_id: NodeId;
  nodes: NodeInfo[];
  discovered: DiscoveredPeer[];
  topology: TopologyConfig;
  focused_node_id: NodeId;
  kvm_enabled: boolean;
  active_pairing: PairingSessionInfo | null;
  telemetry: Record<NodeId, HostTelemetry>;
  clipboard_history: ClipboardItem[];
  transfers: FileTransferRecord[];
  pty_sessions: PtySessionInfo[];
  custom_tasks: CustomTaskSpec[];
  task_statuses: Record<string, CustomTaskStatus>;
  audit_events: AuditEvent[];
}

// ---------------------------------------------------------------------------
// 7. Tauri event payloads
// ---------------------------------------------------------------------------

export interface PtyOutputPayload {
  session_id: string;
  data_base64: string;
}

export interface PtyExitPayload {
  session_id: string;
  exit_code: number | null;
}

export interface FocusPayload {
  focused_node_id: string;
  kvm_enabled: boolean;
}

export type MeshEventName =
  | "mesh:state"
  | "mesh:telemetry"
  | "mesh:clipboard"
  | "mesh:transfer"
  | "mesh:pty-output"
  | "mesh:pty-exit"
  | "mesh:audit"
  | "mesh:focus";

/** Extra browser-only metadata so the mock can render real file sizes/progress. */
export interface FileMeta {
  path: string;
  name: string;
  size: number;
}
