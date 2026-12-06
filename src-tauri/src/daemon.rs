//! Pure-Rust persistent MeshDesk Daemon for macOS.
//!
//! Runs `MeshRuntime` + `KvmController` + Localhost NDJSON IPC Server + native
//! AppKit Tray / Liquid Glass HUD / Liquid Glass Mini Panel — with ZERO WebKit /
//! WebView loaded in this process. When the user requests the full console
//! (topology, keymap, PTY terminal, audit, updater), this daemon spawns a
//! short-lived `--ui-window` child process that exits cleanly when closed so the
//! OS reclaims 100% of WebView memory.

#![cfg(target_os = "macos")]

use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use auto_launch::{AutoLaunch, AutoLaunchBuilder};
use meshdesk_core::telemetry::{current_process_rss_mb, release_process_memory};
use meshdesk_core::{DesktopPreferences, MeshRuntime, MeshRuntimeEvent, MeshStartOptions};
use meshdesk_input::{platform, KvmController, OutboundInput, RemapEngine};
use meshdesk_proto::{
    AuditSource, ClipboardContent, ClipboardSyncMode, CustomTaskSpec, InputEvent, KeyChord,
    MeshStateSnapshot, NodeId, NodeRole, OsKind, PeerStatus, RemapMatrixConfig, TopologyConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc};
use tracing::{debug, error, info, warn};

use crate::ipc_proto::{
    self, ClientHandshake, DaemonEndpoint, DaemonPushEvent, RpcRequest, RpcResponse,
};
use crate::macos_bridge;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonRuntimeStats {
    pub process_rss_mb: f64,
    pub lightweight_mode: bool,
    pub close_to_lightweight: bool,
    pub mini_pinned: bool,
    pub autostart_enabled: bool,
    pub edge_corner_deadzone_px: i32,
    pub show_switch_hud: bool,
    pub receive_dir: String,
    pub connected_peers: usize,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct NativeHudPayload {
    node_id: String,
    name: String,
    os: OsKind,
    slot: Option<u8>,
    is_local: bool,
    kvm_enabled: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct NativeNodeRow {
    node_id: String,
    name: String,
    os: String,
    online: bool,
    is_local: bool,
    focused: bool,
    slot: Option<u8>,
    subtitle: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct NativeClipPreview {
    kind: String,
    preview: String,
    raw_text: String,
    origin: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct NativeUiState {
    kvm_enabled: bool,
    focused_name: String,
    focused_slot: Option<u8>,
    online_count: usize,
    process_rss_mb: f64,
    local_clip_mode: String,
    show_switch_hud: bool,
    autostart_enabled: bool,
    close_to_lightweight: bool,
    mini_pinned: bool,
    version: String,
    menu_signature: String,
    nodes: Vec<NativeNodeRow>,
    latest_clip: Option<NativeClipPreview>,
}

struct DaemonCore {
    runtime: Arc<MeshRuntime>,
    controller: Mutex<Option<KvmController>>,
    quitting: AtomicBool,
    close_to_lightweight: AtomicBool,
    mini_pinned: AtomicBool,
    mini_visible: AtomicBool,
    autostart_enabled: AtomicBool,
    edge_corner_deadzone_px: AtomicI32,
    show_switch_hud: AtomicBool,
    last_hud_state: Mutex<Option<(String, bool)>>,
    last_explicit_focus_at: Mutex<Option<Instant>>,
    ui_child: Mutex<Option<Child>>,
    ui_subscribers: AtomicUsize,
    push_tx: broadcast::Sender<DaemonPushEvent>,
    ipc_token: String,
}

impl DaemonCore {
    fn controller<T>(&self, f: impl FnOnce(&mut KvmController) -> T) -> Result<T, String> {
        let mut guard = self
            .controller
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        match guard.as_mut() {
            Some(c) => Ok(f(c)),
            None => Err("KVM controller unavailable on this host".to_string()),
        }
    }

    fn current_prefs(&self) -> DesktopPreferences {
        DesktopPreferences {
            close_to_lightweight: self.close_to_lightweight.load(Ordering::Relaxed),
            mini_pinned: self.mini_pinned.load(Ordering::Relaxed),
            edge_corner_deadzone_px: self.edge_corner_deadzone_px.load(Ordering::Relaxed),
            show_switch_hud: self.show_switch_hud.load(Ordering::Relaxed),
        }
    }

    fn sync_controller_config(&self) {
        let snapshot = self.runtime.state_snapshot();
        let _ = self.controller(|c| {
            c.set_nodes(snapshot.nodes.clone());
            c.set_topology(snapshot.topology.clone());
        });
    }

    fn apply_kvm_enabled(&self, enabled: bool) -> bool {
        let events = self
            .controller(|c| c.set_kvm_enabled_routed(enabled))
            .unwrap_or_default();
        let applied = self.runtime.toggle_kvm_enabled(enabled);
        dispatch_outbound_inputs(self.runtime.clone(), events);
        applied
    }

    fn apply_panic_release(&self) {
        let events = self
            .controller(|c| {
                let mut out = c.set_kvm_enabled_routed(false);
                out.extend(c.panic_release_routed());
                out
            })
            .unwrap_or_default();
        self.runtime.trigger_panic_release();
        dispatch_outbound_inputs(self.runtime.clone(), events);
    }

    fn focus_node(&self, node_id: &str) -> Result<(), String> {
        self.runtime.focus_node(node_id).map_err(|e| format!("{e:#}"))?;
        *self
            .last_explicit_focus_at
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(Instant::now());
        let events = self
            .controller(|c| {
                c.focus_node(node_id);
                c.take_outbound_routed()
            })
            .unwrap_or_default();
        dispatch_outbound_inputs(self.runtime.clone(), events);
        if node_id != self.runtime.local_node_id() {
            macos_bridge::hide_mini();
        }
        Ok(())
    }

    fn return_kvm_to_local(&self) {
        let allow_auto_release = self
            .last_explicit_focus_at
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .map(|at| at.elapsed() > Duration::from_millis(450))
            .unwrap_or(true);
        if !allow_auto_release {
            return;
        }
        let local_id = self.runtime.local_node_id().to_string();
        if self.runtime.state_snapshot().focused_node_id == local_id {
            return;
        }
        let _ = self.runtime.focus_node(&local_id);
        let events = self
            .controller(|c| {
                c.focus_node(&local_id);
                c.take_outbound_routed()
            })
            .unwrap_or_default();
        dispatch_outbound_inputs(self.runtime.clone(), events);
    }

    fn emit_push(&self, event: &str, payload: Value) {
        if self.ui_subscribers.load(Ordering::Relaxed) == 0 && event != "daemon:shutdown" {
            return;
        }
        let _ = self.push_tx.send(DaemonPushEvent {
            event: event.to_string(),
            payload,
        });
    }

    fn build_runtime_stats(&self) -> DaemonRuntimeStats {
        let snapshot = self.runtime.state_snapshot();
        let connected_peers = snapshot
            .nodes
            .iter()
            .filter(|n| !n.is_local && n.status == PeerStatus::Online)
            .count();
        DaemonRuntimeStats {
            process_rss_mb: current_process_rss_mb(),
            lightweight_mode: self.runtime.is_lightweight_mode(),
            close_to_lightweight: self.close_to_lightweight.load(Ordering::Relaxed),
            mini_pinned: self.mini_pinned.load(Ordering::Relaxed),
            autostart_enabled: self.autostart_enabled.load(Ordering::Relaxed),
            edge_corner_deadzone_px: self.edge_corner_deadzone_px.load(Ordering::Relaxed),
            show_switch_hud: self.show_switch_hud.load(Ordering::Relaxed),
            receive_dir: self.runtime.receive_dir().to_string_lossy().to_string(),
            connected_peers,
        }
    }

    fn push_native_state(&self) {
        let snapshot = self.runtime.state_snapshot();
        let state = build_native_ui_state(&snapshot, self);
        macos_bridge::update_state(&state);
    }

    fn show_focus_hud(&self, focused_node_id: &str, kvm_enabled: bool) {
        if !self.show_switch_hud.load(Ordering::Relaxed) {
            return;
        }
        let snapshot = self.runtime.state_snapshot();
        let Some(node) = snapshot.nodes.iter().find(|n| n.node_id == focused_node_id) else {
            return;
        };
        let slot = slot_for_node(&snapshot, &node.node_id);
        macos_bridge::show_hud(&NativeHudPayload {
            node_id: node.node_id.clone(),
            name: node.name.clone(),
            os: node.os,
            slot,
            is_local: node.is_local,
            kvm_enabled,
        });
    }

    fn open_main_ui(&self, view: Option<String>, node_id: Option<String>, action: Option<String>) {
        macos_bridge::hide_mini();
        self.runtime.set_lightweight_mode(false);

        // If a UI subprocess is already alive & connected, raise/navigate it over IPC.
        let mut child_guard = self
            .ui_child
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let alive = match child_guard.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        };
        if alive && self.ui_subscribers.load(Ordering::Relaxed) > 0 {
            let _ = self.push_tx.send(DaemonPushEvent {
                event: "mesh:navigate".to_string(),
                payload: json!({
                    "view": view,
                    "nodeId": node_id,
                    "action": action,
                }),
            });
            return;
        }
        *child_guard = None;

        let Ok(exe) = std::env::current_exe() else {
            warn!("failed to locate current_exe for UI subprocess");
            return;
        };
        let mut cmd = Command::new(exe);
        cmd.arg("--ui-window");
        if let Some(v) = view {
            cmd.arg("--view").arg(v);
        }
        if let Some(n) = node_id {
            cmd.arg("--node").arg(n);
        }
        if let Some(a) = action {
            cmd.arg("--action").arg(a);
        }
        match cmd.spawn() {
            Ok(child) => {
                info!(pid = child.id(), "spawned on-demand UI subprocess");
                *child_guard = Some(child);
            }
            Err(error) => {
                error!(%error, "failed to spawn UI subprocess");
            }
        }
    }

    fn enter_lightweight_mode(&self, show_mini: bool) {
        self.runtime.set_lightweight_mode(true);
        let _ = self.push_tx.send(DaemonPushEvent {
            event: "daemon:close-ui".to_string(),
            payload: json!({}),
        });
        if show_mini {
            macos_bridge::show_mini();
        }
        self.push_native_state();
        release_process_memory();
    }

    fn shutdown_all(&self, stop_native_loop: bool) {
        if self.quitting.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.push_tx.send(DaemonPushEvent {
            event: "daemon:shutdown".to_string(),
            payload: json!({}),
        });
        if let Ok(mut guard) = self.ui_child.lock() {
            if let Some(mut child) = guard.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        ipc_proto::remove_endpoint_if_owned(std::process::id());
        self.runtime.shutdown();
        if stop_native_loop {
            macos_bridge::stop_loop();
        }
    }
}

fn slot_for_node(snapshot: &MeshStateSnapshot, node_id: &str) -> Option<u8> {
    snapshot
        .topology
        .hotkey_slots
        .iter()
        .find(|(_, id)| id.as_str() == node_id)
        .map(|(s, _)| *s)
        .or_else(|| {
            snapshot
                .nodes
                .iter()
                .position(|n| n.node_id == node_id)
                .and_then(|idx| u8::try_from(idx + 1).ok())
                .filter(|s| *s <= 9)
        })
}

fn os_kind_str(os: OsKind) -> &'static str {
    match os {
        OsKind::MacOs => "mac_os",
        OsKind::Windows => "windows",
        OsKind::Linux => "linux",
    }
}

fn os_label(os: OsKind) -> &'static str {
    match os {
        OsKind::MacOs => "macOS",
        OsKind::Windows => "Windows",
        OsKind::Linux => "Linux",
    }
}

fn clip_mode_str(mode: ClipboardSyncMode) -> &'static str {
    match mode {
        ClipboardSyncMode::Bidirectional => "bidirectional",
        ClipboardSyncMode::SendOnly => "send_only",
        ClipboardSyncMode::Paused => "paused",
    }
}

fn build_native_ui_state(snapshot: &MeshStateSnapshot, core: &DaemonCore) -> NativeUiState {
    let online_count = snapshot
        .nodes
        .iter()
        .filter(|n| n.status == PeerStatus::Online)
        .count();
    let focused_node = snapshot
        .nodes
        .iter()
        .find(|n| n.node_id == snapshot.focused_node_id);
    let focused_name = focused_node
        .map(|n| n.name.clone())
        .unwrap_or_else(|| "未聚焦".to_string());
    let focused_slot = focused_node.and_then(|n| slot_for_node(snapshot, &n.node_id));
    let local_clip = snapshot
        .nodes
        .iter()
        .find(|n| n.is_local)
        .map(|n| n.clipboard_mode)
        .unwrap_or(ClipboardSyncMode::Bidirectional);

    let autostart = core.autostart_enabled.load(Ordering::Relaxed);
    let mut sig_parts = vec![
        format!("k={}", snapshot.kvm_enabled),
        format!("f={}", snapshot.focused_node_id),
        format!("c={}", clip_mode_str(local_clip)),
        format!("h={}", core.show_switch_hud.load(Ordering::Relaxed)),
        format!("a={autostart}"),
        format!("l={}", core.close_to_lightweight.load(Ordering::Relaxed)),
    ];

    let nodes: Vec<NativeNodeRow> = snapshot
        .nodes
        .iter()
        .map(|n| {
            let slot = slot_for_node(snapshot, &n.node_id);
            let online = n.status == PeerStatus::Online;
            sig_parts.push(format!(
                "{}:{}:{}:{:?}",
                n.node_id, n.name, online, slot
            ));
            let base = if n.is_local {
                os_label(n.os).to_string()
            } else if let Some(rtt) = n.rtt_ms {
                format!("{rtt:.1}ms")
            } else if n.status == PeerStatus::Isolated {
                "已隔离".to_string()
            } else {
                "离线".to_string()
            };
            let subtitle = if let Some(tel) = snapshot.telemetry.get(&n.node_id) {
                if let Some(gpu) = tel.gpus.first() {
                    format!("{base}  CPU {:.0}%  GPU {:.0}%", tel.cpu_pct, gpu.util_pct)
                } else {
                    format!("{base}  CPU {:.0}%", tel.cpu_pct)
                }
            } else {
                base
            };
            NativeNodeRow {
                node_id: n.node_id.clone(),
                name: n.name.clone(),
                os: os_kind_str(n.os).to_string(),
                online,
                is_local: n.is_local,
                focused: snapshot.focused_node_id == n.node_id,
                slot,
                subtitle,
            }
        })
        .collect();

    let latest_clip = snapshot.clipboard_history.first().map(|item| match &item.content {
        ClipboardContent::Text { text } => {
            let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
            NativeClipPreview {
                kind: "text".to_string(),
                preview: collapsed,
                raw_text: text.clone(),
                origin: item.origin_name.clone(),
            }
        }
        ClipboardContent::ImagePng { width, height, .. } => NativeClipPreview {
            kind: "image_png".to_string(),
            preview: format!("[PNG {width}×{height}]"),
            raw_text: String::new(),
            origin: item.origin_name.clone(),
        },
    });

    NativeUiState {
        kvm_enabled: snapshot.kvm_enabled,
        focused_name,
        focused_slot,
        online_count,
        process_rss_mb: current_process_rss_mb(),
        local_clip_mode: clip_mode_str(local_clip).to_string(),
        show_switch_hud: core.show_switch_hud.load(Ordering::Relaxed),
        autostart_enabled: autostart,
        close_to_lightweight: core.close_to_lightweight.load(Ordering::Relaxed),
        mini_pinned: core.mini_pinned.load(Ordering::Relaxed),
        version: APP_VERSION.to_string(),
        menu_signature: sig_parts.join("|"),
        nodes,
        latest_clip,
    }
}

fn build_auto_launch() -> Option<AutoLaunch> {
    let exe = std::env::current_exe().ok()?;
    let exe_str = exe.to_string_lossy().to_string();
    AutoLaunchBuilder::new()
        .set_app_name("MeshDesk")
        .set_app_path(&exe_str)
        .set_args(&["--lightweight"])
        .build()
        .ok()
}

fn is_autostart_enabled() -> bool {
    build_auto_launch()
        .and_then(|al| al.is_enabled().ok())
        .unwrap_or(false)
}

fn set_autostart_enabled(enabled: bool) -> Result<bool, String> {
    let al = build_auto_launch().ok_or_else(|| "auto-launch unavailable".to_string())?;
    if enabled {
        al.enable().map_err(|e| format!("{e:#}"))?;
    } else {
        al.disable().map_err(|e| format!("{e:#}"))?;
    }
    Ok(al.is_enabled().unwrap_or(enabled))
}

fn dispatch_outbound_inputs(runtime: Arc<MeshRuntime>, events: Vec<OutboundInput>) {
    if events.is_empty() {
        return;
    }
    let local_id = runtime.local_node_id();
    let coalesced = crate::coalesce_outbound_inputs(events);
    tokio::spawn(async move {
        for item in coalesced {
            if item.target_node_id.is_empty() || item.target_node_id == local_id {
                continue;
            }
            if let Err(error) = runtime
                .send_input_datagram(&item.target_node_id, item.event)
                .await
            {
                debug!(target = %item.target_node_id, %error, "drop KVM outbound event");
            }
        }
    });
}

fn reveal_path_macos(target: PathBuf) -> Result<(), String> {
    if target.is_file() {
        Command::new("open")
            .args(["-R", &target.to_string_lossy()])
            .spawn()
            .map_err(|e| format!("{e:#}"))?;
    } else {
        let dir = if target.exists() {
            target
        } else {
            target
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
        };
        Command::new("open")
            .arg(dir)
            .spawn()
            .map_err(|e| format!("{e:#}"))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Localhost NDJSON IPC Server
// ---------------------------------------------------------------------------

async fn run_ipc_server(listener: TcpListener, core: Arc<DaemonCore>) {
    loop {
        let (stream, _) = match listener.accept().await {
            Ok(pair) => pair,
            Err(error) => {
                if core.quitting.load(Ordering::Relaxed) {
                    break;
                }
                warn!(%error, "daemon IPC accept error");
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        let core_clone = core.clone();
        tokio::spawn(async move {
            handle_ipc_client(stream, core_clone).await;
        });
    }
}

async fn handle_ipc_client(stream: TcpStream, core: Arc<DaemonCore>) {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut first_line = String::new();
    if reader.read_line(&mut first_line).await.unwrap_or(0) == 0 {
        return;
    }
    let Ok(handshake) = serde_json::from_str::<ClientHandshake>(first_line.trim()) else {
        return;
    };
    if handshake.auth != core.ipc_token {
        return;
    }

    if handshake.role == "events" {
        core.ui_subscribers.fetch_add(1, Ordering::SeqCst);
        let mut rx = core.push_tx.subscribe();
        // Immediately send fresh snapshot so UI hydrates instantly on connect.
        let initial = DaemonPushEvent {
            event: "mesh:state".to_string(),
            payload: serde_json::to_value(core.runtime.state_snapshot()).unwrap_or(Value::Null),
        };
        if let Ok(mut line) = serde_json::to_string(&initial) {
            line.push('\n');
            if write_half.write_all(line.as_bytes()).await.is_err() {
                core.ui_subscribers.fetch_sub(1, Ordering::SeqCst);
                return;
            }
        }
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let is_shutdown = ev.event == "daemon:shutdown";
                    if let Ok(mut line) = serde_json::to_string(&ev) {
                        line.push('\n');
                        if write_half.write_all(line.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                    if is_shutdown {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
        let prev = core.ui_subscribers.fetch_sub(1, Ordering::SeqCst);
        if prev == 1 && !core.quitting.load(Ordering::Relaxed) {
            // UI subprocess disconnected -> automatically return runtime to lightweight mode!
            core.runtime.set_lightweight_mode(true);
            core.push_native_state();
            release_process_memory();
        }
        return;
    }

    // RPC role — full-duplex concurrent dispatch so slow RPCs (`join_peer`,
    // `send_files`, `run_custom_task`) never block fast RPCs (`pty_write`, `focus_node`, `panic`).
    let (resp_tx, mut resp_rx) = mpsc::unbounded_channel::<RpcResponse>();
    let writer_task = tokio::spawn(async move {
        while let Some(resp) = resp_rx.recv().await {
            if let Ok(mut out) = serde_json::to_string(&resp) {
                out.push('\n');
                if write_half.write_all(out.as_bytes()).await.is_err() {
                    break;
                }
            }
        }
    });

    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Ok(req) = serde_json::from_str::<RpcRequest>(line.trim()) else {
            continue;
        };
        let core_req = core.clone();
        let tx_req = resp_tx.clone();
        tokio::spawn(async move {
            let id = req.id;
            let resp = match dispatch_rpc(&core_req, &req.method, req.params).await {
                Ok(val) => RpcResponse {
                    id,
                    ok: true,
                    result: Some(val),
                    error: None,
                },
                Err(msg) => RpcResponse {
                    id,
                    ok: false,
                    result: None,
                    error: Some(msg),
                },
            };
            let _ = tx_req.send(resp);
        });
    }
    drop(resp_tx);
    let _ = writer_task.await;
}

async fn dispatch_rpc(core: &Arc<DaemonCore>, method: &str, params: Value) -> Result<Value, String> {
    let get_str = |k: &str| -> Result<String, String> {
        params
            .get(k)
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
            .ok_or_else(|| format!("missing string param '{k}'"))
    };
    let get_bool = |k: &str| -> Result<bool, String> {
        params
            .get(k)
            .and_then(|v| v.as_bool())
            .ok_or_else(|| format!("missing bool param '{k}'"))
    };

    match method {
        "ping" => Ok(json!("pong")),
        "return_kvm_to_local" => {
            core.return_kvm_to_local();
            Ok(Value::Null)
        }
        "get_mesh_state" => serde_json::to_value(core.runtime.state_snapshot()).map_err(|e| format!("{e:#}")),
        "start_pairing" => serde_json::to_value(core.runtime.start_pairing()).map_err(|e| format!("{e:#}")),
        "join_peer" => {
            let addr = get_str("addr")?;
            let control_port = params
                .get("controlPort")
                .and_then(|v| v.as_u64())
                .ok_or("missing controlPort")? as u16;
            let pairing_code = get_str("pairingCode")?;
            let node = core
                .runtime
                .join_peer(addr, control_port, pairing_code)
                .await
                .map_err(|e| format!("{e:#}"))?;
            core.sync_controller_config();
            serde_json::to_value(node).map_err(|e| format!("{e:#}"))
        }
        "remove_peer" => {
            let node_id = get_str("nodeId")?;
            core.runtime.remove_peer(&node_id).map_err(|e| format!("{e:#}"))?;
            core.sync_controller_config();
            Ok(Value::Null)
        }
        "set_node_isolation" => {
            let node_id = get_str("nodeId")?;
            let isolated = get_bool("isolated")?;
            core.runtime
                .set_node_isolation(&node_id, isolated)
                .map_err(|e| format!("{e:#}"))?;
            Ok(Value::Null)
        }
        "update_topology" => {
            let topology: TopologyConfig = serde_json::from_value(
                params.get("topology").cloned().unwrap_or(Value::Null),
            )
            .map_err(|e| format!("{e:#}"))?;
            let saved = core
                .runtime
                .update_topology(topology)
                .map_err(|e| format!("{e:#}"))?;
            let _ = core.controller(|c| c.set_topology(saved.clone()));
            serde_json::to_value(saved).map_err(|e| format!("{e:#}"))
        }
        "focus_node" => {
            let node_id = get_str("nodeId")?;
            core.focus_node(&node_id)?;
            Ok(Value::Null)
        }
        "toggle_kvm_enabled" => {
            let enabled = get_bool("enabled")?;
            let applied = core.apply_kvm_enabled(enabled);
            core.push_native_state();
            Ok(json!(applied))
        }
        "trigger_panic_release" => {
            core.apply_panic_release();
            core.push_native_state();
            Ok(Value::Null)
        }
        "set_node_scroll_invert" => {
            let node_id = get_str("nodeId")?;
            let invert = get_bool("invert")?;
            core.runtime
                .set_node_scroll_invert(&node_id, invert)
                .map_err(|e| format!("{e:#}"))?;
            Ok(Value::Null)
        }
        "get_keymap_config" => {
            serde_json::to_value(core.runtime.get_keymap_config()).map_err(|e| format!("{e:#}"))
        }
        "save_keymap_config" => {
            let config: RemapMatrixConfig =
                serde_json::from_value(params.get("config").cloned().unwrap_or(Value::Null))
                    .map_err(|e| format!("{e:#}"))?;
            let saved = core
                .runtime
                .save_keymap_config(config)
                .map_err(|e| format!("{e:#}"))?;
            let _ = core.controller(|c| c.set_matrix_config(saved.clone()));
            serde_json::to_value(saved).map_err(|e| format!("{e:#}"))
        }
        "test_key_remap" => {
            let source_os: OsKind =
                serde_json::from_value(params.get("sourceOs").cloned().unwrap_or(Value::Null))
                    .map_err(|e| format!("{e:#}"))?;
            let target_os: OsKind =
                serde_json::from_value(params.get("targetOs").cloned().unwrap_or(Value::Null))
                    .map_err(|e| format!("{e:#}"))?;
            let target_node_id: Option<NodeId> = params
                .get("targetNodeId")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let foreground_app: Option<String> = params
                .get("foregroundApp")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let chord: KeyChord =
                serde_json::from_value(params.get("chord").cloned().unwrap_or(Value::Null))
                    .map_err(|e| format!("{e:#}"))?;
            let engine = RemapEngine::new(core.runtime.get_keymap_config());
            let res = engine.test_chord_for_node(
                source_os,
                target_os,
                target_node_id.as_deref(),
                chord.key,
                chord.mods,
                foreground_app.as_deref(),
            );
            serde_json::to_value(res).map_err(|e| format!("{e:#}"))
        }
        "set_clipboard_mode" => {
            let node_id = get_str("nodeId")?;
            let mode: ClipboardSyncMode =
                serde_json::from_value(params.get("mode").cloned().unwrap_or(Value::Null))
                    .map_err(|e| format!("{e:#}"))?;
            core.runtime
                .set_clipboard_mode(&node_id, mode)
                .map_err(|e| format!("{e:#}"))?;
            core.push_native_state();
            Ok(Value::Null)
        }
        "push_clipboard_item" => {
            let text = get_str("text")?;
            let item = core
                .runtime
                .push_clipboard_text(text)
                .map_err(|e| format!("{e:#}"))?;
            serde_json::to_value(item).map_err(|e| format!("{e:#}"))
        }
        "send_files" => {
            let target_nodes: Vec<NodeId> = serde_json::from_value(
                params.get("targetNodes").cloned().unwrap_or(Value::Null),
            )
            .map_err(|e| format!("{e:#}"))?;
            let file_paths: Vec<String> = serde_json::from_value(
                params.get("filePaths").cloned().unwrap_or(Value::Null),
            )
            .map_err(|e| format!("{e:#}"))?;
            let records = core
                .runtime
                .send_files(target_nodes, file_paths)
                .await
                .map_err(|e| format!("{e:#}"))?;
            serde_json::to_value(records).map_err(|e| format!("{e:#}"))
        }
        "pty_open" => {
            let node_id = get_str("nodeId")?;
            let title = params
                .get("title")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let cols = params.get("cols").and_then(|v| v.as_u64()).unwrap_or(80) as u16;
            let rows = params.get("rows").and_then(|v| v.as_u64()).unwrap_or(24) as u16;
            let info = core
                .runtime
                .pty_open(node_id, title, cols, rows)
                .await
                .map_err(|e| format!("{e:#}"))?;
            serde_json::to_value(info).map_err(|e| format!("{e:#}"))
        }
        "pty_write" => {
            let session_id = get_str("sessionId")?;
            let data_base64 = get_str("dataBase64")?;
            core.runtime
                .pty_write(session_id, data_base64)
                .map_err(|e| format!("{e:#}"))?;
            Ok(Value::Null)
        }
        "pty_resize" => {
            let session_id = get_str("sessionId")?;
            let cols = params.get("cols").and_then(|v| v.as_u64()).unwrap_or(80) as u16;
            let rows = params.get("rows").and_then(|v| v.as_u64()).unwrap_or(24) as u16;
            core.runtime
                .pty_resize(session_id, cols, rows)
                .map_err(|e| format!("{e:#}"))?;
            Ok(Value::Null)
        }
        "pty_close" => {
            let session_id = get_str("sessionId")?;
            core.runtime
                .pty_close(session_id)
                .map_err(|e| format!("{e:#}"))?;
            Ok(Value::Null)
        }
        "save_custom_task" => {
            let spec: CustomTaskSpec =
                serde_json::from_value(params.get("spec").cloned().unwrap_or(Value::Null))
                    .map_err(|e| format!("{e:#}"))?;
            let saved = core
                .runtime
                .save_custom_task(spec)
                .map_err(|e| format!("{e:#}"))?;
            serde_json::to_value(saved).map_err(|e| format!("{e:#}"))
        }
        "delete_custom_task" => {
            let task_id = get_str("taskId")?;
            core.runtime
                .delete_custom_task(task_id)
                .map_err(|e| format!("{e:#}"))?;
            Ok(Value::Null)
        }
        "run_custom_task" => {
            let task_id = get_str("taskId")?;
            let status = core
                .runtime
                .run_custom_task(task_id)
                .await
                .map_err(|e| format!("{e:#}"))?;
            serde_json::to_value(status).map_err(|e| format!("{e:#}"))
        }
        "stop_custom_task" => {
            let task_id = get_str("taskId")?;
            let status = core
                .runtime
                .stop_custom_task(task_id)
                .await
                .map_err(|e| format!("{e:#}"))?;
            serde_json::to_value(status).map_err(|e| format!("{e:#}"))
        }
        "get_audit_events" => {
            let node_id = params
                .get("nodeId")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let source: Option<AuditSource> = params
                .get("source")
                .filter(|v| !v.is_null())
                .cloned()
                .map(serde_json::from_value)
                .transpose()
                .map_err(|e| format!("{e:#}"))?;
            let limit = params
                .get("limit")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize);
            let events = core.runtime.get_audit_events(node_id, source, limit);
            serde_json::to_value(events).map_err(|e| format!("{e:#}"))
        }
        "clear_audit_events" => {
            core.runtime.clear_audit_events();
            Ok(Value::Null)
        }
        "toggle_node_sshd" => {
            let node_id = get_str("nodeId")?;
            let enable = get_bool("enable")?;
            core.runtime
                .toggle_node_sshd(node_id, enable)
                .await
                .map_err(|e| format!("{e:#}"))?;
            Ok(Value::Null)
        }
        "get_runtime_stats" => {
            serde_json::to_value(core.build_runtime_stats()).map_err(|e| format!("{e:#}"))
        }
        "set_close_to_lightweight" => {
            let enabled = get_bool("enabled")?;
            core.close_to_lightweight.store(enabled, Ordering::Relaxed);
            let _ = core.runtime.set_desktop_preferences(core.current_prefs());
            core.push_native_state();
            Ok(json!(enabled))
        }
        "set_autostart_enabled" => {
            let enabled = get_bool("enabled")?;
            let actual = set_autostart_enabled(enabled)?;
            core.autostart_enabled.store(actual, Ordering::Relaxed);
            core.push_native_state();
            Ok(json!(actual))
        }
        "set_mini_pinned" => {
            let pinned = get_bool("pinned")?;
            core.mini_pinned.store(pinned, Ordering::Relaxed);
            let _ = core.runtime.set_desktop_preferences(core.current_prefs());
            core.push_native_state();
            Ok(json!(pinned))
        }
        "set_desktop_preferences" => {
            let mut prefs = core.current_prefs();
            if let Some(v) = params.get("closeToLightweight").and_then(|v| v.as_bool()) {
                prefs.close_to_lightweight = v;
            }
            if let Some(v) = params.get("miniPinned").and_then(|v| v.as_bool()) {
                prefs.mini_pinned = v;
            }
            if let Some(v) = params.get("edgeCornerDeadzonePx").and_then(|v| v.as_i64()) {
                prefs.edge_corner_deadzone_px = (v as i32).clamp(0, 240);
            }
            if let Some(v) = params.get("showSwitchHud").and_then(|v| v.as_bool()) {
                prefs.show_switch_hud = v;
            }
            let saved = core
                .runtime
                .set_desktop_preferences(prefs)
                .map_err(|e| format!("{e:#}"))?;
            core.close_to_lightweight
                .store(saved.close_to_lightweight, Ordering::Relaxed);
            core.mini_pinned.store(saved.mini_pinned, Ordering::Relaxed);
            core.edge_corner_deadzone_px
                .store(saved.edge_corner_deadzone_px, Ordering::Relaxed);
            core.show_switch_hud
                .store(saved.show_switch_hud, Ordering::Relaxed);
            let _ = core.controller(|c| c.set_corner_deadzone_px(saved.edge_corner_deadzone_px));
            core.push_native_state();
            serde_json::to_value(core.build_runtime_stats()).map_err(|e| format!("{e:#}"))
        }
        "open_main_window" => {
            let view = params
                .get("view")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let node_id = params
                .get("nodeId")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let action = params
                .get("action")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            core.open_main_ui(view, node_id, action);
            Ok(Value::Null)
        }
        "enter_lightweight_mode" => {
            let show_mini = params
                .get("showMini")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            core.enter_lightweight_mode(show_mini);
            Ok(Value::Null)
        }
        "dismiss_mini_window" => {
            macos_bridge::hide_mini();
            Ok(Value::Null)
        }
        "reveal_path" => {
            let target = params
                .get("path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| core.runtime.receive_dir());
            let _ = std::fs::create_dir_all(core.runtime.receive_dir());
            reveal_path_macos(target)?;
            Ok(Value::Null)
        }
        "quit_app" => {
            let c = core.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(40)).await;
                c.shutdown_all(true);
            });
            Ok(Value::Null)
        }
        "prepare_relaunch" => {
            // Stop runtime and release IPC endpoint/ports without killing the UI caller,
            // so the UI caller can immediately call `app.restart()` to launch the updated binary.
            let c = core.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(30)).await;
                c.quitting.store(true, Ordering::SeqCst);
                ipc_proto::remove_endpoint_if_owned(std::process::id());
                c.runtime.shutdown();
                macos_bridge::stop_loop();
            });
            Ok(Value::Null)
        }
        other => Err(format!("unknown daemon RPC method: {other}")),
    }
}

// ---------------------------------------------------------------------------
// Native AppKit Action Dispatcher (Tray / Mini Panel -> Daemon)
// ---------------------------------------------------------------------------

async fn run_native_action_loop(
    mut rx: mpsc::UnboundedReceiver<String>,
    core: Arc<DaemonCore>,
) {
    while let Some(raw) = rx.recv().await {
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let action = val.get("action").and_then(|v| v.as_str()).unwrap_or("");
        match action {
            "mini_opened" => {
                core.mini_visible.store(true, Ordering::Relaxed);
                core.push_native_state();
            }
            "mini_closed" => {
                core.mini_visible.store(false, Ordering::Relaxed);
                release_process_memory();
            }
            "focus_node" => {
                if let Some(nid) = val.get("nodeId").and_then(|v| v.as_str()) {
                    if let Err(err) = core.focus_node(nid) {
                        macos_bridge::toast(&err, true);
                    } else {
                        core.push_native_state();
                    }
                }
            }
            "focus_slot" => {
                if let Some(slot) = val.get("slot").and_then(|v| v.as_u64()) {
                    let slot = slot as u8;
                    let snapshot = core.runtime.state_snapshot();
                    let target_id = snapshot
                        .topology
                        .hotkey_slots
                        .get(&slot)
                        .cloned()
                        .or_else(|| {
                            snapshot
                                .nodes
                                .get(slot.saturating_sub(1) as usize)
                                .map(|n| n.node_id.clone())
                        });
                    if let Some(nid) = target_id {
                        if snapshot
                            .nodes
                            .iter()
                            .any(|n| n.node_id == nid && n.status == PeerStatus::Online)
                        {
                            let _ = core.focus_node(&nid);
                            core.push_native_state();
                        }
                    }
                }
            }
            "toggle_kvm" => {
                let next = val
                    .get("enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or_else(|| !core.runtime.state_snapshot().kvm_enabled);
                core.apply_kvm_enabled(next);
                core.push_native_state();
            }
            "panic" => {
                core.apply_panic_release();
                core.push_native_state();
            }
            "set_clipboard_mode" => {
                if let Some(m) = val.get("mode").and_then(|v| v.as_str()) {
                    let mode = match m {
                        "send_only" => ClipboardSyncMode::SendOnly,
                        "paused" => ClipboardSyncMode::Paused,
                        _ => ClipboardSyncMode::Bidirectional,
                    };
                    let local_id = core.runtime.local_node_id();
                    let _ = core.runtime.set_clipboard_mode(&local_id, mode);
                    core.push_native_state();
                }
            }
            "send_files" => {
                let node_id = val
                    .get("nodeId")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let node_name = val
                    .get("nodeName")
                    .and_then(|v| v.as_str())
                    .unwrap_or("目标设备")
                    .to_string();
                let paths: Vec<String> = val
                    .get("paths")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(ToString::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                if !node_id.is_empty() && !paths.is_empty() {
                    let count = paths.len();
                    let rt = core.runtime.clone();
                    tokio::spawn(async move {
                        match rt.send_files(vec![node_id], paths).await {
                            Ok(_) => macos_bridge::toast(
                                &format!("已开始向 {node_name} 发送 {count} 个文件"),
                                false,
                            ),
                            Err(e) => macos_bridge::toast(&format!("发送失败：{e}"), true),
                        }
                    });
                }
            }
            "set_pref" => {
                let mut prefs = core.current_prefs();
                if let Some(v) = val.get("showSwitchHud").and_then(|v| v.as_bool()) {
                    prefs.show_switch_hud = v;
                }
                if let Some(v) = val.get("closeToLightweight").and_then(|v| v.as_bool()) {
                    prefs.close_to_lightweight = v;
                }
                if let Some(v) = val.get("miniPinned").and_then(|v| v.as_bool()) {
                    prefs.mini_pinned = v;
                }
                if let Ok(saved) = core.runtime.set_desktop_preferences(prefs) {
                    core.show_switch_hud
                        .store(saved.show_switch_hud, Ordering::Relaxed);
                    core.close_to_lightweight
                        .store(saved.close_to_lightweight, Ordering::Relaxed);
                    core.mini_pinned.store(saved.mini_pinned, Ordering::Relaxed);
                    core.push_native_state();
                }
            }
            "set_autostart" => {
                if let Some(en) = val.get("enabled").and_then(|v| v.as_bool()) {
                    match set_autostart_enabled(en) {
                        Ok(saved) => {
                            core.autostart_enabled.store(saved, Ordering::Relaxed);
                            macos_bridge::toast(
                                if saved {
                                    "已开启开机静默自启（后台轻量）"
                                } else {
                                    "已关闭开机自启"
                                },
                                false,
                            );
                            core.push_native_state();
                        }
                        Err(e) => macos_bridge::toast(&format!("设置自启失败：{e}"), true),
                    }
                }
            }
            "reveal_receive_dir" => {
                let dir = core.runtime.receive_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = reveal_path_macos(dir);
            }
            "open_main" => {
                let view = val
                    .get("view")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string);
                let node_id = val
                    .get("nodeId")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string);
                let open_action = val
                    .get("openAction")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string);
                core.open_main_ui(view, node_id, open_action);
            }
            "quit" => {
                core.shutdown_all(true);
                break;
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Background loops (Runtime forwarder, KVM input pump, Env watcher)
// ---------------------------------------------------------------------------

fn spawn_daemon_loops(core: Arc<DaemonCore>) {
    // 1. Runtime event forwarder (updates controller, native UI, HUD, and connected UI child)
    let core_ev = core.clone();
    let mut rx = core.runtime.subscribe();
    tokio::spawn(async move {
        let mut last_native_telemetry = Instant::now() - Duration::from_secs(10);
        loop {
            match rx.recv().await {
                Ok(event) => match event {
                    MeshRuntimeEvent::State(snapshot) => {
                        let _ = core_ev.controller(|c| {
                            c.set_nodes(snapshot.nodes.clone());
                            c.set_topology(snapshot.topology.clone());
                        });
                        core_ev.emit_push(
                            "mesh:state",
                            serde_json::to_value(&snapshot).unwrap_or(Value::Null),
                        );
                        core_ev.push_native_state();
                    }
                    MeshRuntimeEvent::Telemetry(telemetry) => {
                        core_ev.emit_push(
                            "mesh:telemetry",
                            serde_json::to_value(&telemetry).unwrap_or(Value::Null),
                        );
                        if core_ev.mini_visible.load(Ordering::Relaxed)
                            && last_native_telemetry.elapsed() >= Duration::from_secs(3)
                        {
                            last_native_telemetry = Instant::now();
                            core_ev.push_native_state();
                        }
                    }
                    MeshRuntimeEvent::Clipboard(item) => {
                        core_ev.emit_push(
                            "mesh:clipboard",
                            serde_json::to_value(&item).unwrap_or(Value::Null),
                        );
                        core_ev.push_native_state();
                    }
                    MeshRuntimeEvent::Transfer(record) => {
                        core_ev.emit_push(
                            "mesh:transfer",
                            serde_json::to_value(&record).unwrap_or(Value::Null),
                        );
                    }
                    MeshRuntimeEvent::PtyOutput {
                        session_id,
                        data_base64,
                    } => {
                        core_ev.emit_push(
                            "mesh:pty-output",
                            json!({ "session_id": session_id, "data_base64": data_base64 }),
                        );
                    }
                    MeshRuntimeEvent::PtyExit {
                        session_id,
                        exit_code,
                    } => {
                        core_ev.emit_push(
                            "mesh:pty-exit",
                            json!({ "session_id": session_id, "exit_code": exit_code }),
                        );
                    }
                    MeshRuntimeEvent::Audit(audit) => {
                        core_ev.emit_push(
                            "mesh:audit",
                            serde_json::to_value(&audit).unwrap_or(Value::Null),
                        );
                    }
                    MeshRuntimeEvent::Focus {
                        focused_node_id,
                        kvm_enabled,
                    } => {
                        if focused_node_id == core_ev.runtime.local_node_id() {
                            let _ = core_ev.controller(|c| {
                                if c.is_remote_focused() {
                                    c.focus_node(&focused_node_id);
                                }
                            });
                        }
                        let should_hud = {
                            let mut prev = core_ev
                                .last_hud_state
                                .lock()
                                .unwrap_or_else(|poison| poison.into_inner());
                            let changed = prev
                                .as_ref()
                                .map(|(id, en)| id != &focused_node_id || *en != kvm_enabled)
                                .unwrap_or(false);
                            *prev = Some((focused_node_id.clone(), kvm_enabled));
                            changed
                        };
                        core_ev.emit_push(
                            "mesh:focus",
                            json!({
                                "focused_node_id": focused_node_id,
                                "kvm_enabled": kvm_enabled
                            }),
                        );
                        core_ev.push_native_state();
                        if should_hud {
                            core_ev.show_focus_hud(&focused_node_id, kvm_enabled);
                        }
                    }
                    MeshRuntimeEvent::RemoteInput(datagram) => {
                        if let Ok(guard) = core_ev.controller.lock() {
                            if let Some(c) = guard.as_ref() {
                                let _ = c.handle_remote_input(&datagram);
                            }
                        }
                    }
                },
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    debug!(skipped, "daemon forwarder lagged");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    // 2. KVM capture/edge-crossing loop (identical proven 4ms/16ms/100ms pump)
    let core_kvm = core.clone();
    tokio::spawn(async move {
        loop {
            if core_kvm.quitting.load(Ordering::Relaxed) {
                break;
            }
            let runtime = core_kvm.runtime.clone();
            let local_node_id = runtime.local_node_id();
            let (events, old_focus, new_focus, kvm_active, still_remote) = {
                let mut guard = core_kvm
                    .controller
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                match guard.as_mut() {
                    Some(controller) => {
                        let kvm_active = controller.kvm_enabled();
                        let old_focus = controller.router().focused_node_id().to_string();
                        let mut events = controller.take_outbound_routed();
                        events.extend(controller.poll_routed());
                        let new_focus = controller.router().focused_node_id().to_string();
                        let still_remote = controller.is_remote_focused();
                        (events, old_focus, new_focus, kvm_active, still_remote)
                    }
                    None => (Vec::new(), String::new(), String::new(), false, false),
                }
            };

            let has_release_all = events
                .iter()
                .any(|item| matches!(item.event, InputEvent::ReleaseAll));
            let has_leave_focus = events
                .iter()
                .any(|item| matches!(item.event, InputEvent::LeaveFocus));
            let panic = has_release_all
                && !has_leave_focus
                && !new_focus.is_empty()
                && new_focus == local_node_id;

            let events = crate::coalesce_outbound_inputs(events);
            let mut active_send_failed = false;
            for item in events {
                if item.target_node_id.is_empty() || item.target_node_id == local_node_id {
                    continue;
                }
                if let Err(error) = runtime
                    .send_input_datagram(&item.target_node_id, item.event)
                    .await
                {
                    warn!(target = %item.target_node_id, %error, "KVM input forwarding failed");
                    if item.target_node_id == new_focus && new_focus != local_node_id {
                        active_send_failed = true;
                        break;
                    }
                }
            }

            if active_send_failed {
                let _ = core_kvm.focus_node(&local_node_id);
            } else if !new_focus.is_empty() && new_focus != old_focus {
                if let Err(error) = runtime.focus_node(&new_focus) {
                    warn!(focus = %new_focus, %error, "sync KVM focus failed; reverting to local");
                    if new_focus != local_node_id {
                        let _ = core_kvm.focus_node(&local_node_id);
                    }
                }
            }
            if panic {
                let _ = core_kvm.controller(|c| c.set_kvm_enabled(false));
                runtime.trigger_panic_release();
            }

            let delay = if kvm_active && still_remote {
                Duration::from_millis(4)
            } else if kvm_active {
                Duration::from_millis(16)
            } else {
                Duration::from_millis(100)
            };
            tokio::time::sleep(delay).await;
        }
    });

    // 3. Environment watcher (display hotplug + Accessibility grant auto-start + child reaper)
    let core_env = core.clone();
    tokio::spawn(async move {
        let mut last_displays = platform::detect_displays();
        let mut last_accessibility = platform::has_accessibility_permission();
        let mut reclaim_ticks: u32 = 0;
        loop {
            tokio::time::sleep(Duration::from_secs(4)).await;
            if core_env.quitting.load(Ordering::Relaxed) {
                break;
            }
            reclaim_ticks = reclaim_ticks.wrapping_add(1);
            if reclaim_ticks % 7 == 0 && core_env.runtime.is_lightweight_mode() {
                release_process_memory();
            }
            // Reap exited UI subprocess cleanly so no zombie lingers.
            if let Ok(mut guard) = core_env.ui_child.lock() {
                if let Some(child) = guard.as_mut() {
                    if let Ok(Some(_)) = child.try_wait() {
                        *guard = None;
                    }
                }
            }

            let cur_displays = platform::detect_displays();
            let cur_accessibility = platform::has_accessibility_permission();
            if cur_displays != last_displays || cur_accessibility != last_accessibility {
                let gained_acc = !last_accessibility && cur_accessibility;
                last_displays = cur_displays.clone();
                last_accessibility = cur_accessibility;
                core_env.runtime.update_local_displays(
                    cur_displays,
                    platform::is_elevated(),
                    cur_accessibility,
                );

                if gained_acc {
                    let snapshot = core_env.runtime.state_snapshot();
                    let deadzone = core_env.edge_corner_deadzone_px.load(Ordering::Relaxed);
                    let mut guard = core_env
                        .controller
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    if guard.is_none() {
                        if let Ok(mut c) = KvmController::new_with_matrix(
                            snapshot.local_node_id,
                            snapshot.nodes,
                            snapshot.topology,
                            core_env.runtime.get_keymap_config(),
                        ) {
                            c.set_corner_deadzone_px(deadzone);
                            *guard = Some(c);
                        }
                    }
                    if let Some(controller) = guard.as_mut() {
                        if !controller.is_started() && controller.start().is_ok() {
                            info!("KVM controller auto-started after Accessibility grant");
                        }
                    }
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------
// macOS Pure-Rust Daemon Entry Point
// ---------------------------------------------------------------------------

pub fn run_macos_daemon(start_lightweight: bool) {
    // 1. Initialize native AppKit Tray, Liquid Glass HUD & Liquid Glass Mini on main thread.
    let (action_tx, action_rx) = mpsc::unbounded_channel::<String>();
    macos_bridge::init(action_tx);

    // 2. Start lean Tokio runtime (2 worker threads instead of N-core default -> lower RAM).
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(2 * 1024 * 1024)
        .enable_all()
        .build()
        .expect("build lean daemon tokio runtime");

    let displays = platform::detect_displays();
    let elevated = platform::is_elevated();
    let accessibility = platform::has_accessibility_permission();

    let (core, listener) = rt.block_on(async {
        let mut start_opts = MeshStartOptions::default();
        if let Ok(dir) = std::env::var("MESHDESK_DATA_DIR") {
            let trimmed = dir.trim();
            if !trimmed.is_empty() {
                start_opts.data_dir = Some(PathBuf::from(trimmed));
            }
        }
        if std::env::var("MESHDESK_EPHEMERAL_PORTS").as_deref() == Ok("1") {
            start_opts.control_port = Some(0);
            start_opts.input_port = Some(0);
            start_opts.disable_mdns = true;
            start_opts.disable_clipboard = true;
        }
        let runtime = MeshRuntime::start(start_opts)
            .await
            .expect("start MeshDesk runtime");
        runtime.set_local_role(NodeRole::Desktop);
        runtime.update_local_displays(displays, elevated, accessibility);

        let prefs = runtime.desktop_preferences();
        let snapshot = runtime.state_snapshot();
        let keymap = runtime.get_keymap_config();
        let mut controller = KvmController::new_with_matrix(
            snapshot.local_node_id.clone(),
            snapshot.nodes.clone(),
            snapshot.topology.clone(),
            keymap,
        )
        .ok();
        let disable_input = std::env::var("MESHDESK_DISABLE_INPUT").as_deref() == Ok("1");
        if let Some(ref mut c) = controller {
            c.set_corner_deadzone_px(prefs.edge_corner_deadzone_px);
            if accessibility && !disable_input {
                if let Err(error) = c.start() {
                    warn!(%error, "KVM input capture failed to start");
                }
            }
        }

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind daemon local IPC");
        let port = listener.local_addr().expect("ipc local_addr").port();
        let token = ipc_proto::generate_token();

        let endpoint = DaemonEndpoint {
            pid: std::process::id(),
            port,
            token: token.clone(),
            version: APP_VERSION.to_string(),
        };
        if let Err(error) = ipc_proto::write_endpoint(&endpoint) {
            error!(%error, "failed to write daemon-ipc.json");
        }

        let (push_tx, _) = broadcast::channel(256);
        let core = Arc::new(DaemonCore {
            runtime: runtime.clone(),
            controller: Mutex::new(controller),
            quitting: AtomicBool::new(false),
            close_to_lightweight: AtomicBool::new(prefs.close_to_lightweight),
            mini_pinned: AtomicBool::new(prefs.mini_pinned),
            mini_visible: AtomicBool::new(false),
            autostart_enabled: AtomicBool::new(is_autostart_enabled()),
            edge_corner_deadzone_px: AtomicI32::new(prefs.edge_corner_deadzone_px),
            show_switch_hud: AtomicBool::new(prefs.show_switch_hud),
            last_hud_state: Mutex::new(Some((
                snapshot.focused_node_id.clone(),
                snapshot.kvm_enabled,
            ))),
            last_explicit_focus_at: Mutex::new(None),
            ui_child: Mutex::new(None),
            ui_subscribers: AtomicUsize::new(0),
            push_tx,
            ipc_token: token,
        });
        (core, listener)
    });

    core.runtime.set_lightweight_mode(start_lightweight);
    core.push_native_state();

    // 3. Spawn background IPC server, native action dispatcher, and KVM/runtime loops.
    rt.spawn(run_ipc_server(listener, core.clone()));
    rt.spawn(run_native_action_loop(action_rx, core.clone()));
    {
        let _guard = rt.enter();
        spawn_daemon_loops(core.clone());
    }

    if !start_lightweight {
        core.open_main_ui(None, None, None);
    } else {
        release_process_memory();
    }

    info!(
        pid = std::process::id(),
        start_lightweight,
        "MeshDesk pure-Rust macOS daemon running (zero WebView)"
    );

    // 4. Run native AppKit main loop until quit.
    macos_bridge::run_loop();

    core.shutdown_all(false);
    rt.shutdown_timeout(Duration::from_millis(400));
}
