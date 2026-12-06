//! On-demand Tauri UI subprocess (`--ui-window`) for macOS.
//!
//! Connects to the already-running pure-Rust MeshDesk Daemon via Localhost NDJSON
//! IPC, proxies all Tauri commands to the Daemon, forwards live Daemon events to
//! the React frontend, and exits cleanly (`std::process::exit(0)`) when closed
//! so macOS immediately reclaims 100% of WebView / WebKit memory.

#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use meshdesk_input::platform;
use meshdesk_proto::{
    AuditSource, ClipboardSyncMode, CustomTaskSpec, KeyChord, NodeId, OsKind, RemapMatrixConfig,
    TopologyConfig,
};
use serde_json::{json, Value};
use tauri::{
    AppHandle, Emitter, Manager, RunEvent, State, TitleBarStyle, WebviewUrl, WebviewWindowBuilder,
    WindowEvent,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};
use tracing::{debug, error, info};

use crate::ipc_proto::{
    self, ClientHandshake, DaemonEndpoint, DaemonPushEvent, RpcRequest, RpcResponse,
};

type PendingMap = Arc<StdMutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

/// Full-duplex multiplexed IPC client so long-running RPCs (`join_peer`,
/// `send_files`, `run_custom_task`) never head-of-line block interactive RPCs
/// (`pty_write`, `focus_node`, `trigger_panic_release`).
struct RpcClient {
    endpoint: DaemonEndpoint,
    next_id: AtomicU64,
    pending: PendingMap,
    writer_tx: AsyncMutex<Option<mpsc::UnboundedSender<String>>>,
}

impl RpcClient {
    fn new(endpoint: DaemonEndpoint) -> Self {
        Self {
            endpoint,
            next_id: AtomicU64::new(1),
            pending: Arc::new(StdMutex::new(HashMap::new())),
            writer_tx: AsyncMutex::new(None),
        }
    }

    async fn ensure_writer(&self) -> Result<mpsc::UnboundedSender<String>, String> {
        let mut guard = self.writer_tx.lock().await;
        if let Some(tx) = guard.as_ref() {
            if !tx.is_closed() {
                return Ok(tx.clone());
            }
        }
        let stream = TcpStream::connect(("127.0.0.1", self.endpoint.port))
            .await
            .map_err(|e| format!("connect daemon IPC failed: {e}"))?;
        let _ = stream.set_nodelay(true);
        let (r, mut w) = stream.into_split();
        let hs = ClientHandshake {
            auth: self.endpoint.token.clone(),
            role: "rpc".to_string(),
        };
        let mut line = serde_json::to_string(&hs).map_err(|e| e.to_string())?;
        line.push('\n');
        w.write_all(line.as_bytes())
            .await
            .map_err(|e| format!("send IPC handshake failed: {e}"))?;

        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(out) = rx.recv().await {
                if w.write_all(out.as_bytes()).await.is_err() {
                    break;
                }
            }
        });

        let pending_reader = self.pending.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(r);
            let mut resp_line = String::new();
            loop {
                resp_line.clear();
                match reader.read_line(&mut resp_line).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let Ok(resp) = serde_json::from_str::<RpcResponse>(resp_line.trim()) else {
                            continue;
                        };
                        let waiter = pending_reader
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .remove(&resp.id);
                        if let Some(tx) = waiter {
                            let res = if resp.ok {
                                Ok(resp.result.unwrap_or(Value::Null))
                            } else {
                                Err(resp
                                    .error
                                    .unwrap_or_else(|| "daemon RPC error".to_string()))
                            };
                            let _ = tx.send(res);
                        }
                    }
                }
            }
            // Fail any in-flight waiters cleanly if the IPC connection drops.
            let drained: Vec<_> = pending_reader
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .drain()
                .collect();
            for (_, waiter) in drained {
                let _ = waiter.send(Err("daemon IPC connection closed".to_string()));
            }
        });

        *guard = Some(tx.clone());
        Ok(tx)
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = RpcRequest {
            id,
            method: method.to_string(),
            params,
        };
        let mut req_line = serde_json::to_string(&req).map_err(|e| e.to_string())?;
        req_line.push('\n');

        for attempt in 0..2 {
            let tx = self.ensure_writer().await?;
            let (resp_tx, resp_rx) = oneshot::channel();
            self.pending
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(id, resp_tx);
            if tx.send(req_line.clone()).is_err() {
                self.pending
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&id);
                *self.writer_tx.lock().await = None;
                if attempt == 0 {
                    continue;
                }
                return Err("daemon IPC write failed".to_string());
            }
            match resp_rx.await {
                Ok(Ok(val)) => return Ok(val),
                Ok(Err(err)) if attempt == 0 && err == "daemon IPC connection closed" => {
                    *self.writer_tx.lock().await = None;
                    continue;
                }
                Ok(Err(err)) => return Err(err),
                Err(_) => {
                    *self.writer_tx.lock().await = None;
                    if attempt == 0 {
                        continue;
                    }
                    return Err("daemon IPC connection closed".to_string());
                }
            }
        }
        Err("daemon IPC unavailable".to_string())
    }
}

struct UiProxyState {
    rpc: Arc<RpcClient>,
    close_to_lightweight: AtomicBool,
}

// ---------------------------------------------------------------------------
// Thin Tauri Command Proxies (100% identical signatures to IPC_CONTRACT.md)
// ---------------------------------------------------------------------------

#[tauri::command(rename_all = "camelCase")]
async fn get_mesh_state(state: State<'_, UiProxyState>) -> Result<Value, String> {
    state.rpc.call("get_mesh_state", Value::Null).await
}

#[tauri::command(rename_all = "camelCase")]
async fn start_pairing(state: State<'_, UiProxyState>) -> Result<Value, String> {
    state.rpc.call("start_pairing", Value::Null).await
}

#[tauri::command(rename_all = "camelCase")]
async fn join_peer(
    state: State<'_, UiProxyState>,
    addr: String,
    control_port: u16,
    pairing_code: String,
) -> Result<Value, String> {
    state
        .rpc
        .call(
            "join_peer",
            json!({ "addr": addr, "controlPort": control_port, "pairingCode": pairing_code }),
        )
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn remove_peer(state: State<'_, UiProxyState>, node_id: NodeId) -> Result<(), String> {
    state
        .rpc
        .call("remove_peer", json!({ "nodeId": node_id }))
        .await?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn set_node_isolation(
    state: State<'_, UiProxyState>,
    node_id: NodeId,
    isolated: bool,
) -> Result<(), String> {
    state
        .rpc
        .call(
            "set_node_isolation",
            json!({ "nodeId": node_id, "isolated": isolated }),
        )
        .await?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn update_topology(
    state: State<'_, UiProxyState>,
    topology: TopologyConfig,
) -> Result<Value, String> {
    state
        .rpc
        .call("update_topology", json!({ "topology": topology }))
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn focus_node(state: State<'_, UiProxyState>, node_id: NodeId) -> Result<(), String> {
    state
        .rpc
        .call("focus_node", json!({ "nodeId": node_id }))
        .await?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn toggle_kvm_enabled(
    state: State<'_, UiProxyState>,
    enabled: bool,
) -> Result<Value, String> {
    state
        .rpc
        .call("toggle_kvm_enabled", json!({ "enabled": enabled }))
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn trigger_panic_release(state: State<'_, UiProxyState>) -> Result<(), String> {
    state
        .rpc
        .call("trigger_panic_release", Value::Null)
        .await?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn set_node_scroll_invert(
    state: State<'_, UiProxyState>,
    node_id: NodeId,
    invert: bool,
) -> Result<(), String> {
    state
        .rpc
        .call(
            "set_node_scroll_invert",
            json!({ "nodeId": node_id, "invert": invert }),
        )
        .await?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn get_keymap_config(state: State<'_, UiProxyState>) -> Result<Value, String> {
    state.rpc.call("get_keymap_config", Value::Null).await
}

#[tauri::command(rename_all = "camelCase")]
async fn save_keymap_config(
    state: State<'_, UiProxyState>,
    config: RemapMatrixConfig,
) -> Result<Value, String> {
    state
        .rpc
        .call("save_keymap_config", json!({ "config": config }))
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn test_key_remap(
    state: State<'_, UiProxyState>,
    source_os: OsKind,
    target_os: OsKind,
    target_node_id: Option<NodeId>,
    foreground_app: Option<String>,
    chord: KeyChord,
) -> Result<Value, String> {
    state
        .rpc
        .call(
            "test_key_remap",
            json!({
                "sourceOs": source_os,
                "targetOs": target_os,
                "targetNodeId": target_node_id,
                "foregroundApp": foreground_app,
                "chord": chord
            }),
        )
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn set_clipboard_mode(
    state: State<'_, UiProxyState>,
    node_id: NodeId,
    mode: ClipboardSyncMode,
) -> Result<(), String> {
    state
        .rpc
        .call("set_clipboard_mode", json!({ "nodeId": node_id, "mode": mode }))
        .await?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn push_clipboard_item(
    state: State<'_, UiProxyState>,
    text: String,
) -> Result<Value, String> {
    state
        .rpc
        .call("push_clipboard_item", json!({ "text": text }))
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn send_files(
    state: State<'_, UiProxyState>,
    target_nodes: Vec<NodeId>,
    file_paths: Vec<String>,
) -> Result<Value, String> {
    state
        .rpc
        .call(
            "send_files",
            json!({ "targetNodes": target_nodes, "filePaths": file_paths }),
        )
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn pty_open(
    state: State<'_, UiProxyState>,
    node_id: NodeId,
    title: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<Value, String> {
    state
        .rpc
        .call(
            "pty_open",
            json!({ "nodeId": node_id, "title": title, "cols": cols, "rows": rows }),
        )
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn pty_write(
    state: State<'_, UiProxyState>,
    session_id: String,
    data_base64: String,
) -> Result<(), String> {
    state
        .rpc
        .call(
            "pty_write",
            json!({ "sessionId": session_id, "dataBase64": data_base64 }),
        )
        .await?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn pty_resize(
    state: State<'_, UiProxyState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    state
        .rpc
        .call(
            "pty_resize",
            json!({ "sessionId": session_id, "cols": cols, "rows": rows }),
        )
        .await?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn pty_close(state: State<'_, UiProxyState>, session_id: String) -> Result<(), String> {
    state
        .rpc
        .call("pty_close", json!({ "sessionId": session_id }))
        .await?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn save_custom_task(
    state: State<'_, UiProxyState>,
    spec: CustomTaskSpec,
) -> Result<Value, String> {
    state
        .rpc
        .call("save_custom_task", json!({ "spec": spec }))
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn delete_custom_task(state: State<'_, UiProxyState>, task_id: String) -> Result<(), String> {
    state
        .rpc
        .call("delete_custom_task", json!({ "taskId": task_id }))
        .await?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn run_custom_task(state: State<'_, UiProxyState>, task_id: String) -> Result<Value, String> {
    state
        .rpc
        .call("run_custom_task", json!({ "taskId": task_id }))
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn stop_custom_task(
    state: State<'_, UiProxyState>,
    task_id: String,
) -> Result<Value, String> {
    state
        .rpc
        .call("stop_custom_task", json!({ "taskId": task_id }))
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn get_audit_events(
    state: State<'_, UiProxyState>,
    node_id: Option<NodeId>,
    source: Option<AuditSource>,
    limit: Option<usize>,
) -> Result<Value, String> {
    state
        .rpc
        .call(
            "get_audit_events",
            json!({ "nodeId": node_id, "source": source, "limit": limit }),
        )
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn clear_audit_events(state: State<'_, UiProxyState>) -> Result<(), String> {
    state.rpc.call("clear_audit_events", Value::Null).await?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn toggle_node_sshd(
    state: State<'_, UiProxyState>,
    node_id: NodeId,
    enable: bool,
) -> Result<(), String> {
    state
        .rpc
        .call(
            "toggle_node_sshd",
            json!({ "nodeId": node_id, "enable": enable }),
        )
        .await?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn enter_lightweight_mode(
    state: State<'_, UiProxyState>,
    show_mini: Option<bool>,
) -> Result<(), String> {
    let _ = state
        .rpc
        .call(
            "enter_lightweight_mode",
            json!({ "showMini": show_mini.unwrap_or(true) }),
        )
        .await;
    // Exit this UI subprocess immediately so macOS reclaims 100% of WebKit RAM.
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        std::process::exit(0);
    });
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn open_main_window(
    app: AppHandle,
    view: Option<String>,
    node_id: Option<String>,
    action: Option<String>,
) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
    if view.is_some() || node_id.is_some() || action.is_some() {
        let _ = app.emit(
            "mesh:navigate",
            json!({ "view": view, "nodeId": node_id, "action": action }),
        );
    }
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn dismiss_mini_window() -> Result<(), String> {
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn mini_ready() -> Result<(), String> {
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn hud_ready() -> Result<(), String> {
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn set_mini_pinned(state: State<'_, UiProxyState>, pinned: bool) -> Result<Value, String> {
    state
        .rpc
        .call("set_mini_pinned", json!({ "pinned": pinned }))
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn quit_app(state: State<'_, UiProxyState>) -> Result<(), String> {
    let _ = state.rpc.call("quit_app", Value::Null).await;
    std::process::exit(0);
}

#[tauri::command(rename_all = "camelCase")]
async fn relaunch_app(app: AppHandle, state: State<'_, UiProxyState>) -> Result<(), String> {
    let _ = state.rpc.call("prepare_relaunch", Value::Null).await;
    tokio::time::sleep(Duration::from_millis(280)).await;
    if let Ok(exe) = tauri::process::current_binary(&app.env()) {
        // When running inside a macOS .app bundle, relaunch via LaunchServices (`open -n`)
        // without `--ui-window` so the updated bundle starts cleanly as the new Daemon.
        let bundle_path = exe
            .parent()
            .and_then(|macos_dir| macos_dir.parent())
            .and_then(|contents_dir| contents_dir.parent())
            .filter(|bundle| {
                bundle
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map(|ext| ext.eq_ignore_ascii_case("app"))
                    .unwrap_or(false)
            });
        let spawned = if let Some(bundle) = bundle_path {
            std::process::Command::new("open")
                .arg("-n")
                .arg(bundle)
                .spawn()
        } else {
            std::process::Command::new(&exe).spawn()
        };
        if spawned.is_ok() {
            std::process::exit(0);
        }
    }
    app.restart();
}

#[tauri::command(rename_all = "camelCase")]
async fn get_runtime_stats(state: State<'_, UiProxyState>) -> Result<Value, String> {
    let res = state.rpc.call("get_runtime_stats", Value::Null).await?;
    if let Some(v) = res.get("closeToLightweight").and_then(|v| v.as_bool()) {
        state.close_to_lightweight.store(v, Ordering::Relaxed);
    }
    Ok(res)
}

#[tauri::command(rename_all = "camelCase")]
async fn set_close_to_lightweight(
    state: State<'_, UiProxyState>,
    enabled: bool,
) -> Result<Value, String> {
    state.close_to_lightweight.store(enabled, Ordering::Relaxed);
    state
        .rpc
        .call("set_close_to_lightweight", json!({ "enabled": enabled }))
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn set_autostart_enabled(
    state: State<'_, UiProxyState>,
    enabled: bool,
) -> Result<Value, String> {
    state
        .rpc
        .call("set_autostart_enabled", json!({ "enabled": enabled }))
        .await
}

#[tauri::command(rename_all = "camelCase")]
async fn set_desktop_preferences(
    state: State<'_, UiProxyState>,
    close_to_lightweight: Option<bool>,
    mini_pinned: Option<bool>,
    edge_corner_deadzone_px: Option<i32>,
    show_switch_hud: Option<bool>,
) -> Result<Value, String> {
    if let Some(v) = close_to_lightweight {
        state.close_to_lightweight.store(v, Ordering::Relaxed);
    }
    state
        .rpc
        .call(
            "set_desktop_preferences",
            json!({
                "closeToLightweight": close_to_lightweight,
                "miniPinned": mini_pinned,
                "edgeCornerDeadzonePx": edge_corner_deadzone_px,
                "showSwitchHud": show_switch_hud
            }),
        )
        .await
}

#[tauri::command(rename_all = "camelCase")]
fn open_accessibility_settings() -> Result<(), String> {
    if !platform::has_accessibility_permission() {
        let _ = std::process::Command::new("tccutil")
            .args(["reset", "Accessibility", "io.meshdesk.app"])
            .status();
        let _ = platform::request_accessibility_permission();
    }
    std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
fn relaunch_as_admin() -> Result<(), String> {
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn reveal_path(
    state: State<'_, UiProxyState>,
    path: Option<String>,
) -> Result<(), String> {
    state
        .rpc
        .call("reveal_path", json!({ "path": path }))
        .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Event Subscriber Loop (Daemon -> Tauri WebView)
// ---------------------------------------------------------------------------

fn spawn_event_subscriber(app: AppHandle, endpoint: DaemonEndpoint) {
    tauri::async_runtime::spawn(async move {
        loop {
            match TcpStream::connect(("127.0.0.1", endpoint.port)).await {
                Ok(stream) => {
                    let _ = stream.set_nodelay(true);
                    let (r, mut w) = stream.into_split();
                    let hs = ClientHandshake {
                        auth: endpoint.token.clone(),
                        role: "events".to_string(),
                    };
                    if let Ok(mut line) = serde_json::to_string(&hs) {
                        line.push('\n');
                        if w.write_all(line.as_bytes()).await.is_err() {
                            tokio::time::sleep(Duration::from_millis(300)).await;
                            continue;
                        }
                    }
                    let mut reader = BufReader::new(r);
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match reader.read_line(&mut line).await {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                let Ok(ev) =
                                    serde_json::from_str::<DaemonPushEvent>(line.trim())
                                else {
                                    continue;
                                };
                                match ev.event.as_str() {
                                    "daemon:shutdown" | "daemon:close-ui" => {
                                        info!(event = %ev.event, "exiting UI subprocess cleanly");
                                        std::process::exit(0);
                                    }
                                    "mesh:navigate" => {
                                        if let Some(w) = app.get_webview_window("main") {
                                            let _ = w.unminimize();
                                            let _ = w.show();
                                            let _ = w.set_focus();
                                        }
                                        let _ = app.emit("mesh:navigate", ev.payload);
                                    }
                                    other => {
                                        let _ = app.emit(other, ev.payload);
                                    }
                                }
                            }
                        }
                    }
                }
                Err(error) => {
                    debug!(%error, "daemon event stream unreachable; exiting UI subprocess");
                    std::process::exit(0);
                }
            }
            // If daemon closed the connection, check if it's still alive; if not, exit cleanly.
            if ipc_proto::send_oneshot_rpc(&endpoint, "ping", Value::Null).is_err() {
                std::process::exit(0);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    });
}

fn build_ui_initial_url() -> String {
    let args: Vec<String> = std::env::args().collect();
    let mut params = Vec::new();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--view" => {
                if let Some(v) = args.get(i + 1) {
                    params.push(format!("view={v}"));
                    i += 1;
                }
            }
            "--node" => {
                if let Some(n) = args.get(i + 1) {
                    params.push(format!("node={n}"));
                    i += 1;
                }
            }
            "--action" => {
                if let Some(a) = args.get(i + 1) {
                    params.push(format!("action={a}"));
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    if params.is_empty() {
        "index.html".to_string()
    } else {
        format!("index.html?{}", params.join("&"))
    }
}

pub fn run_ui_subprocess() {
    let Some(endpoint) = ipc_proto::read_endpoint() else {
        error!("cannot start --ui-window: daemon-ipc.json missing");
        return;
    };
    let initial_url = build_ui_initial_url();
    let rpc = Arc::new(RpcClient::new(endpoint.clone()));

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            app.manage(UiProxyState {
                rpc: rpc.clone(),
                close_to_lightweight: AtomicBool::new(true),
            });
            let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);

            let win = WebviewWindowBuilder::new(app, "main", WebviewUrl::App(initial_url.into()))
                .title("MeshDesk")
                .inner_size(1280.0, 820.0)
                .min_inner_size(960.0, 620.0)
                .resizable(true)
                .center()
                .title_bar_style(TitleBarStyle::Overlay)
                .hidden_title(true)
                .visible(true)
                .build()?;
            let _ = win.set_focus();

            spawn_event_subscriber(app.handle().clone(), endpoint.clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_mesh_state,
            start_pairing,
            join_peer,
            remove_peer,
            set_node_isolation,
            update_topology,
            focus_node,
            toggle_kvm_enabled,
            trigger_panic_release,
            set_node_scroll_invert,
            get_keymap_config,
            save_keymap_config,
            test_key_remap,
            set_clipboard_mode,
            push_clipboard_item,
            send_files,
            pty_open,
            pty_write,
            pty_resize,
            pty_close,
            save_custom_task,
            delete_custom_task,
            run_custom_task,
            stop_custom_task,
            get_audit_events,
            clear_audit_events,
            toggle_node_sshd,
            enter_lightweight_mode,
            open_main_window,
            dismiss_mini_window,
            mini_ready,
            hud_ready,
            set_mini_pinned,
            quit_app,
            relaunch_app,
            get_runtime_stats,
            set_close_to_lightweight,
            set_autostart_enabled,
            set_desktop_preferences,
            open_accessibility_settings,
            relaunch_as_admin,
            reveal_path,
        ])
        .build(crate::app_context())
        .expect("error while building MeshDesk UI subprocess");

    app.run(|app_handle, event| {
        if let RunEvent::WindowEvent {
            label,
            event: WindowEvent::CloseRequested { api, .. },
            ..
        } = event
        {
            if label == "main" {
                api.prevent_close();
                let close_light = app_handle
                    .try_state::<UiProxyState>()
                    .map(|st| st.close_to_lightweight.load(Ordering::Relaxed))
                    .unwrap_or(true);
                if let Some(ep) = ipc_proto::read_endpoint() {
                    if close_light {
                        let _ = ipc_proto::send_oneshot_rpc(
                            &ep,
                            "enter_lightweight_mode",
                            json!({ "showMini": false }),
                        );
                    } else {
                        let _ = ipc_proto::send_oneshot_rpc(&ep, "quit_app", Value::Null);
                    }
                }
                // Exit UI subprocess immediately -> OS reclaims 100% of WebView/WebKit memory.
                std::process::exit(0);
            }
        } else if let RunEvent::WindowEvent {
            label,
            event: WindowEvent::Focused(true),
            ..
        } = event
        {
            if label == "main" {
                std::thread::spawn(|| {
                    if let Some(ep) = ipc_proto::read_endpoint() {
                        let _ = ipc_proto::send_oneshot_rpc(
                            &ep,
                            "return_kvm_to_local",
                            Value::Null,
                        );
                    }
                });
            }
        } else if let RunEvent::ExitRequested { .. } = event {
            let close_light = app_handle
                .try_state::<UiProxyState>()
                .map(|st| st.close_to_lightweight.load(Ordering::Relaxed))
                .unwrap_or(true);
            if !close_light {
                if let Some(ep) = ipc_proto::read_endpoint() {
                    let _ = ipc_proto::send_oneshot_rpc(&ep, "quit_app", Value::Null);
                }
            }
            info!("UI subprocess exiting");
        }
    });
}
