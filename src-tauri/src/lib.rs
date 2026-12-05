//! MeshDesk Tauri v2 desktop shell.
//!
//! Owns the headless [`MeshRuntime`], the native [`KvmController`], the system
//! tray, and the complete IPC command/event surface described by
//! `IPC_CONTRACT.md`. Command argument names are explicitly camel-cased so the
//! Rust and `frontend/src/lib/ipc.ts` surfaces cannot drift.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use meshdesk_core::telemetry::current_process_rss_mb;
use meshdesk_core::{MeshRuntime, MeshRuntimeEvent, MeshStartOptions};
use meshdesk_input::{platform, KvmController, RemapEngine};
use meshdesk_proto::{
    AuditEvent, AuditSource, ClipboardItem, ClipboardSyncMode, CustomTaskSpec, CustomTaskStatus,
    FileTransferRecord, InputEvent, KeyChord, KeyRemapTestResult, MeshStateSnapshot,
    NodeId, NodeInfo, OsKind, PairingSessionInfo, PeerStatus, PtySessionInfo, RemapMatrixConfig,
    TopologyConfig,
};
use serde::Serialize;
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, RunEvent, State, WebviewWindowBuilder, WindowEvent,
};
use tokio::sync::broadcast::error::RecvError;
use tracing::{debug, error, info, warn};

/// Shared application state managed by Tauri.
pub struct DesktopState {
    runtime: Arc<MeshRuntime>,
    controller: Mutex<Option<KvmController>>,
    quitting: AtomicBool,
    close_to_lightweight: AtomicBool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeStats {
    process_rss_mb: f64,
    lightweight_mode: bool,
    close_to_lightweight: bool,
    connected_peers: usize,
}

impl DesktopState {
    fn controller<T>(&self, f: impl FnOnce(&mut KvmController) -> T) -> Result<T, String> {
        let mut guard = self
            .controller
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        match guard.as_mut() {
            Some(controller) => Ok(f(controller)),
            None => Err("KVM controller unavailable on this host".to_string()),
        }
    }
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new(
            "meshdesk=info,meshdesk_core=info,meshdesk_input=info,meshdesk_desktop=info",
        )
    });
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

/// Platform elevation check (Windows: Administrator, other OS: false).
fn is_process_elevated() -> bool {
    platform::is_elevated()
}

// ---------------------------------------------------------------------------
// Tauri commands (27) — keep names and argument keys identical to IPC_CONTRACT.md
// ---------------------------------------------------------------------------

#[tauri::command(rename_all = "camelCase")]
fn get_mesh_state(state: State<'_, DesktopState>) -> Result<MeshStateSnapshot, String> {
    Ok(state.runtime.state_snapshot())
}

#[tauri::command(rename_all = "camelCase")]
fn start_pairing(state: State<'_, DesktopState>) -> Result<PairingSessionInfo, String> {
    Ok(state.runtime.start_pairing())
}

#[tauri::command(rename_all = "camelCase")]
async fn join_peer(
    state: State<'_, DesktopState>,
    addr: String,
    control_port: u16,
    pairing_code: String,
) -> Result<NodeInfo, String> {
    let node = state
        .runtime
        .join_peer(addr, control_port, pairing_code)
        .await
        .map_err(err)?;
    sync_controller_config(&state);
    Ok(node)
}

#[tauri::command(rename_all = "camelCase")]
fn remove_peer(state: State<'_, DesktopState>, node_id: NodeId) -> Result<(), String> {
    state.runtime.remove_peer(&node_id).map_err(err)?;
    sync_controller_config(&state);
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
fn set_node_isolation(
    state: State<'_, DesktopState>,
    node_id: NodeId,
    isolated: bool,
) -> Result<(), String> {
    state
        .runtime
        .set_node_isolation(&node_id, isolated)
        .map_err(err)
}

#[tauri::command(rename_all = "camelCase")]
fn update_topology(
    state: State<'_, DesktopState>,
    topology: TopologyConfig,
) -> Result<TopologyConfig, String> {
    let saved = state.runtime.update_topology(topology).map_err(err)?;
    state
        .controller(|controller| controller.set_topology(saved.clone()))
        .ok();
    Ok(saved)
}

#[tauri::command(rename_all = "camelCase")]
fn focus_node(state: State<'_, DesktopState>, node_id: NodeId) -> Result<(), String> {
    let runtime = state.runtime.clone();
    let old_focus = runtime.state_snapshot().focused_node_id;
    let events = state
        .controller(|controller| {
            controller.focus_node(&node_id);
            controller.take_outbound()
        })
        .unwrap_or_default();
    runtime.focus_node(&node_id).map_err(err)?;
    dispatch_to_old_focus(&runtime, &old_focus, &node_id, events);
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
fn toggle_kvm_enabled(state: State<'_, DesktopState>, enabled: bool) -> Result<bool, String> {
    Ok(apply_kvm_enabled(&state, enabled))
}

#[tauri::command(rename_all = "camelCase")]
fn trigger_panic_release(state: State<'_, DesktopState>) -> Result<(), String> {
    apply_panic_release(&state);
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
fn set_node_scroll_invert(
    state: State<'_, DesktopState>,
    node_id: NodeId,
    invert: bool,
) -> Result<(), String> {
    state
        .runtime
        .set_node_scroll_invert(&node_id, invert)
        .map_err(err)
}

#[tauri::command(rename_all = "camelCase")]
fn get_keymap_config(state: State<'_, DesktopState>) -> Result<RemapMatrixConfig, String> {
    Ok(state.runtime.get_keymap_config())
}

#[tauri::command(rename_all = "camelCase")]
fn save_keymap_config(
    state: State<'_, DesktopState>,
    config: RemapMatrixConfig,
) -> Result<RemapMatrixConfig, String> {
    let saved = state.runtime.save_keymap_config(config).map_err(err)?;
    state
        .controller(|controller| controller.set_matrix_config(saved.clone()))
        .ok();
    Ok(saved)
}

#[tauri::command(rename_all = "camelCase")]
fn test_key_remap(
    state: State<'_, DesktopState>,
    source_os: OsKind,
    target_os: OsKind,
    target_node_id: Option<NodeId>,
    foreground_app: Option<String>,
    chord: KeyChord,
) -> Result<KeyRemapTestResult, String> {
    let engine = RemapEngine::new(state.runtime.get_keymap_config());
    Ok(engine.test_chord_for_node(
        source_os,
        target_os,
        target_node_id.as_deref(),
        chord.key,
        chord.mods,
        foreground_app.as_deref(),
    ))
}

#[tauri::command(rename_all = "camelCase")]
fn set_clipboard_mode(
    state: State<'_, DesktopState>,
    node_id: NodeId,
    mode: ClipboardSyncMode,
) -> Result<(), String> {
    state
        .runtime
        .set_clipboard_mode(&node_id, mode)
        .map_err(err)
}

#[tauri::command(rename_all = "camelCase")]
fn push_clipboard_item(
    state: State<'_, DesktopState>,
    text: String,
) -> Result<ClipboardItem, String> {
    state.runtime.push_clipboard_text(text).map_err(err)
}

#[tauri::command(rename_all = "camelCase")]
async fn send_files(
    state: State<'_, DesktopState>,
    target_nodes: Vec<NodeId>,
    file_paths: Vec<String>,
) -> Result<Vec<FileTransferRecord>, String> {
    state
        .runtime
        .send_files(target_nodes, file_paths)
        .await
        .map_err(err)
}

#[tauri::command(rename_all = "camelCase")]
async fn pty_open(
    state: State<'_, DesktopState>,
    node_id: NodeId,
    title: Option<String>,
    cols: u16,
    rows: u16,
) -> Result<PtySessionInfo, String> {
    state
        .runtime
        .pty_open(node_id, title, cols, rows)
        .await
        .map_err(err)
}

#[tauri::command(rename_all = "camelCase")]
fn pty_write(
    state: State<'_, DesktopState>,
    session_id: String,
    data_base64: String,
) -> Result<(), String> {
    state.runtime.pty_write(session_id, data_base64).map_err(err)
}

#[tauri::command(rename_all = "camelCase")]
fn pty_resize(
    state: State<'_, DesktopState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    state
        .runtime
        .pty_resize(session_id, cols, rows)
        .map_err(err)
}

#[tauri::command(rename_all = "camelCase")]
fn pty_close(state: State<'_, DesktopState>, session_id: String) -> Result<(), String> {
    state.runtime.pty_close(session_id).map_err(err)
}

#[tauri::command(rename_all = "camelCase")]
fn save_custom_task(
    state: State<'_, DesktopState>,
    spec: CustomTaskSpec,
) -> Result<CustomTaskSpec, String> {
    state.runtime.save_custom_task(spec).map_err(err)
}

#[tauri::command(rename_all = "camelCase")]
fn delete_custom_task(state: State<'_, DesktopState>, task_id: String) -> Result<(), String> {
    state.runtime.delete_custom_task(task_id).map_err(err)
}

#[tauri::command(rename_all = "camelCase")]
async fn run_custom_task(
    state: State<'_, DesktopState>,
    task_id: String,
) -> Result<CustomTaskStatus, String> {
    state.runtime.run_custom_task(task_id).await.map_err(err)
}

#[tauri::command(rename_all = "camelCase")]
async fn stop_custom_task(
    state: State<'_, DesktopState>,
    task_id: String,
) -> Result<CustomTaskStatus, String> {
    state.runtime.stop_custom_task(task_id).await.map_err(err)
}

#[tauri::command(rename_all = "camelCase")]
fn get_audit_events(
    state: State<'_, DesktopState>,
    node_id: Option<NodeId>,
    source: Option<AuditSource>,
    limit: Option<usize>,
) -> Result<Vec<AuditEvent>, String> {
    Ok(state.runtime.get_audit_events(node_id, source, limit))
}

#[tauri::command(rename_all = "camelCase")]
fn clear_audit_events(state: State<'_, DesktopState>) -> Result<(), String> {
    state.runtime.clear_audit_events();
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn toggle_node_sshd(
    state: State<'_, DesktopState>,
    node_id: NodeId,
    enable: bool,
) -> Result<(), String> {
    state
        .runtime
        .toggle_node_sshd(node_id, enable)
        .await
        .map_err(err)
}

#[tauri::command(rename_all = "camelCase")]
fn enter_lightweight_mode(app: AppHandle) -> Result<(), String> {
    enter_lightweight_mode_internal(&app);
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
fn get_runtime_stats(state: State<'_, DesktopState>) -> Result<RuntimeStats, String> {
    let snapshot = state.runtime.state_snapshot();
    let connected_peers = snapshot
        .nodes
        .iter()
        .filter(|node| !node.is_local && node.status == PeerStatus::Online)
        .count();
    Ok(RuntimeStats {
        process_rss_mb: current_process_rss_mb(),
        lightweight_mode: state.runtime.is_lightweight_mode(),
        close_to_lightweight: state.close_to_lightweight.load(Ordering::Relaxed),
        connected_peers,
    })
}

#[tauri::command(rename_all = "camelCase")]
fn set_close_to_lightweight(
    state: State<'_, DesktopState>,
    enabled: bool,
) -> Result<bool, String> {
    state
        .close_to_lightweight
        .store(enabled, Ordering::Relaxed);
    Ok(enabled)
}

// ---------------------------------------------------------------------------
// Runtime <-> controller wiring helpers
// ---------------------------------------------------------------------------

/// Push the latest node list/topology into the KVM router after peer changes.
fn sync_controller_config(state: &DesktopState) {
    let snapshot = state.runtime.state_snapshot();
    let _ = state.controller(|controller| {
        controller.set_nodes(snapshot.nodes.clone());
        controller.set_topology(snapshot.topology.clone());
    });
}

fn apply_kvm_enabled(state: &DesktopState, enabled: bool) -> bool {
    let runtime = state.runtime.clone();
    let old_focus = runtime.state_snapshot().focused_node_id;
    let events = state
        .controller(|controller| {
            controller.set_kvm_enabled(enabled);
            controller.take_outbound()
        })
        .unwrap_or_default();
    let applied = runtime.toggle_kvm_enabled(enabled);
    send_events_to_old_peer(&runtime, &old_focus, events);
    applied
}

fn apply_panic_release(state: &DesktopState) {
    let runtime = state.runtime.clone();
    let old_focus = runtime.state_snapshot().focused_node_id;
    let events = state
        .controller(|controller| {
            controller.set_kvm_enabled(false);
            controller.panic_release()
        })
        .unwrap_or_default();
    // Runtime-level panic broadcasts ReleaseAll to every online peer, emits
    // mesh:focus, records an audit event, and disables KVM.
    runtime.trigger_panic_release();
    send_events_to_old_peer(&runtime, &old_focus, events);
}

fn dispatch_to_old_focus(
    runtime: &Arc<MeshRuntime>,
    old_focus: &str,
    new_focus: &str,
    events: Vec<InputEvent>,
) {
    if old_focus != new_focus {
        send_events_to_old_peer(runtime, old_focus, events);
    }
}

fn send_events_to_old_peer(
    runtime: &Arc<MeshRuntime>,
    old_focus: &str,
    events: Vec<InputEvent>,
) {
    if events.is_empty() || old_focus.is_empty() || old_focus == runtime.local_node_id() {
        return;
    }
    let runtime = runtime.clone();
    let target = old_focus.to_string();
    tauri::async_runtime::spawn(async move {
        for event in events {
            if let Err(error) = runtime.send_input_datagram(&target, event).await {
                debug!(%target, %error, "drop release event for previous KVM focus");
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Runtime event forwarding
// ---------------------------------------------------------------------------

#[derive(Clone, Serialize)]
struct PtyOutputEvent {
    session_id: String,
    data_base64: String,
}

#[derive(Clone, Serialize)]
struct PtyExitEvent {
    session_id: String,
    exit_code: Option<i32>,
}

#[derive(Clone, Serialize)]
struct FocusEvent {
    focused_node_id: String,
    kvm_enabled: bool,
}

fn forward_runtime_event(app: &AppHandle, event: MeshRuntimeEvent) {
    match event {
        MeshRuntimeEvent::State(snapshot) => {
            if let Some(state) = app.try_state::<DesktopState>() {
                let _ = state.controller(|controller| {
                    controller.set_nodes(snapshot.nodes.clone());
                    controller.set_topology(snapshot.topology.clone());
                });
            }
            emit_or_warn(app, "mesh:state", snapshot);
        }
        MeshRuntimeEvent::Telemetry(telemetry) => {
            emit_or_warn(app, "mesh:telemetry", telemetry);
        }
        MeshRuntimeEvent::Clipboard(item) => emit_or_warn(app, "mesh:clipboard", item),
        MeshRuntimeEvent::Transfer(record) => emit_or_warn(app, "mesh:transfer", record),
        MeshRuntimeEvent::PtyOutput {
            session_id,
            data_base64,
        } => emit_or_warn(
            app,
            "mesh:pty-output",
            PtyOutputEvent {
                session_id,
                data_base64,
            },
        ),
        MeshRuntimeEvent::PtyExit {
            session_id,
            exit_code,
        } => emit_or_warn(
            app,
            "mesh:pty-exit",
            PtyExitEvent {
                session_id,
                exit_code,
            },
        ),
        MeshRuntimeEvent::Audit(event) => emit_or_warn(app, "mesh:audit", event),
        MeshRuntimeEvent::Focus {
            focused_node_id,
            kvm_enabled,
        } => emit_or_warn(
            app,
            "mesh:focus",
            FocusEvent {
                focused_node_id,
                kvm_enabled,
            },
        ),
        MeshRuntimeEvent::RemoteInput(datagram) => {
            if let Some(state) = app.try_state::<DesktopState>() {
                if let Some(controller) = state
                    .controller
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .as_ref()
                {
                    if let Err(error) = controller.handle_remote_input(&datagram) {
                        debug!(%error, "inject remote input failed");
                    }
                }
            }
        }
    }
}

fn emit_or_warn<T: Serialize + Clone>(app: &AppHandle, name: &str, payload: T) {
    if app.get_webview_window("main").is_none() {
        return;
    }
    if let Err(error) = app.emit(name, payload) {
        warn!(%error, event = name, "emit runtime event failed");
    }
}

fn spawn_runtime_forwarder(app: AppHandle, mut receiver: tokio::sync::broadcast::Receiver<MeshRuntimeEvent>) {
    tauri::async_runtime::spawn(async move {
        loop {
            match receiver.recv().await {
                Ok(event) => forward_runtime_event(&app, event),
                Err(RecvError::Lagged(skipped)) => {
                    warn!(skipped, "MeshDesk event stream lagged");
                }
                Err(RecvError::Closed) => break,
            }
        }
    });
}

fn spawn_kvm_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let Some(state) = app.try_state::<DesktopState>() else {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            };
            let runtime = state.runtime.clone();
            let local_node_id = runtime.local_node_id();
            let (events, old_focus, new_focus, kvm_active) = {
                let mut guard = state
                    .controller
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                match guard.as_mut() {
                    Some(controller) => {
                        let kvm_active = controller.kvm_enabled();
                        let old_focus = controller.router().focused_node_id().to_string();
                        let mut events = controller.take_outbound();
                        events.extend(controller.poll());
                        let new_focus = controller.router().focused_node_id().to_string();
                        (events, old_focus, new_focus, kvm_active)
                    }
                    None => (Vec::new(), String::new(), String::new(), false),
                }
            };
            // Drop the borrow of `state` before awaiting network sends.
            drop(state);

            let has_release_all = events
                .iter()
                .any(|event| matches!(event, InputEvent::ReleaseAll));
            let has_leave_focus = events
                .iter()
                .any(|event| matches!(event, InputEvent::LeaveFocus));
            // A normal edge exit emits ReleaseAll *and* LeaveFocus. The panic
            // hotkey (or an explicit ReleaseAll) releases everything, focuses
            // the local node, and has no LeaveFocus event.
            let panic = has_release_all
                && !has_leave_focus
                && !new_focus.is_empty()
                && new_focus == local_node_id;

            for event in events {
                let target = match &event {
                    InputEvent::ReleaseAll | InputEvent::LeaveFocus => old_focus.as_str(),
                    InputEvent::Key { down: false, .. } => old_focus.as_str(),
                    _ => new_focus.as_str(),
                };
                if target.is_empty() || target == local_node_id {
                    continue;
                }
                if let Err(error) = runtime.send_input_datagram(target, event).await {
                    debug!(target, %error, "KVM input forwarding failed");
                }
            }

            if !new_focus.is_empty() && new_focus != old_focus {
                if let Err(error) = runtime.focus_node(&new_focus) {
                    debug!(focus = %new_focus, %error, "sync KVM focus failed");
                }
            }
            if panic {
                if let Some(state) = app.try_state::<DesktopState>() {
                    let _ = state.controller(|controller| controller.set_kvm_enabled(false));
                }
                runtime.trigger_panic_release();
            }

            let delay = if kvm_active {
                Duration::from_millis(8)
            } else {
                Duration::from_millis(100)
            };
            tokio::time::sleep(delay).await;
        }
    });
}

// ---------------------------------------------------------------------------
// System tray & lightweight background mode
// ---------------------------------------------------------------------------

fn enter_lightweight_mode_internal(app: &AppHandle) {
    if let Some(state) = app.try_state::<DesktopState>() {
        state.runtime.set_lightweight_mode(true);
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.destroy();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    }
    if let Some(tray) = app.tray_by_id("meshdesk-tray") {
        let _ = tray.set_tooltip(Some("MeshDesk · 后台轻量模式 (低内存运行中)"));
    }
    info!("entered lightweight background mode (WebView released)");
}

fn show_main_window(app: &AppHandle) {
    if let Some(state) = app.try_state::<DesktopState>() {
        state.runtime.set_lightweight_mode(false);
    }
    #[cfg(target_os = "macos")]
    {
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    }
    if let Some(tray) = app.tray_by_id("meshdesk-tray") {
        let _ = tray.set_tooltip(Some("MeshDesk"));
    }

    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        return;
    }

    if let Some(win_cfg) = app.config().app.windows.first() {
        match WebviewWindowBuilder::from_config(app, win_cfg).and_then(|builder| builder.build()) {
            Ok(window) => {
                let _ = window.show();
                let _ = window.set_focus();
            }
            Err(error) => warn!(%error, "recreate main webview failed"),
        }
    }
}

fn handle_tray_menu(app: &AppHandle, id: &str) {
    match id {
        "show" => show_main_window(app),
        "lightweight" => enter_lightweight_mode_internal(app),
        "toggle-kvm" => {
            if let Some(state) = app.try_state::<DesktopState>() {
                let enabled = !state.runtime.state_snapshot().kvm_enabled;
                let _ = apply_kvm_enabled(&state, enabled);
            }
        }
        "panic" => {
            if let Some(state) = app.try_state::<DesktopState>() {
                apply_panic_release(&state);
            }
        }
        "check-update" => {
            show_main_window(app);
            let _ = app.emit("mesh:check-update", ());
        }
        "quit" => {
            if let Some(state) = app.try_state::<DesktopState>() {
                state.quitting.store(true, Ordering::Relaxed);
                state.runtime.shutdown();
            }
            app.exit(0);
        }
        _ => {}
    }
}

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "显示主界面", true, None::<&str>)?;
    let lightweight = MenuItem::with_id(
        app,
        "lightweight",
        "进入后台轻量模式 (释放界面内存)",
        true,
        None::<&str>,
    )?;
    let toggle_kvm = MenuItem::with_id(
        app,
        "toggle-kvm",
        "切换键鼠跨屏 (KVM)",
        true,
        None::<&str>,
    )?;
    let panic = MenuItem::with_id(
        app,
        "panic",
        "紧急释放控制 (Panic)",
        true,
        None::<&str>,
    )?;
    let check_update = MenuItem::with_id(
        app,
        "check-update",
        "检查应用更新",
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "quit", "彻底退出 MeshDesk", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[&show, &lightweight, &toggle_kvm, &panic, &check_update, &quit],
    )?;

    let mut builder = TrayIconBuilder::with_id("meshdesk-tray")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .tooltip("MeshDesk")
        .on_menu_event(|app, event| handle_tray_menu(app, event.id().as_ref()));

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    info!("system tray registered");
    Ok(())
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// Start the MeshDesk desktop application.
pub fn run() {
    init_tracing();

    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            let runtime = tauri::async_runtime::block_on(MeshRuntime::start(MeshStartOptions::default()))
                .map_err(|error| -> Box<dyn std::error::Error> {
                    error!("failed to start MeshDesk runtime: {error}");
                    error.into()
                })?;

            // Surface local hardware facts into the shared node snapshot.
            let displays = platform::detect_displays();
            let elevated = is_process_elevated();
            let accessibility = platform::has_accessibility_permission();
            runtime.update_local_displays(displays, elevated, accessibility);

            let snapshot = runtime.state_snapshot();
            let controller = match KvmController::new(
                snapshot.local_node_id.clone(),
                snapshot.nodes.clone(),
                snapshot.topology.clone(),
            ) {
                Ok(mut controller) => {
                    match controller.start() {
                        Ok(()) => info!(
                            node = %snapshot.local_node_id,
                            accessibility,
                            elevated,
                            "KVM controller started"
                        ),
                        Err(error) => warn!(
                            %error,
                            "KVM capture did not start; grant Accessibility permission and restart"
                        ),
                    }
                    Some(controller)
                }
                Err(error) => {
                    error!(%error, "KVM controller unavailable");
                    None
                }
            };

            app.manage(DesktopState {
                runtime: runtime.clone(),
                controller: Mutex::new(controller),
                quitting: AtomicBool::new(false),
                close_to_lightweight: AtomicBool::new(true),
            });
            spawn_runtime_forwarder(app.handle().clone(), runtime.subscribe());
            spawn_kvm_loop(app.handle().clone());
            build_tray(app)?;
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
            get_runtime_stats,
            set_close_to_lightweight,
        ])
        .build(tauri::generate_context!())
        .expect("error while building MeshDesk")
        .run(|app, event| match event {
            RunEvent::WindowEvent {
                label,
                event: WindowEvent::CloseRequested { api, .. },
                ..
            } if label == "main" => {
                let should_hide = app
                    .try_state::<DesktopState>()
                    .map(|state| {
                        !state.quitting.load(Ordering::Relaxed)
                            && state.close_to_lightweight.load(Ordering::Relaxed)
                    })
                    .unwrap_or(false);
                if should_hide {
                    api.prevent_close();
                    enter_lightweight_mode_internal(app);
                }
            }
            RunEvent::ExitRequested { api, .. } => {
                let quitting = app
                    .try_state::<DesktopState>()
                    .map(|state| state.quitting.load(Ordering::Relaxed))
                    .unwrap_or(true);
                if !quitting {
                    api.prevent_exit();
                }
            }
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { .. } => {
                show_main_window(app);
            }
            _ => {}
        });
}
