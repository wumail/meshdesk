//! Frozen shared wire, topology, input, clipboard, PTY, task, audit, and telemetry contracts
//! for MeshDesk (multi-node KVM, matrix remapper, sync, terminal, and audit control plane).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type NodeId = String;

pub const DEFAULT_CONTROL_PORT: u16 = 29710;
pub const DEFAULT_INPUT_PORT: u16 = 29711;
pub const MDNS_SERVICE_TYPE: &str = "_meshdesk._tcp.local.";
pub const PROTOCOL_VERSION: u16 = 1;

// ---------------------------------------------------------------------------
// 1. Node & Topology
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OsKind {
    MacOs,
    Windows,
    Linux,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeRole {
    Desktop,
    Headless,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeerStatus {
    Online,
    Offline,
    Pairing,
    Isolated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeSide {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayRect {
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodePlacement {
    pub node_id: NodeId,
    /// Virtual canvas top-left X coordinate (logical pixels)
    pub x: i32,
    /// Virtual canvas top-left Y coordinate (logical pixels)
    pub y: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeInfo {
    pub node_id: NodeId,
    pub name: String,
    pub os: OsKind,
    pub role: NodeRole,
    pub addr: String,
    pub control_port: u16,
    pub input_port: u16,
    pub displays: Vec<DisplayRect>,
    pub status: PeerStatus,
    pub rtt_ms: Option<f32>,
    pub clipboard_mode: ClipboardSyncMode,
    pub scroll_invert: bool,
    pub ssh_enabled: bool,
    pub is_local: bool,
    pub is_elevated: bool,
    pub has_accessibility: bool,
    /// Peer advertises lossless macOS raw `CGEvent` passthrough support
    /// (`InputEvent::MacRawEvent`) for trackpad gestures and phased scroll.
    #[serde(default, skip_serializing_if = "is_false")]
    pub supports_mac_raw_events: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TopologyConfig {
    pub placements: Vec<NodePlacement>,
    pub edge_hysteresis_px: i32,
    /// Maps slot 1..=9 (e.g. Opt+1..9) to target NodeId
    pub hotkey_slots: BTreeMap<u8, NodeId>,
    /// Monotonic last-write timestamp (ms since Unix epoch) for LWW sync across offline/reconnecting peers.
    #[serde(default)]
    pub updated_at_ms: u64,
}

impl Default for TopologyConfig {
    fn default() -> Self {
        Self {
            placements: Vec::new(),
            edge_hysteresis_px: 12,
            hotkey_slots: BTreeMap::new(),
            updated_at_ms: 0,
        }
    }
}

// ---------------------------------------------------------------------------
// 2. Input & Matrix Keymap
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogicalKey {
    // Letters
    A, B, C, D, E, F, G, H, I, J, K, L, M,
    N, O, P, Q, R, S, T, U, V, W, X, Y, Z,
    // Digits
    Key0, Key1, Key2, Key3, Key4, Key5, Key6, Key7, Key8, Key9,
    // Function keys
    F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
    F13, F14, F15, F16, F17, F18, F19, F20, F21, F22, F23, F24,
    // Whitespace / Editing / Symbols
    Enter, Escape, Backspace, Tab, Space,
    Minus, Equal, LeftBracket, RightBracket, Backslash,
    Semicolon, Quote, Grave, Comma, Period, Slash,
    CapsLock,
    // Navigation
    Insert, Delete, Home, End, PageUp, PageDown,
    ArrowUp, ArrowDown, ArrowLeft, ArrowRight,
    PrintScreen, ScrollLock, Pause,
    // Numpad
    NumLock, Numpad0, Numpad1, Numpad2, Numpad3, Numpad4,
    Numpad5, Numpad6, Numpad7, Numpad8, Numpad9,
    NumpadAdd, NumpadSubtract, NumpadMultiply, NumpadDivide,
    NumpadDecimal, NumpadEnter,
    // Modifiers
    LeftCtrl, RightCtrl,
    LeftAlt, RightAlt,
    LeftShift, RightShift,
    LeftMeta, RightMeta,
    // Media
    VolumeUp, VolumeDown, VolumeMute, MediaPlayPause, MediaNext, MediaPrev,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModifierRole {
    Ctrl,
    Alt,
    Shift,
    Meta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct ModifierMask {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

impl ModifierMask {
    pub const EMPTY: Self = Self {
        ctrl: false,
        alt: false,
        shift: false,
        meta: false,
    };

    pub fn is_empty(&self) -> bool {
        !self.ctrl && !self.alt && !self.shift && !self.meta
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyChord {
    pub key: LogicalKey,
    pub mods: ModifierMask,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum RemapTarget {
    Chord(KeyChord),
    Swallow,
    Passthrough,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutRule {
    pub id: String,
    pub enabled: bool,
    pub description: String,
    pub from: KeyChord,
    pub to: RemapTarget,
    /// Optional substring/glob match on target foreground app/process name (e.g. "terminal", "wezterm", "iterm2", "wt.exe")
    pub app_filter: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModifierSwap {
    pub ctrl: ModifierRole,
    pub alt: ModifierRole,
    pub shift: ModifierRole,
    pub meta: ModifierRole,
}

impl Default for ModifierSwap {
    fn default() -> Self {
        Self {
            ctrl: ModifierRole::Ctrl,
            alt: ModifierRole::Alt,
            shift: ModifierRole::Shift,
            meta: ModifierRole::Meta,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemapProfile {
    pub id: String,
    pub name: String,
    pub source_os: OsKind,
    pub target_os: OsKind,
    pub target_node_id: Option<NodeId>,
    pub modifier_swap: ModifierSwap,
    pub shortcut_rules: Vec<ShortcutRule>,
    pub scroll_invert: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemapMatrixConfig {
    pub profiles: Vec<RemapProfile>,
    pub panic_hotkey_label: String,
}

impl Default for RemapMatrixConfig {
    fn default() -> Self {
        Self {
            profiles: Vec::new(),
            panic_hotkey_label: "Ctrl + Alt + Shift + Esc".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputEvent {
    MouseMoveRel { dx: i32, dy: i32 },
    MouseMoveAbs { nx: f32, ny: f32 },
    MouseButton { button: MouseButton, down: bool },
    MouseScroll {
        dx: i32,
        dy: i32,
        /// When true, `dx`/`dy` are logical pixels from a continuous scroll
        /// device (trackpad / Magic Trackpad / Magic Mouse / Precision Touchpad).
        /// When false (default), `dx`/`dy` are discrete wheel ticks/lines.
        /// Canonical sign: `dy > 0` = scroll up, `dx > 0` = scroll right.
        #[serde(default, skip_serializing_if = "is_false")]
        pixel: bool,
    },
    /// Lossless serialized macOS `CGEvent` (`CGEventCreateData` / `CGEventCreateFromData`)
    /// for Mac-to-Mac trackpad gestures (pinch, rotate, smart zoom, swipe/dock gestures,
    /// Force Touch) and phase-accurate continuous trackpad scroll.
    MacRawEvent {
        event_type: u32,
        data_base64: String,
    },
    Key { key: LogicalKey, down: bool, mods: ModifierMask },
    ReleaseAll,
    EnterEdge { edge: EdgeSide, norm_pos: f32 },
    LeaveFocus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputDatagram {
    pub seq: u64,
    pub source_node: NodeId,
    pub target_node: NodeId,
    pub event: InputEvent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRemapTestResult {
    pub profile_id: String,
    pub profile_name: String,
    pub matched_rule_id: Option<String>,
    pub output: RemapTarget,
}

// ---------------------------------------------------------------------------
// 3. Clipboard & File Transfer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardSyncMode {
    Bidirectional,
    SendOnly,
    Paused,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClipboardContent {
    Text { text: String },
    ImagePng { width: u32, height: u32, png_base64: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardItem {
    pub id: String,
    pub origin_node: NodeId,
    pub origin_name: String,
    pub lamport_ts: u64,
    pub sha256: String,
    pub created_at: String,
    pub content: ClipboardContent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTransferRecord {
    pub id: String,
    pub filename: String,
    pub size_bytes: u64,
    pub source_node: NodeId,
    pub target_nodes: Vec<NodeId>,
    pub transferred_bytes: u64,
    pub status: TransferStatus,
    pub sha256: String,
    pub saved_path: Option<String>,
    pub error: Option<String>,
}

// ---------------------------------------------------------------------------
// 4. Remote PTY Terminal & Generic Custom Tasks
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtySessionInfo {
    pub session_id: String,
    pub node_id: NodeId,
    pub title: String,
    pub shell: String,
    pub cols: u16,
    pub rows: u16,
    pub created_at: String,
    pub alive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomTaskSpec {
    pub id: String,
    pub node_id: NodeId,
    pub name: String,
    pub cwd: String,
    pub command: String,
    pub watch_port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomTaskStatus {
    pub task_id: String,
    pub running: bool,
    pub pid: Option<u32>,
    pub port_open: Option<bool>,
    pub last_exit_code: Option<i32>,
    pub recent_output: String,
}

// ---------------------------------------------------------------------------
// 5. Unified Audit & Fleet Telemetry
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditSource {
    PtyTerminal,
    OpenSsh,
    PowerShell,
    FileTransfer,
    Kvm,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditSeverity {
    Info,
    Warn,
    Alert,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEvent {
    pub id: String,
    pub timestamp: String,
    pub node_id: NodeId,
    pub node_name: String,
    pub source: AuditSource,
    pub severity: AuditSeverity,
    pub actor: String,
    pub command_or_summary: String,
    pub detail: Option<String>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpuStats {
    pub name: String,
    pub util_pct: f32,
    pub mem_used_mb: u64,
    pub mem_total_mb: u64,
    pub temp_c: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostTelemetry {
    pub node_id: NodeId,
    pub cpu_pct: f32,
    pub mem_used_mb: u64,
    pub mem_total_mb: u64,
    pub disk_used_gb: f32,
    pub disk_total_gb: f32,
    pub gpus: Vec<GpuStats>,
    pub active_ssh_sessions: u32,
    pub sshd_running: Option<bool>,
    pub uptime_sec: u64,
    pub updated_at: String,
}

// ---------------------------------------------------------------------------
// 6. Wire Protocol & Snapshot State
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "msg_type", rename_all = "snake_case")]
pub enum MeshWireMessage {
    Hello {
        protocol_version: u16,
        node: NodeInfo,
        cert_fingerprint: String,
    },
    PairRequest {
        node: NodeInfo,
        pairing_code: String,
        cert_fingerprint: String,
    },
    PairAccept {
        accepted: bool,
        node: NodeInfo,
        reason: Option<String>,
    },
    Heartbeat {
        node_id: NodeId,
        sent_at_ms: u64,
        ack_at_ms: Option<u64>,
    },
    Telemetry {
        telemetry: HostTelemetry,
    },
    TopologySync {
        topology: TopologyConfig,
    },
    ClipboardPush {
        item: ClipboardItem,
    },
    FileOffer {
        transfer_id: String,
        filename: String,
        size_bytes: u64,
        sha256: String,
        source_node: NodeId,
        target_nodes: Vec<NodeId>,
    },
    FileChunk {
        transfer_id: String,
        offset: u64,
        data_base64: String,
        eof: bool,
    },
    FileAck {
        transfer_id: String,
        node_id: NodeId,
        accepted: bool,
        received_bytes: u64,
        saved_path: Option<String>,
        error: Option<String>,
    },
    PtyOpen {
        session_id: String,
        title: String,
        cols: u16,
        rows: u16,
    },
    PtyInput {
        session_id: String,
        data_base64: String,
    },
    PtyResize {
        session_id: String,
        cols: u16,
        rows: u16,
    },
    PtyOutput {
        session_id: String,
        data_base64: String,
    },
    PtyClose {
        session_id: String,
        exit_code: Option<i32>,
    },
    AuditPush {
        event: AuditEvent,
    },
    NodeControl {
        action: NodeControlAction,
    },
    TaskCommand {
        request_id: String,
        action: TaskAction,
    },
    TaskResult {
        request_id: String,
        statuses: Vec<CustomTaskStatus>,
        error: Option<String>,
    },
    Input {
        datagram: InputDatagram,
    },
    NodeInfoUpdate {
        node: NodeInfo,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum NodeControlAction {
    SetIsolated { isolated: bool },
    ToggleSshd { enable: bool },
    SetClipboardMode { mode: ClipboardSyncMode },
    PanicRelease,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum TaskAction {
    Upsert { spec: CustomTaskSpec },
    Delete { task_id: String },
    Run { task_id: String },
    Stop { task_id: String },
    List,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairingSessionInfo {
    pub code: String,
    pub fingerprint: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscoveredPeer {
    pub node_id: NodeId,
    pub name: String,
    pub os: OsKind,
    pub role: NodeRole,
    pub addr: String,
    pub control_port: u16,
    pub input_port: u16,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshStateSnapshot {
    pub local_node_id: NodeId,
    pub nodes: Vec<NodeInfo>,
    pub discovered: Vec<DiscoveredPeer>,
    pub topology: TopologyConfig,
    pub focused_node_id: NodeId,
    pub kvm_enabled: bool,
    pub active_pairing: Option<PairingSessionInfo>,
    pub telemetry: BTreeMap<NodeId, HostTelemetry>,
    pub clipboard_history: Vec<ClipboardItem>,
    pub transfers: Vec<FileTransferRecord>,
    pub pty_sessions: Vec<PtySessionInfo>,
    pub custom_tasks: Vec<CustomTaskSpec>,
    pub task_statuses: BTreeMap<String, CustomTaskStatus>,
    pub audit_events: Vec<AuditEvent>,
}
