//! MeshDesk Tauri v2 desktop shell.
//!
//! Owns the headless [`MeshRuntime`], the native [`KvmController`], the system
//! tray, and the complete IPC command/event surface described by
//! `IPC_CONTRACT.md`. Command argument names are explicitly camel-cased so the
//! Rust and `frontend/src/lib/ipc.ts` surfaces cannot drift.

#![allow(dead_code)]

mod ipc_proto;
#[cfg(target_os = "macos")]
mod daemon;
#[cfg(target_os = "macos")]
mod macos_bridge;
#[cfg(target_os = "macos")]
mod ui_client;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use meshdesk_core::telemetry::{current_process_rss_mb, release_process_memory};
use meshdesk_core::{DesktopPreferences, MeshRuntime, MeshRuntimeEvent, MeshStartOptions};
use meshdesk_input::{platform, KvmController, OutboundInput, RemapEngine};
use meshdesk_proto::{
    AuditEvent, AuditSource, ClipboardItem, ClipboardSyncMode, CustomTaskSpec, CustomTaskStatus,
    FileTransferRecord, InputEvent, KeyChord, KeyRemapTestResult, MeshStateSnapshot, NodeId,
    NodeInfo, NodeRole, OsKind, PairingSessionInfo, PeerStatus, PtySessionInfo, RemapMatrixConfig,
    TopologyConfig,
};
use serde::Serialize;
use tauri::{
    image::Image,
    menu::{CheckMenuItem, IconMenuItem, IsMenuItem, Menu, PredefinedMenuItem, Submenu},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, LogicalPosition, Manager, Rect, RunEvent, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};
#[cfg(target_os = "macos")]
use tauri::{
    window::{Color, Effect, EffectState, EffectsBuilder},
    TitleBarStyle,
};
use tauri_plugin_autostart::ManagerExt;
use tokio::sync::broadcast::error::RecvError;
use tracing::{debug, error, info, warn};

const MINI_WIDTH: f64 = 356.0;
const MINI_HEIGHT: f64 = 520.0;
const HUD_WIDTH: f64 = 304.0;
const HUD_HEIGHT: f64 = 48.0;

/// Shared application state managed by Tauri.
pub struct DesktopState {
    runtime: Arc<MeshRuntime>,
    controller: Mutex<Option<KvmController>>,
    quitting: AtomicBool,
    close_to_lightweight: AtomicBool,
    mini_pinned: AtomicBool,
    edge_corner_deadzone_px: AtomicI32,
    show_switch_hud: AtomicBool,
    hud_seq: AtomicU64,
    last_tray_active: AtomicBool,
    last_tray_signature: Mutex<Option<TrayMenuSignature>>,
    last_hud_state: Mutex<Option<(String, bool)>>,
    last_explicit_focus_at: Mutex<Option<Instant>>,
    mini_opened_at: Mutex<Option<Instant>>,
    mini_closed_at: Mutex<Option<Instant>>,
    mini_visible: AtomicBool,
    mini_ready: AtomicBool,
    mini_pending_show: AtomicBool,
    hud_ready: AtomicBool,
    hud_pending_show: AtomicBool,
    mini_creating: AtomicBool,
    main_creating: AtomicBool,
    hud_creating: AtomicBool,
    mini_visibility_seq: AtomicU64,
    main_visibility_seq: AtomicU64,
    mini_anchor_pos: Mutex<Option<(f64, f64)>>,
    hud_anchor_pos: Mutex<Option<(f64, f64)>>,
    last_hud_payload: Mutex<Option<HudPayload>>,
}

#[derive(Copy, Clone)]
enum CreationFlag {
    Mini,
    Main,
    Hud,
}

struct CreationGuard {
    app: AppHandle,
    kind: CreationFlag,
}

impl Drop for CreationGuard {
    fn drop(&mut self) {
        if let Some(state) = self.app.try_state::<DesktopState>() {
            let flag = match self.kind {
                CreationFlag::Mini => &state.mini_creating,
                CreationFlag::Main => &state.main_creating,
                CreationFlag::Hud => &state.hud_creating,
            };
            flag.store(false, Ordering::SeqCst);
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeStats {
    process_rss_mb: f64,
    lightweight_mode: bool,
    close_to_lightweight: bool,
    mini_pinned: bool,
    autostart_enabled: bool,
    edge_corner_deadzone_px: i32,
    show_switch_hud: bool,
    receive_dir: String,
    connected_peers: usize,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct NavigatePayload {
    view: Option<String>,
    node_id: Option<String>,
    action: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct HudPayload {
    node_id: String,
    name: String,
    os: OsKind,
    slot: Option<u8>,
    is_local: bool,
    kvm_enabled: bool,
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

    fn current_prefs(&self) -> DesktopPreferences {
        DesktopPreferences {
            close_to_lightweight: self.close_to_lightweight.load(Ordering::Relaxed),
            mini_pinned: self.mini_pinned.load(Ordering::Relaxed),
            edge_corner_deadzone_px: self.edge_corner_deadzone_px.load(Ordering::Relaxed),
            show_switch_hud: self.show_switch_hud.load(Ordering::Relaxed),
        }
    }
}

fn err(error: impl std::fmt::Display) -> String {
    format!("{error:#}")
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
async fn focus_node(
    app: AppHandle,
    state: State<'_, DesktopState>,
    node_id: NodeId,
) -> Result<(), String> {
    let runtime = state.runtime.clone();
    runtime.focus_node(&node_id).map_err(err)?;
    *state
        .last_explicit_focus_at
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = Some(Instant::now());
    let events = state
        .controller(|controller| {
            controller.focus_node(&node_id);
            controller.take_outbound_routed()
        })
        .unwrap_or_default();
    dispatch_outbound_inputs(&runtime, events);
    if node_id != runtime.local_node_id() {
        close_mini_window(&app);
    }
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
async fn enter_lightweight_mode(app: AppHandle, show_mini: Option<bool>) -> Result<(), String> {
    enter_lightweight_mode_internal(&app, show_mini.unwrap_or(true));
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn open_main_window(
    app: AppHandle,
    view: Option<String>,
    node_id: Option<String>,
    action: Option<String>,
) -> Result<(), String> {
    show_main_window_with_target(&app, view, node_id, action);
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn dismiss_mini_window(app: AppHandle) -> Result<(), String> {
    close_mini_window(&app);
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn mini_ready(app: AppHandle, state: State<'_, DesktopState>) -> Result<(), String> {
    state.mini_ready.store(true, Ordering::SeqCst);
    if state.mini_pending_show.swap(false, Ordering::SeqCst) {
        let mini_seq = state.mini_visibility_seq.load(Ordering::SeqCst);
        let anchor_pos = *state
            .mini_anchor_pos
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let (x, y) = anchor_pos.unwrap_or_else(|| compute_mini_position(&handle, None));
            reveal_mini_window_blocking(&handle, x, y, mini_seq);
        });
    }
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn hud_ready(app: AppHandle, state: State<'_, DesktopState>) -> Result<(), String> {
    state.hud_ready.store(true, Ordering::SeqCst);
    if state.hud_pending_show.swap(false, Ordering::SeqCst) {
        let hud_seq = state.hud_seq.load(Ordering::SeqCst);
        let anchor_pos = *state
            .hud_anchor_pos
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let (x, y) = anchor_pos.unwrap_or_else(|| compute_hud_position(&handle));
            reveal_hud_window_blocking(&handle, x, y, hud_seq);
        });
    }
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
fn set_mini_pinned(state: State<'_, DesktopState>, pinned: bool) -> Result<bool, String> {
    state.mini_pinned.store(pinned, Ordering::Relaxed);
    let _ = state.runtime.set_desktop_preferences(state.current_prefs());
    Ok(pinned)
}

#[tauri::command(rename_all = "camelCase")]
async fn quit_app(app: AppHandle) -> Result<(), String> {
    if let Some(state) = app.try_state::<DesktopState>() {
        state.quitting.store(true, Ordering::Relaxed);
        state.runtime.shutdown();
    }
    app.exit(0);
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn relaunch_app(app: AppHandle) -> Result<(), String> {
    if let Some(state) = app.try_state::<DesktopState>() {
        state.quitting.store(true, Ordering::Relaxed);
        state.runtime.shutdown();
    }
    app.restart();
}

fn is_autostart_enabled(app: &AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

fn build_runtime_stats(app: &AppHandle, state: &DesktopState) -> RuntimeStats {
    let snapshot = state.runtime.state_snapshot();
    let connected_peers = snapshot
        .nodes
        .iter()
        .filter(|node| !node.is_local && node.status == PeerStatus::Online)
        .count();
    RuntimeStats {
        process_rss_mb: current_process_rss_mb(),
        lightweight_mode: state.runtime.is_lightweight_mode(),
        close_to_lightweight: state.close_to_lightweight.load(Ordering::Relaxed),
        mini_pinned: state.mini_pinned.load(Ordering::Relaxed),
        autostart_enabled: is_autostart_enabled(app),
        edge_corner_deadzone_px: state.edge_corner_deadzone_px.load(Ordering::Relaxed),
        show_switch_hud: state.show_switch_hud.load(Ordering::Relaxed),
        receive_dir: state.runtime.receive_dir().to_string_lossy().to_string(),
        connected_peers,
    }
}

#[tauri::command(rename_all = "camelCase")]
fn get_runtime_stats(app: AppHandle, state: State<'_, DesktopState>) -> Result<RuntimeStats, String> {
    Ok(build_runtime_stats(&app, &state))
}

#[tauri::command(rename_all = "camelCase")]
async fn set_close_to_lightweight(
    app: AppHandle,
    state: State<'_, DesktopState>,
    enabled: bool,
) -> Result<bool, String> {
    state
        .close_to_lightweight
        .store(enabled, Ordering::Relaxed);
    let _ = state.runtime.set_desktop_preferences(state.current_prefs());
    refresh_tray_menu(&app);
    Ok(enabled)
}

#[tauri::command(rename_all = "camelCase")]
async fn set_autostart_enabled(app: AppHandle, enabled: bool) -> Result<bool, String> {
    let mgr = app.autolaunch();
    if enabled {
        mgr.enable().map_err(err)?;
    } else {
        mgr.disable().map_err(err)?;
    }
    let actual = mgr.is_enabled().unwrap_or(enabled);
    refresh_tray_menu(&app);
    Ok(actual)
}

#[tauri::command(rename_all = "camelCase")]
async fn set_desktop_preferences(
    app: AppHandle,
    state: State<'_, DesktopState>,
    close_to_lightweight: Option<bool>,
    mini_pinned: Option<bool>,
    edge_corner_deadzone_px: Option<i32>,
    show_switch_hud: Option<bool>,
) -> Result<RuntimeStats, String> {
    let mut prefs = state.current_prefs();
    if let Some(v) = close_to_lightweight {
        prefs.close_to_lightweight = v;
    }
    if let Some(v) = mini_pinned {
        prefs.mini_pinned = v;
    }
    if let Some(v) = edge_corner_deadzone_px {
        prefs.edge_corner_deadzone_px = v.clamp(0, 240);
    }
    if let Some(v) = show_switch_hud {
        prefs.show_switch_hud = v;
    }
    let saved = state.runtime.set_desktop_preferences(prefs).map_err(err)?;
    state
        .close_to_lightweight
        .store(saved.close_to_lightweight, Ordering::Relaxed);
    state.mini_pinned.store(saved.mini_pinned, Ordering::Relaxed);
    state
        .edge_corner_deadzone_px
        .store(saved.edge_corner_deadzone_px, Ordering::Relaxed);
    state
        .show_switch_hud
        .store(saved.show_switch_hud, Ordering::Relaxed);
    let _ = state.controller(|c| c.set_corner_deadzone_px(saved.edge_corner_deadzone_px));
    refresh_tray_menu(&app);
    Ok(build_runtime_stats(&app, &state))
}

#[tauri::command(rename_all = "camelCase")]
fn open_accessibility_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        if !platform::has_accessibility_permission() {
            // Ad-hoc builds produce a new CDHash per release, which leaves stale
            // checked entries in macOS TCC; reset once and re-register this binary.
            let _ = std::process::Command::new("tccutil")
                .args(["reset", "Accessibility", "io.meshdesk.app"])
                .status();
            let _ = platform::request_accessibility_permission();
        }
        std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
            .spawn()
            .map_err(err)?;
    }
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
fn relaunch_as_admin(app: AppHandle, state: State<'_, DesktopState>) -> Result<(), String> {
    platform::relaunch_as_admin().map_err(err)?;
    state.quitting.store(true, Ordering::Relaxed);
    state.runtime.shutdown();
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(60)).await;
        app_handle.exit(0);
    });
    Ok(())
}

fn reveal_path_on_host(target: PathBuf) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        if target.is_file() {
            std::process::Command::new("open")
                .args(["-R", &target.to_string_lossy()])
                .spawn()
                .map_err(err)?;
        } else {
            let dir = if target.exists() {
                target
            } else {
                target
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("."))
            };
            std::process::Command::new("open")
                .arg(dir)
                .spawn()
                .map_err(err)?;
        }
    }
    #[cfg(target_os = "windows")]
    {
        if target.is_file() {
            std::process::Command::new("explorer")
                .arg(format!("/select,{}", target.display()))
                .spawn()
                .map_err(err)?;
        } else {
            std::process::Command::new("explorer")
                .arg(&target)
                .spawn()
                .map_err(err)?;
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let dir = if target.is_file() {
            target
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
        } else {
            target
        };
        std::process::Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .map_err(err)?;
    }
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
fn reveal_path(state: State<'_, DesktopState>, path: Option<String>) -> Result<(), String> {
    let target = path
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| state.runtime.receive_dir());
    let _ = std::fs::create_dir_all(state.runtime.receive_dir());
    reveal_path_on_host(target)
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
    let events = state
        .controller(|controller| controller.set_kvm_enabled_routed(enabled))
        .unwrap_or_default();
    let applied = runtime.toggle_kvm_enabled(enabled);
    dispatch_outbound_inputs(&runtime, events);
    applied
}

fn apply_panic_release(state: &DesktopState) {
    let runtime = state.runtime.clone();
    let events = state
        .controller(|controller| {
            let mut out = controller.set_kvm_enabled_routed(false);
            out.extend(controller.panic_release_routed());
            out
        })
        .unwrap_or_default();
    // Runtime-level panic broadcasts ReleaseAll to every online peer, emits
    // mesh:focus, records an audit event, and disables KVM.
    runtime.trigger_panic_release();
    dispatch_outbound_inputs(&runtime, events);
}

pub(crate) fn coalesce_outbound_inputs(events: Vec<OutboundInput>) -> Vec<OutboundInput> {
    let mut out: Vec<OutboundInput> = Vec::with_capacity(events.len());
    for item in events {
        if let Some(last) = out.last_mut() {
            if last.target_node_id == item.target_node_id {
                match (&mut last.event, &item.event) {
                    (
                        InputEvent::MouseMoveRel {
                            dx: ref mut ldx,
                            dy: ref mut ldy,
                        },
                        InputEvent::MouseMoveRel { dx, dy },
                    ) => {
                        *ldx = ldx.saturating_add(*dx);
                        *ldy = ldy.saturating_add(*dy);
                        continue;
                    }
                    (
                        InputEvent::MouseMoveAbs {
                            nx: ref mut lnx,
                            ny: ref mut lny,
                        },
                        InputEvent::MouseMoveAbs { nx, ny },
                    ) => {
                        *lnx = *nx;
                        *lny = *ny;
                        continue;
                    }
                    (
                        InputEvent::MouseScroll {
                            dx: ref mut ldx,
                            dy: ref mut ldy,
                            pixel: lpx,
                        },
                        InputEvent::MouseScroll { dx, dy, pixel },
                    ) if *lpx == *pixel => {
                        *ldx = ldx.saturating_add(*dx);
                        *ldy = ldy.saturating_add(*dy);
                        continue;
                    }
                    _ => {}
                }
            }
        }
        out.push(item);
    }
    out
}

fn dispatch_outbound_inputs(runtime: &Arc<MeshRuntime>, events: Vec<OutboundInput>) {
    if events.is_empty() {
        return;
    }
    let local_id = runtime.local_node_id();
    let events = coalesce_outbound_inputs(events);
    let runtime = runtime.clone();
    tauri::async_runtime::spawn(async move {
        for item in events {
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

fn return_kvm_to_local(app: &AppHandle) {
    let Some(state) = app.try_state::<DesktopState>() else {
        return;
    };
    let local_id = state.runtime.local_node_id();
    let (was_remote, events) = state
        .controller(|controller| {
            let was_remote = controller.is_remote_focused();
            if was_remote {
                controller.focus_node(&local_id);
            }
            (was_remote, controller.take_outbound_routed())
        })
        .unwrap_or((false, Vec::new()));
    if was_remote {
        let _ = state.runtime.focus_node(&local_id);
        dispatch_outbound_inputs(&state.runtime, events);
        refresh_tray_menu(app);
    }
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
            refresh_tray_menu(app);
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
        } => {
            let should_hud = if let Some(state) = app.try_state::<DesktopState>() {
                if focused_node_id == state.runtime.local_node_id() {
                    let _ = state.controller(|controller| {
                        if controller.is_remote_focused() {
                            controller.focus_node(&focused_node_id);
                        }
                    });
                }
                let mut prev = state
                    .last_hud_state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                let changed = prev
                    .as_ref()
                    .map(|(id, enabled)| id != &focused_node_id || *enabled != kvm_enabled)
                    .unwrap_or(false);
                *prev = Some((focused_node_id.clone(), kvm_enabled));
                changed
            } else {
                false
            };
            emit_or_warn(
                app,
                "mesh:focus",
                FocusEvent {
                    focused_node_id: focused_node_id.clone(),
                    kvm_enabled,
                },
            );
            refresh_tray_menu(app);
            if should_hud {
                trigger_focus_hud(app, &focused_node_id, kvm_enabled);
            }
        }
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
    let has_visible_main = app
        .try_state::<DesktopState>()
        .map(|state| !state.runtime.is_lightweight_mode())
        .unwrap_or(true)
        && app.get_webview_window("main").is_some();
    if !has_visible_main && !is_mini_visible(app) {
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
            let (events, old_focus, new_focus, kvm_active, still_remote) = {
                let mut guard = state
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
            // Drop the borrow of `state` before awaiting network sends.
            drop(state);

            let has_release_all = events
                .iter()
                .any(|item| matches!(item.event, InputEvent::ReleaseAll));
            let has_leave_focus = events
                .iter()
                .any(|item| matches!(item.event, InputEvent::LeaveFocus));
            // A normal edge exit or triple-Esc emits ReleaseAll *and* LeaveFocus.
            // The 4-key panic hotkey releases everything, focuses local, and has
            // no LeaveFocus event.
            let panic = has_release_all
                && !has_leave_focus
                && !new_focus.is_empty()
                && new_focus == local_node_id;

            let events = coalesce_outbound_inputs(events);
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
                return_kvm_to_local(&app);
            } else if !new_focus.is_empty() && new_focus != old_focus {
                if let Err(error) = runtime.focus_node(&new_focus) {
                    warn!(focus = %new_focus, %error, "sync KVM focus failed; reverting to local");
                    if new_focus != local_node_id {
                        return_kvm_to_local(&app);
                    }
                }
            }
            if panic {
                if let Some(state) = app.try_state::<DesktopState>() {
                    let _ = state.controller(|controller| controller.set_kvm_enabled(false));
                }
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
}

fn spawn_env_watcher(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last_displays = platform::detect_displays();
        let mut last_accessibility = platform::has_accessibility_permission();
        let mut last_elevated = is_process_elevated();
        let mut ticks: u32 = 0;
        loop {
            tokio::time::sleep(Duration::from_secs(3)).await;
            ticks = ticks.wrapping_add(1);
            let Some(state) = app.try_state::<DesktopState>() else {
                continue;
            };
            if state.quitting.load(Ordering::Relaxed) {
                break;
            }
            if ticks % 3 == 0 {
                let _ = state.runtime.refresh_local_ip();
            }
            let displays = platform::detect_displays();
            let accessibility = platform::has_accessibility_permission();
            let elevated = is_process_elevated();
            let displays_changed = displays != last_displays;
            let access_changed = accessibility != last_accessibility;
            let elevated_changed = elevated != last_elevated;

            if displays_changed || access_changed || elevated_changed {
                last_displays = displays.clone();
                last_accessibility = accessibility;
                last_elevated = elevated;
                state.runtime.update_local_displays(displays, elevated, accessibility);
                sync_controller_config(&state);
            }

            if accessibility {
                let needs_start = {
                    let guard = state
                        .controller
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    guard.as_ref().map(|c| !c.is_started()).unwrap_or(true)
                };
                if needs_start {
                    let snapshot = state.runtime.state_snapshot();
                    let deadzone = state.edge_corner_deadzone_px.load(Ordering::Relaxed);
                    let mut guard = state
                        .controller
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    if guard.is_none() {
                        if let Ok(mut c) = KvmController::new_with_matrix(
                            snapshot.local_node_id,
                            snapshot.nodes,
                            snapshot.topology,
                            state.runtime.get_keymap_config(),
                        ) {
                            c.set_corner_deadzone_px(deadzone);
                            *guard = Some(c);
                        }
                    }
                    if let Some(controller) = guard.as_mut() {
                        if !controller.is_started() && controller.start().is_ok() {
                            info!("KVM controller auto-started after Accessibility permission grant");
                        }
                    }
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------
// System tray, Mini Control Center & lightweight background mode
// ---------------------------------------------------------------------------

fn encode_query_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn os_kind_str(os: OsKind) -> &'static str {
    match os {
        OsKind::MacOs => "mac_os",
        OsKind::Windows => "windows",
        OsKind::Linux => "linux",
    }
}

#[cfg(target_os = "macos")]
const NS_VIEW_TAG_GLASS_VIEW: isize = 96_945_937;

#[cfg(target_os = "macos")]
fn round_ns_view_layers(view: &objc2_app_kit::NSView, radius: f64) {
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        layer.setOpaque(false);
        layer.setCornerRadius(radius);
        layer.setMasksToBounds(true);
        unsafe {
            layer.setCornerCurve(objc2_quartz_core::kCACornerCurveContinuous);
        }
    }
}

#[cfg(target_os = "macos")]
fn apply_macos_rounded_corners_on_main(win: &WebviewWindow, radius: f64) {
    let Ok(ns_win_ptr) = win.ns_window() else {
        return;
    };
    let ns_window = unsafe { &*(ns_win_ptr as *const objc2_app_kit::NSWindow) };
    ns_window.setOpaque(false);
    ns_window.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
    if let Some(content_view) = ns_window.contentView() {
        let subviews = content_view.subviews();
        let mut has_glass_view = false;
        for idx in 0..subviews.count() {
            let sub = subviews.objectAtIndex(idx);
            if sub.tag() == NS_VIEW_TAG_GLASS_VIEW {
                // Keep macOS 26+ NSGlassEffectView's native layer unmasked so its
                // optical Liquid Glass bezel refraction & specular edge stay intact.
                has_glass_view = true;
            } else {
                round_ns_view_layers(&sub, radius);
            }
        }
        if !has_glass_view {
            round_ns_view_layers(&content_view, radius);
        }
    }
    ns_window.invalidateShadow();
}

fn schedule_memory_reclaim(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(450)).await;
        if let Some(state) = app.try_state::<DesktopState>() {
            if state.quitting.load(Ordering::Relaxed) {
                return;
            }
        }
        release_process_memory();
    });
}

fn compute_hud_position(app: &AppHandle) -> (f64, f64) {
    let monitor = app.primary_monitor().ok().flatten();
    let scale = monitor.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);
    let (screen_x, screen_y, screen_w, screen_h) = if let Some(ref mon) = monitor {
        let pos = mon.position().to_logical::<f64>(scale);
        let size = mon.size().to_logical::<f64>(scale);
        (pos.x, pos.y, size.width, size.height)
    } else {
        (0.0, 0.0, 1440.0, 900.0)
    };
    let x = screen_x + (screen_w - HUD_WIDTH) / 2.0;
    let y = (screen_y + screen_h - HUD_HEIGHT - 72.0).max(screen_y + 32.0);
    (x, y)
}

fn reveal_hud_window_blocking(app: &AppHandle, x: f64, y: f64, expected_seq: u64) {
    let Some(state) = app.try_state::<DesktopState>() else {
        return;
    };
    if state.hud_seq.load(Ordering::SeqCst) != expected_seq {
        return;
    }
    let Some(window) = app.get_webview_window("hud") else {
        return;
    };
    state.hud_pending_show.store(false, Ordering::SeqCst);
    if let Some(payload) = state
        .last_hud_payload
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
    {
        let _ = app.emit_to("hud", "mesh:hud", payload);
    }
    let _ = window.set_position(LogicalPosition::new(x, y));
    let _ = window.set_ignore_cursor_events(true);
    #[cfg(target_os = "macos")]
    {
        let win = window.clone();
        let _ = window.run_on_main_thread(move || {
            apply_macos_rounded_corners_on_main(&win, 24.0);
            let _ = win.show();
        });
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window.show();
    }

    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1550)).await;
        let should_hide = app_handle
            .try_state::<DesktopState>()
            .map(|st| st.hud_seq.load(Ordering::SeqCst) == expected_seq)
            .unwrap_or(false);
        if !should_hide {
            return;
        }
        if let Some(w) = app_handle.get_webview_window("hud") {
            let _ = w.hide();
        }

        // Keep the HUD webview warm for rapid switches, then destroy when idle to free WebKit RAM.
        #[cfg(not(target_os = "windows"))]
        {
            tokio::time::sleep(Duration::from_secs(20)).await;
            let should_reclaim = app_handle
                .try_state::<DesktopState>()
                .map(|st| {
                    !st.quitting.load(Ordering::Relaxed)
                        && st.hud_seq.load(Ordering::SeqCst) == expected_seq
                        && !st.hud_pending_show.load(Ordering::SeqCst)
                })
                .unwrap_or(false);
            if should_reclaim {
                if let Some(state) = app_handle.try_state::<DesktopState>() {
                    state.hud_ready.store(false, Ordering::SeqCst);
                }
                let destroy_handle = app_handle.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if let Some(w) = destroy_handle.get_webview_window("hud") {
                        let _ = w.destroy();
                    }
                });
                schedule_memory_reclaim(app_handle);
            }
        }
    });
}

fn trigger_focus_hud(app: &AppHandle, focused_node_id: &str, kvm_enabled: bool) {
    let Some(state) = app.try_state::<DesktopState>() else {
        return;
    };
    if !state.show_switch_hud.load(Ordering::Relaxed) {
        return;
    }
    let snapshot = state.runtime.state_snapshot();
    let Some(node) = snapshot
        .nodes
        .iter()
        .find(|n| n.node_id == focused_node_id)
    else {
        return;
    };
    let slot = snapshot
        .topology
        .hotkey_slots
        .iter()
        .find(|(_, id)| id.as_str() == node.node_id)
        .map(|(s, _)| *s)
        .or_else(|| {
            snapshot
                .nodes
                .iter()
                .position(|n| n.node_id == node.node_id)
                .and_then(|idx| u8::try_from(idx + 1).ok())
                .filter(|s| *s <= 9)
        });

    let seq = state.hud_seq.fetch_add(1, Ordering::SeqCst) + 1;
    let payload = HudPayload {
        node_id: node.node_id.clone(),
        name: node.name.clone(),
        os: node.os,
        slot,
        is_local: node.is_local,
        kvm_enabled,
    };
    *state
        .last_hud_payload
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = Some(payload.clone());

    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(state) = handle.try_state::<DesktopState>() else {
            return;
        };
        if state.hud_seq.load(Ordering::SeqCst) != seq {
            return;
        }
        let (x, y) = compute_hud_position(&handle);
        *state
            .hud_anchor_pos
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some((x, y));

        if handle.get_webview_window("hud").is_some() {
            if state.hud_ready.load(Ordering::SeqCst) {
                reveal_hud_window_blocking(&handle, x, y, seq);
            } else {
                state.hud_pending_show.store(true, Ordering::SeqCst);
            }
            return;
        }

        if state
            .hud_creating
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            state.hud_pending_show.store(true, Ordering::SeqCst);
            return;
        }
        let _guard = CreationGuard {
            app: handle.clone(),
            kind: CreationFlag::Hud,
        };
        state.hud_ready.store(false, Ordering::SeqCst);
        state.hud_pending_show.store(true, Ordering::SeqCst);

        let mut url = format!(
            "index.html?mode=hud&name={}&os={}&local={}&kvm={}",
            encode_query_component(&payload.name),
            os_kind_str(payload.os),
            if payload.is_local { "1" } else { "0" },
            if payload.kvm_enabled { "1" } else { "0" },
        );
        if let Some(s) = payload.slot {
            url.push_str(&format!("&slot={s}"));
        }
        #[cfg(target_os = "macos")]
        url.push_str("&vibrancy=macos");

        let builder = WebviewWindowBuilder::new(&handle, "hud", WebviewUrl::App(url.into()))
            .title("MeshDesk HUD")
            .inner_size(HUD_WIDTH, HUD_HEIGHT)
            .position(x, y)
            .resizable(false)
            .decorations(false)
            .always_on_top(true)
            .focusable(false)
            .skip_taskbar(true)
            .transparent(true)
            .shadow(cfg!(target_os = "macos"))
            .theme(None)
            .visible(false);

        #[cfg(target_os = "macos")]
        let builder = builder
            .background_color(Color(0, 0, 0, 0))
            .effects(
                EffectsBuilder::new()
                    .effects([Effect::LiquidGlassRegular, Effect::Popover])
                    .state(EffectState::Active)
                    .radius(24.0)
                    .build(),
            );

        // IMPORTANT: Always build WebviewWindows directly on a worker thread,
        // never inside `run_on_main_thread`, to avoid WebView2 COM STA deadlocks.
        match builder.build() {
            Ok(window) => {
                #[cfg(target_os = "macos")]
                {
                    let _ = window.set_background_color(Some(Color(0, 0, 0, 0)));
                    let win = window.clone();
                    let _ = window.run_on_main_thread(move || {
                        apply_macos_rounded_corners_on_main(&win, 24.0);
                    });
                }
                let _ = window.set_position(LogicalPosition::new(x, y));
                let _ = window.set_ignore_cursor_events(true);

                // Safety fallback reveal if the WebView takes unexpectedly long to emit `hud_ready`.
                let app_handle = handle.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(650)).await;
                    let Some(st) = app_handle.try_state::<DesktopState>() else {
                        return;
                    };
                    if st.hud_seq.load(Ordering::SeqCst) != seq {
                        return;
                    }
                    if st.hud_pending_show.swap(false, Ordering::SeqCst) {
                        st.hud_ready.store(true, Ordering::SeqCst);
                        let (fx, fy) = st
                            .hud_anchor_pos
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                            .unwrap_or((x, y));
                        let reveal_handle = app_handle.clone();
                        tauri::async_runtime::spawn_blocking(move || {
                            reveal_hud_window_blocking(&reveal_handle, fx, fy, seq);
                        });
                    }
                });
            }
            Err(error) => {
                state.hud_pending_show.store(false, Ordering::SeqCst);
                debug!(%error, "create HUD overlay window failed");
            }
        }
    });
}

fn compute_mini_position(app: &AppHandle, anchor: Option<Rect>) -> (f64, f64) {
    let monitor = app.primary_monitor().ok().flatten();
    let scale = monitor.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);
    let (screen_x, screen_y, screen_w, screen_h) = if let Some(ref mon) = monitor {
        let pos = mon.position().to_logical::<f64>(scale);
        let size = mon.size().to_logical::<f64>(scale);
        (pos.x, pos.y, size.width, size.height)
    } else {
        (0.0, 0.0, 1440.0, 900.0)
    };

    if let Some(rect) = anchor {
        let pos = rect.position.to_logical::<f64>(scale);
        let size = rect.size.to_logical::<f64>(scale);
        let raw_x = pos.x + size.width / 2.0 - MINI_WIDTH / 2.0;
        let x = raw_x.clamp(screen_x + 10.0, screen_x + screen_w - MINI_WIDTH - 10.0);
        // Top menu bar on macOS vs bottom taskbar on Windows/Linux.
        let on_top_bar = pos.y < screen_y + screen_h / 2.0;
        let raw_y = if on_top_bar {
            pos.y + size.height + 6.0
        } else {
            pos.y - MINI_HEIGHT - 8.0
        };
        let y = raw_y.clamp(screen_y + 28.0, screen_y + screen_h - MINI_HEIGHT - 12.0);
        return (x, y);
    }

    let x = (screen_x + screen_w - MINI_WIDTH - 20.0).max(screen_x + 12.0);
    let y = if cfg!(target_os = "macos") {
        screen_y + 38.0
    } else {
        (screen_y + screen_h - MINI_HEIGHT - 56.0).max(screen_y + 24.0)
    };
    (x, y)
}

fn is_mini_visible(app: &AppHandle) -> bool {
    app.try_state::<DesktopState>()
        .map(|state| state.mini_visible.load(Ordering::SeqCst))
        .unwrap_or(false)
}

fn reveal_mini_window_blocking(app: &AppHandle, x: f64, y: f64, expected_seq: u64) {
    let Some(state) = app.try_state::<DesktopState>() else {
        return;
    };
    if state.mini_visibility_seq.load(Ordering::SeqCst) != expected_seq {
        return;
    }
    let Some(window) = app.get_webview_window("mini") else {
        return;
    };
    state.mini_pending_show.store(false, Ordering::SeqCst);
    state.mini_visible.store(true, Ordering::SeqCst);
    *state
        .mini_opened_at
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = Some(Instant::now());
    let _ = app.emit_to("mini", "mesh:state", state.runtime.state_snapshot());
    let _ = app.emit_to("mini", "mini:visibility", true);
    #[cfg(target_os = "macos")]
    {
        let win = window.clone();
        let _ = window.run_on_main_thread(move || {
            apply_macos_rounded_corners_on_main(&win, 16.0);
        });
    }
    let _ = window.set_position(LogicalPosition::new(x, y));
    let _ = window.show();
    let _ = window.set_focus();
}

fn open_mini_window(app: &AppHandle, anchor: Option<Rect>) {
    let mini_seq = app
        .try_state::<DesktopState>()
        .map(|state| state.mini_visibility_seq.fetch_add(1, Ordering::SeqCst) + 1)
        .unwrap_or(1);

    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(state) = handle.try_state::<DesktopState>() else {
            return;
        };
        if state.mini_visibility_seq.load(Ordering::SeqCst) != mini_seq {
            return;
        }
        let (x, y) = compute_mini_position(&handle, anchor);
        *state
            .mini_anchor_pos
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some((x, y));

        if handle.get_webview_window("mini").is_some() {
            if state.mini_ready.load(Ordering::SeqCst) {
                reveal_mini_window_blocking(&handle, x, y, mini_seq);
            } else {
                state.mini_pending_show.store(true, Ordering::SeqCst);
            }
            return;
        }

        if state
            .mini_creating
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            state.mini_pending_show.store(true, Ordering::SeqCst);
            return;
        }
        let _guard = CreationGuard {
            app: handle.clone(),
            kind: CreationFlag::Mini,
        };
        state.mini_ready.store(false, Ordering::SeqCst);
        state.mini_pending_show.store(true, Ordering::SeqCst);

        #[cfg(target_os = "macos")]
        let mini_url = "index.html?mode=mini&vibrancy=macos";
        #[cfg(not(target_os = "macos"))]
        let mini_url = "index.html?mode=mini";

        #[allow(unused_mut)]
        let mut builder = WebviewWindowBuilder::new(&handle, "mini", WebviewUrl::App(mini_url.into()))
            .title("MeshDesk 轻量控制台")
            .inner_size(MINI_WIDTH, MINI_HEIGHT)
            .position(x, y)
            .resizable(false)
            .decorations(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .theme(None)
            .shadow(true)
            .visible(false);

        #[cfg(target_os = "macos")]
        {
            builder = builder
                .transparent(true)
                .background_color(Color(0, 0, 0, 0))
                .effects(
                    EffectsBuilder::new()
                        .effects([Effect::LiquidGlassRegular, Effect::Popover])
                        .state(EffectState::Active)
                        .radius(16.0)
                        .build(),
                );
        }

        // IMPORTANT: Build directly on the blocking worker thread — NEVER inside
        // `run_on_main_thread` (deadlocks WebView2 COM STA on Windows).
        match builder.build() {
            Ok(window) => {
                #[cfg(target_os = "macos")]
                {
                    let _ = window.set_background_color(Some(Color(0, 0, 0, 0)));
                    let win = window.clone();
                    let _ = window.run_on_main_thread(move || {
                        apply_macos_rounded_corners_on_main(&win, 16.0);
                    });
                }
                let _ = window.set_position(LogicalPosition::new(x, y));
                let app_handle = handle.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(650)).await;
                    let Some(state) = app_handle.try_state::<DesktopState>() else {
                        return;
                    };
                    if state.mini_visibility_seq.load(Ordering::SeqCst) != mini_seq {
                        return;
                    }
                    if state.mini_pending_show.swap(false, Ordering::SeqCst) {
                        state.mini_ready.store(true, Ordering::SeqCst);
                        let (fx, fy) = state
                            .mini_anchor_pos
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                            .unwrap_or((x, y));
                        let reveal_handle = app_handle.clone();
                        tauri::async_runtime::spawn_blocking(move || {
                            reveal_mini_window_blocking(&reveal_handle, fx, fy, mini_seq);
                        });
                    }
                });
            }
            Err(error) => {
                state.mini_pending_show.store(false, Ordering::SeqCst);
                warn!(%error, "create mini control center webview failed");
            }
        }
    });
}

fn close_mini_window(app: &AppHandle) {
    let closed_seq = if let Some(state) = app.try_state::<DesktopState>() {
        let seq = state.mini_visibility_seq.fetch_add(1, Ordering::SeqCst) + 1;
        state.mini_pending_show.store(false, Ordering::SeqCst);
        state.mini_visible.store(false, Ordering::SeqCst);
        *state
            .mini_closed_at
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(Instant::now());
        seq
    } else {
        0
    };
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(window) = handle.get_webview_window("mini") {
            let _ = window.hide();
            let _ = handle.emit_to("mini", "mini:visibility", false);
        }
    });
    schedule_memory_reclaim(app.clone());

    // Keep the Mini webview warm briefly for rapid re-open, then destroy when idle
    // so WebKit's WebContent/GPU/Networking XPC processes exit in lightweight mode.
    #[cfg(not(target_os = "windows"))]
    {
        let reclaim_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(35)).await;
            let should_reclaim = reclaim_handle
                .try_state::<DesktopState>()
                .map(|st| {
                    !st.quitting.load(Ordering::Relaxed)
                        && !st.mini_visible.load(Ordering::SeqCst)
                        && !st.mini_pending_show.load(Ordering::SeqCst)
                        && st.mini_visibility_seq.load(Ordering::SeqCst) == closed_seq
                })
                .unwrap_or(false);
            if should_reclaim {
                if let Some(st) = reclaim_handle.try_state::<DesktopState>() {
                    st.mini_ready.store(false, Ordering::SeqCst);
                }
                let destroy_handle = reclaim_handle.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if let Some(window) = destroy_handle.get_webview_window("mini") {
                        let _ = window.destroy();
                    }
                });
                schedule_memory_reclaim(reclaim_handle);
            }
        });
    }
}

fn create_main_window(app: &AppHandle, url: String) -> tauri::Result<WebviewWindow> {
    #[allow(unused_mut)]
    let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App(url.into()))
        .title("MeshDesk")
        .inner_size(1280.0, 820.0)
        .min_inner_size(960.0, 620.0)
        .resizable(true)
        .center()
        .visible(false);
    #[cfg(target_os = "macos")]
    {
        builder = builder
            .title_bar_style(TitleBarStyle::Overlay)
            .hidden_title(true);
    }
    builder.build()
}

fn enter_lightweight_mode_internal(app: &AppHandle, show_mini: bool) {
    let main_seq = if let Some(state) = app.try_state::<DesktopState>() {
        state.runtime.set_lightweight_mode(true);
        state.main_visibility_seq.fetch_add(1, Ordering::SeqCst) + 1
    } else {
        1
    };
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let is_current = handle
            .try_state::<DesktopState>()
            .map(|st| st.main_visibility_seq.load(Ordering::SeqCst) == main_seq)
            .unwrap_or(true);
        if !is_current {
            return;
        }
        #[cfg(target_os = "windows")]
        {
            if let Some(window) = handle.get_webview_window("main") {
                let _ = handle.emit_to("main", "mesh:lightweight", true);
                let _ = window.hide();
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            if let Some(window) = handle.get_webview_window("main") {
                let _ = window.destroy();
            }
            #[cfg(target_os = "macos")]
            {
                let _ = handle.set_activation_policy(tauri::ActivationPolicy::Accessory);
            }
        }
        if let Some(hud) = handle.get_webview_window("hud") {
            let _ = hud.hide();
        }
        if let Some(tray) = handle.tray_by_id("meshdesk-tray") {
            let _ = tray.set_tooltip(Some("MeshDesk · 后台轻量模式 (低内存运行中)"));
        }
        if show_mini {
            open_mini_window(&handle, None);
        }
    });
    schedule_memory_reclaim(app.clone());
    info!(show_mini, "entered lightweight background mode");
}

fn build_target_url(
    view: &Option<String>,
    node_id: &Option<String>,
    action: &Option<String>,
) -> String {
    let mut params = Vec::new();
    if let Some(v) = view {
        params.push(format!("view={v}"));
    }
    if let Some(n) = node_id {
        params.push(format!("node={n}"));
    }
    if let Some(a) = action {
        params.push(format!("action={a}"));
    }
    if params.is_empty() {
        "index.html".to_string()
    } else {
        format!("index.html?{}", params.join("&"))
    }
}

fn show_main_window_with_target(
    app: &AppHandle,
    view: Option<String>,
    node_id: Option<String>,
    action: Option<String>,
) {
    close_mini_window(app);
    let main_seq = if let Some(state) = app.try_state::<DesktopState>() {
        state.runtime.set_lightweight_mode(false);
        state.main_visibility_seq.fetch_add(1, Ordering::SeqCst) + 1
    } else {
        1
    };

    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let is_current = handle
            .try_state::<DesktopState>()
            .map(|st| st.main_visibility_seq.load(Ordering::SeqCst) == main_seq)
            .unwrap_or(true);
        if !is_current {
            return;
        }
        if let Some(tray) = handle.tray_by_id("meshdesk-tray") {
            let _ = tray.set_tooltip(Some("MeshDesk"));
        }
        #[cfg(target_os = "macos")]
        {
            let _ = handle.set_activation_policy(tauri::ActivationPolicy::Regular);
        }
        if let Some(window) = handle.get_webview_window("main") {
            let _ = handle.emit_to("main", "mesh:lightweight", false);
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
            if view.is_some() || node_id.is_some() || action.is_some() {
                let _ = handle.emit_to(
                    "main",
                    "mesh:navigate",
                    NavigatePayload {
                        view,
                        node_id,
                        action,
                    },
                );
            }
            return;
        }

        let acquired = handle
            .try_state::<DesktopState>()
            .map(|st| {
                st.main_creating
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
            })
            .unwrap_or(false);
        if !acquired {
            return;
        }
        let _guard = CreationGuard {
            app: handle.clone(),
            kind: CreationFlag::Main,
        };

        // IMPORTANT: Build directly on the blocking worker thread — NEVER inside
        // `run_on_main_thread` (deadlocks WebView2 COM STA on Windows).
        match create_main_window(&handle, build_target_url(&view, &node_id, &action)) {
            Ok(window) => {
                let still_current = handle
                    .try_state::<DesktopState>()
                    .map(|st| st.main_visibility_seq.load(Ordering::SeqCst) == main_seq)
                    .unwrap_or(true);
                if still_current {
                    let _ = window.show();
                    let _ = window.set_focus();
                } else {
                    #[cfg(target_os = "windows")]
                    let _ = window.hide();
                    #[cfg(not(target_os = "windows"))]
                    let _ = window.destroy();
                }
            }
            Err(error) => warn!(%error, "recreate main webview failed"),
        }
    });
}

fn show_main_window(app: &AppHandle) {
    show_main_window_with_target(app, None, None, None);
}

#[derive(Clone, PartialEq, Eq)]
struct TrayMenuSignature {
    kvm_enabled: bool,
    focused_node_id: String,
    local_clip: ClipboardSyncMode,
    show_switch_hud: bool,
    close_to_lightweight: bool,
    autostart_enabled: bool,
    nodes: Vec<(String, String, PeerStatus, bool, Option<u8>)>,
}

struct TrayIcons {
    status: Image<'static>,
    devices: Image<'static>,
    kvm: Image<'static>,
    clipboard: Image<'static>,
    panic: Image<'static>,
    settings: Image<'static>,
    folder: Image<'static>,
    mini: Image<'static>,
    window: Image<'static>,
    update: Image<'static>,
    quit: Image<'static>,
}

fn cached_tray_icons() -> &'static TrayIcons {
    static ICONS: OnceLock<TrayIcons> = OnceLock::new();
    ICONS.get_or_init(|| TrayIcons {
        status: tauri::include_image!("icons/menu-status.png"),
        devices: tauri::include_image!("icons/menu-devices.png"),
        kvm: tauri::include_image!("icons/menu-kvm.png"),
        clipboard: tauri::include_image!("icons/menu-clipboard.png"),
        panic: tauri::include_image!("icons/menu-panic.png"),
        settings: tauri::include_image!("icons/menu-settings.png"),
        folder: tauri::include_image!("icons/menu-folder.png"),
        mini: tauri::include_image!("icons/menu-mini.png"),
        window: tauri::include_image!("icons/menu-window.png"),
        update: tauri::include_image!("icons/menu-update.png"),
        quit: tauri::include_image!("icons/menu-quit.png"),
    })
}

fn compute_tray_signature(app: &AppHandle, state: &DesktopState) -> TrayMenuSignature {
    let snapshot = state.runtime.state_snapshot();
    let local_clip = snapshot
        .nodes
        .iter()
        .find(|node| node.is_local)
        .map(|node| node.clipboard_mode)
        .unwrap_or(ClipboardSyncMode::Bidirectional);
    let nodes = snapshot
        .nodes
        .iter()
        .map(|node| {
            let slot = snapshot
                .topology
                .hotkey_slots
                .iter()
                .find(|(_, id)| *id == &node.node_id)
                .map(|(s, _)| *s);
            (
                node.node_id.clone(),
                node.name.clone(),
                node.status,
                node.is_local,
                slot,
            )
        })
        .collect();
    TrayMenuSignature {
        kvm_enabled: snapshot.kvm_enabled,
        focused_node_id: snapshot.focused_node_id,
        local_clip,
        show_switch_hud: state.show_switch_hud.load(Ordering::Relaxed),
        close_to_lightweight: state.close_to_lightweight.load(Ordering::Relaxed),
        autostart_enabled: is_autostart_enabled(app),
        nodes,
    }
}

fn make_icon_item(
    app: &AppHandle,
    id: &str,
    text: impl AsRef<str>,
    enabled: bool,
    icon: Image<'static>,
    accelerator: Option<&str>,
) -> tauri::Result<IconMenuItem<tauri::Wry>> {
    let item = IconMenuItem::with_id(app, id, text, enabled, None, accelerator)?;
    item.set_icon_templated(Some(icon))?;
    Ok(item)
}

fn make_icon_submenu(
    app: &AppHandle,
    id: &str,
    text: impl AsRef<str>,
    items: &[&dyn IsMenuItem<tauri::Wry>],
    icon: Image<'static>,
) -> tauri::Result<Submenu<tauri::Wry>> {
    let submenu = Submenu::with_id_and_items(app, id, text, true, items)?;
    submenu.set_icon_templated(Some(icon))?;
    Ok(submenu)
}

fn build_tray_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let icons = cached_tray_icons();
    let Some(state) = app.try_state::<DesktopState>() else {
        let show = make_icon_item(
            app,
            "show",
            "完整控制面板",
            true,
            icons.window.clone(),
            Some("CmdOrCtrl+Comma"),
        )?;
        let quit = make_icon_item(
            app,
            "quit",
            "退出 MeshDesk",
            true,
            icons.quit.clone(),
            Some("CmdOrCtrl+Q"),
        )?;
        return Menu::with_items(app, &[&show, &quit]);
    };

    let snapshot = state.runtime.state_snapshot();
    let online = snapshot
        .nodes
        .iter()
        .filter(|node| node.status == PeerStatus::Online)
        .count();
    let focused_name = snapshot
        .nodes
        .iter()
        .find(|node| node.node_id == snapshot.focused_node_id)
        .map(|node| node.name.as_str())
        .unwrap_or("未聚焦");
    let status_text = if snapshot.kvm_enabled {
        format!(
            "在线 {}/{} · {}",
            online,
            snapshot.nodes.len(),
            focused_name
        )
    } else {
        format!("KVM 已暂停 · {}/{}", online, snapshot.nodes.len())
    };
    let header = make_icon_item(
        app,
        "status-info",
        status_text,
        false,
        icons.status.clone(),
        None,
    )?;
    let sep1 = PredefinedMenuItem::separator(app)?;

    let mut node_items: Vec<CheckMenuItem<tauri::Wry>> = Vec::with_capacity(snapshot.nodes.len());
    for node in &snapshot.nodes {
        let slot = snapshot
            .topology
            .hotkey_slots
            .iter()
            .find(|(_, id)| *id == &node.node_id)
            .map(|(slot, _)| format!("  ⌥{slot}"))
            .unwrap_or_default();
        let meta = if node.is_local {
            "本机"
        } else {
            match node.status {
                PeerStatus::Online => "在线",
                PeerStatus::Offline => "离线",
                PeerStatus::Pairing => "配对中",
                PeerStatus::Isolated => "已隔离",
            }
        };
        let label = format!("{} · {}{}", node.name, meta, slot);
        let checked = node.node_id == snapshot.focused_node_id;
        let enabled = node.status == PeerStatus::Online;
        node_items.push(CheckMenuItem::with_id(
            app,
            format!("focus::{}", node.node_id),
            label,
            enabled,
            checked,
            None::<&str>,
        )?);
    }
    let node_refs: Vec<&dyn IsMenuItem<tauri::Wry>> = node_items
        .iter()
        .map(|item| item as &dyn IsMenuItem<tauri::Wry>)
        .collect();
    let devices_menu = make_icon_submenu(
        app,
        "submenu-devices",
        format!("切换设备 ({}/{})", online, snapshot.nodes.len()),
        &node_refs,
        icons.devices.clone(),
    )?;

    let kvm_label = if snapshot.kvm_enabled {
        "暂停键鼠跨屏"
    } else {
        "开启键鼠跨屏"
    };
    let toggle_kvm = make_icon_item(
        app,
        "toggle-kvm",
        kvm_label,
        true,
        icons.kvm.clone(),
        None,
    )?;

    let local_clip = snapshot
        .nodes
        .iter()
        .find(|node| node.is_local)
        .map(|node| node.clipboard_mode)
        .unwrap_or(ClipboardSyncMode::Bidirectional);
    let clip_summary = match local_clip {
        ClipboardSyncMode::Bidirectional => "剪贴板同步 · 双向",
        ClipboardSyncMode::SendOnly => "剪贴板同步 · 仅发",
        ClipboardSyncMode::Paused => "剪贴板同步 · 暂停",
    };
    let clip_bi = CheckMenuItem::with_id(
        app,
        "clip::bidirectional",
        "双向自动同步",
        true,
        local_clip == ClipboardSyncMode::Bidirectional,
        None::<&str>,
    )?;
    let clip_send = CheckMenuItem::with_id(
        app,
        "clip::send_only",
        "仅发不收",
        true,
        local_clip == ClipboardSyncMode::SendOnly,
        None::<&str>,
    )?;
    let clip_paused = CheckMenuItem::with_id(
        app,
        "clip::paused",
        "暂停同步",
        true,
        local_clip == ClipboardSyncMode::Paused,
        None::<&str>,
    )?;
    let clip_menu = make_icon_submenu(
        app,
        "submenu-clipboard",
        clip_summary,
        &[&clip_bi, &clip_send, &clip_paused],
        icons.clipboard.clone(),
    )?;

    let panic = make_icon_item(
        app,
        "panic",
        "紧急释放控制",
        true,
        icons.panic.clone(),
        Some("Ctrl+Alt+Shift+Escape"),
    )?;

    let sep2 = PredefinedMenuItem::separator(app)?;
    let toggle_hud = CheckMenuItem::with_id(
        app,
        "toggle-hud",
        "切屏浮动提示 (HUD)",
        true,
        state.show_switch_hud.load(Ordering::Relaxed),
        None::<&str>,
    )?;
    let toggle_autostart = CheckMenuItem::with_id(
        app,
        "toggle-autostart",
        "开机静默自启",
        true,
        is_autostart_enabled(app),
        None::<&str>,
    )?;
    let toggle_close_light = CheckMenuItem::with_id(
        app,
        "toggle-close-lightweight",
        "关闭窗口转轻量模式",
        true,
        state.close_to_lightweight.load(Ordering::Relaxed),
        None::<&str>,
    )?;
    let prefs_menu = make_icon_submenu(
        app,
        "submenu-prefs",
        "偏好设置",
        &[&toggle_hud, &toggle_autostart, &toggle_close_light],
        icons.settings.clone(),
    )?;
    let open_receive_dir = make_icon_item(
        app,
        "open-receive-dir",
        "打开接收目录",
        true,
        icons.folder.clone(),
        None,
    )?;

    let sep3 = PredefinedMenuItem::separator(app)?;
    let toggle_mini = make_icon_item(
        app,
        "toggle-mini",
        "轻量控制台",
        true,
        icons.mini.clone(),
        Some("CmdOrCtrl+Shift+M"),
    )?;
    let show = make_icon_item(
        app,
        "show",
        "完整控制面板",
        true,
        icons.window.clone(),
        Some("CmdOrCtrl+Comma"),
    )?;
    let check_update = make_icon_item(
        app,
        "check-update",
        format!("检查更新 · v{}", env!("CARGO_PKG_VERSION")),
        true,
        icons.update.clone(),
        None,
    )?;

    let sep4 = PredefinedMenuItem::separator(app)?;
    let quit = make_icon_item(
        app,
        "quit",
        "退出 MeshDesk",
        true,
        icons.quit.clone(),
        Some("CmdOrCtrl+Q"),
    )?;

    Menu::with_items(
        app,
        &[
            &header,
            &sep1,
            &devices_menu,
            &toggle_kvm,
            &clip_menu,
            &panic,
            &sep2,
            &prefs_menu,
            &open_receive_dir,
            &sep3,
            &toggle_mini,
            &show,
            &check_update,
            &sep4,
            &quit,
        ],
    )
}

fn refresh_tray_icon(app: &AppHandle) {
    let Some(state) = app.try_state::<DesktopState>() else {
        return;
    };
    let active = state.runtime.state_snapshot().kvm_enabled;
    let prev = state.last_tray_active.swap(active, Ordering::Relaxed);
    if prev == active {
        return;
    }
    let Some(tray) = app.tray_by_id("meshdesk-tray") else {
        return;
    };
    #[cfg(target_os = "macos")]
    {
        let icon = if active {
            tauri::include_image!("icons/tray-template.png")
        } else {
            tauri::include_image!("icons/tray-template-paused.png")
        };
        let _ = tray.set_icon_templated(Some(icon));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let icon = if active {
            tauri::include_image!("icons/tray-color.png")
        } else {
            tauri::include_image!("icons/tray-color-paused.png")
        };
        let _ = tray.set_icon(Some(icon));
    }
}

fn refresh_tray_menu(app: &AppHandle) {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        refresh_tray_icon(&handle);
        let Some(state) = handle.try_state::<DesktopState>() else {
            return;
        };
        let next_sig = compute_tray_signature(&handle, &state);
        {
            let mut prev = state
                .last_tray_signature
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if prev.as_ref() == Some(&next_sig) {
                return;
            }
            *prev = Some(next_sig);
        }
        let main_handle = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            if let Some(tray) = main_handle.tray_by_id("meshdesk-tray") {
                if let Ok(menu) = build_tray_menu(&main_handle) {
                    let _ = tray.set_menu(Some(menu));
                }
            }
        });
    });
}

fn handle_tray_menu(app: &AppHandle, id: &str) {
    if let Some(node_id) = id.strip_prefix("focus::") {
        if let Some(state) = app.try_state::<DesktopState>() {
            if state.runtime.focus_node(node_id).is_ok() {
                *state
                    .last_explicit_focus_at
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner()) = Some(Instant::now());
                let events = state
                    .controller(|controller| {
                        controller.focus_node(node_id);
                        controller.take_outbound_routed()
                    })
                    .unwrap_or_default();
                dispatch_outbound_inputs(&state.runtime, events);
                if node_id != state.runtime.local_node_id() {
                    close_mini_window(app);
                }
                refresh_tray_menu(app);
            }
        }
        return;
    }

    if let Some(mode_str) = id.strip_prefix("clip::") {
        let mode = match mode_str {
            "bidirectional" => ClipboardSyncMode::Bidirectional,
            "send_only" => ClipboardSyncMode::SendOnly,
            _ => ClipboardSyncMode::Paused,
        };
        if let Some(state) = app.try_state::<DesktopState>() {
            let local_id = state.runtime.local_node_id();
            let _ = state.runtime.set_clipboard_mode(&local_id, mode);
            refresh_tray_menu(app);
        }
        return;
    }

    match id {
        "toggle-mini" => {
            if is_mini_visible(app) {
                close_mini_window(app);
            } else {
                open_mini_window(app, None);
            }
        }
        "show" => show_main_window(app),
        "lightweight" => enter_lightweight_mode_internal(app, false),
        "toggle-kvm" => {
            if let Some(state) = app.try_state::<DesktopState>() {
                let enabled = !state.runtime.state_snapshot().kvm_enabled;
                let _ = apply_kvm_enabled(&state, enabled);
                refresh_tray_menu(app);
            }
        }
        "panic" => {
            if let Some(state) = app.try_state::<DesktopState>() {
                apply_panic_release(&state);
                refresh_tray_menu(app);
            }
        }
        "toggle-hud" => {
            if let Some(state) = app.try_state::<DesktopState>() {
                let next = !state.show_switch_hud.load(Ordering::Relaxed);
                state.show_switch_hud.store(next, Ordering::Relaxed);
                let _ = state.runtime.set_desktop_preferences(state.current_prefs());
                refresh_tray_menu(app);
            }
        }
        "toggle-close-lightweight" => {
            if let Some(state) = app.try_state::<DesktopState>() {
                let next = !state.close_to_lightweight.load(Ordering::Relaxed);
                state.close_to_lightweight.store(next, Ordering::Relaxed);
                let _ = state.runtime.set_desktop_preferences(state.current_prefs());
                refresh_tray_menu(app);
            }
        }
        "toggle-autostart" => {
            let next = !is_autostart_enabled(app);
            let mgr = app.autolaunch();
            let _ = if next { mgr.enable() } else { mgr.disable() };
            refresh_tray_menu(app);
        }
        "open-receive-dir" => {
            if let Some(state) = app.try_state::<DesktopState>() {
                let dir = state.runtime.receive_dir();
                let _ = std::fs::create_dir_all(&dir);
                let _ = reveal_path_on_host(dir);
            }
        }
        "check-update" => {
            show_main_window_with_target(app, None, None, Some("updates".to_string()));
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
    let handle = app.handle();
    let menu = build_tray_menu(handle)?;

    let mut builder = TrayIconBuilder::with_id("meshdesk-tray")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("MeshDesk")
        .on_menu_event(|app, event| handle_tray_menu(app, event.id().as_ref()))
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } => {
                let app = tray.app_handle();
                if is_mini_visible(app) {
                    close_mini_window(app);
                    return;
                }
                let recently_closed = app
                    .try_state::<DesktopState>()
                    .and_then(|state| {
                        *state
                            .mini_closed_at
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                    })
                    .map(|closed| closed.elapsed() < Duration::from_millis(320))
                    .unwrap_or(false);
                if !recently_closed {
                    open_mini_window(app, Some(rect));
                }
            }
            TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => {
                show_main_window(tray.app_handle());
            }
            _ => {}
        });

    #[cfg(target_os = "macos")]
    {
        builder = builder
            .icon_templated(tauri::include_image!("icons/tray-template.png"))
            .autosave_name("io.meshdesk.app.tray");
    }
    #[cfg(not(target_os = "macos"))]
    {
        builder = builder.icon(tauri::include_image!("icons/tray-color.png"));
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

    #[cfg(target_os = "macos")]
    {
        let args: Vec<String> = std::env::args().collect();
        if args.iter().any(|a| a == "--ui-window") {
            ui_client::run_ui_subprocess();
            return;
        }
        let start_lightweight = args
            .iter()
            .any(|a| a == "--lightweight" || a == "--minimized");
        if ipc_proto::try_wakeup_existing_daemon(!start_lightweight) {
            return;
        }
        daemon::run_macos_daemon(start_lightweight);
        return;
    }

    #[cfg(not(target_os = "macos"))]
    run_legacy_tauri();
}

pub(crate) fn app_context() -> tauri::Context {
    tauri::generate_context!()
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn run_legacy_tauri() {

    #[cfg(target_os = "windows")]
    {
        if std::env::args().any(|arg| arg == "--elevated-relaunch") {
            std::thread::sleep(Duration::from_millis(800));
        } else if platform::is_elevated()
            && platform::handoff_existing_non_elevated_instance("io.meshdesk.app")
        {
            std::thread::sleep(Duration::from_millis(800));
        }
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if argv.iter().any(|arg| arg == "--replace-with-elevated") && !is_process_elevated() {
                if let Some(state) = app.try_state::<DesktopState>() {
                    state.quitting.store(true, Ordering::Relaxed);
                    state.runtime.shutdown();
                }
                app.exit(0);
                return;
            }
            if !argv.iter().any(|arg| arg == "--lightweight" || arg == "--minimized") {
                show_main_window(app);
            }
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--lightweight"]),
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            let start_lightweight = std::env::args()
                .any(|arg| arg == "--lightweight" || arg == "--minimized");

            let runtime = tauri::async_runtime::block_on(MeshRuntime::start(MeshStartOptions::default()))
                .map_err(|error| -> Box<dyn std::error::Error> {
                    error!("failed to start MeshDesk runtime: {error}");
                    error.into()
                })?;

            // Surface local hardware facts into the shared node snapshot.
            runtime.set_local_role(NodeRole::Desktop);
            let displays = platform::detect_displays();
            let elevated = is_process_elevated();
            let accessibility = platform::has_accessibility_permission();
            runtime.update_local_displays(displays, elevated, accessibility);

            let prefs = runtime.desktop_preferences();
            let snapshot = runtime.state_snapshot();
            let controller = match KvmController::new_with_matrix(
                snapshot.local_node_id.clone(),
                snapshot.nodes.clone(),
                snapshot.topology.clone(),
                runtime.get_keymap_config(),
            ) {
                Ok(mut controller) => {
                    controller.set_corner_deadzone_px(prefs.edge_corner_deadzone_px);
                    match controller.start() {
                        Ok(()) => info!(
                            node = %snapshot.local_node_id,
                            accessibility,
                            elevated,
                            "KVM controller started"
                        ),
                        Err(error) => warn!(
                            %error,
                            "KVM capture did not start; grant Accessibility permission (will auto-activate)"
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
                close_to_lightweight: AtomicBool::new(prefs.close_to_lightweight),
                mini_pinned: AtomicBool::new(prefs.mini_pinned),
                edge_corner_deadzone_px: AtomicI32::new(prefs.edge_corner_deadzone_px),
                show_switch_hud: AtomicBool::new(prefs.show_switch_hud),
                hud_seq: AtomicU64::new(0),
                last_tray_active: AtomicBool::new(snapshot.kvm_enabled),
                last_tray_signature: Mutex::new(None),
                last_hud_state: Mutex::new(Some((
                    snapshot.focused_node_id.clone(),
                    snapshot.kvm_enabled,
                ))),
                last_explicit_focus_at: Mutex::new(None),
                mini_opened_at: Mutex::new(None),
                mini_closed_at: Mutex::new(None),
                mini_visible: AtomicBool::new(false),
                mini_ready: AtomicBool::new(false),
                mini_pending_show: AtomicBool::new(false),
                hud_ready: AtomicBool::new(false),
                hud_pending_show: AtomicBool::new(false),
                mini_creating: AtomicBool::new(false),
                main_creating: AtomicBool::new(false),
                hud_creating: AtomicBool::new(false),
                mini_visibility_seq: AtomicU64::new(0),
                main_visibility_seq: AtomicU64::new(0),
                mini_anchor_pos: Mutex::new(None),
                hud_anchor_pos: Mutex::new(None),
                last_hud_payload: Mutex::new(None),
            });
            #[cfg(target_os = "windows")]
            {
                platform::allow_non_elevated_single_instance_wakeup("io.meshdesk.app");
            }
            spawn_runtime_forwarder(app.handle().clone(), runtime.subscribe());
            spawn_kvm_loop(app.handle().clone());
            spawn_env_watcher(app.handle().clone());
            build_tray(app)?;
            if start_lightweight {
                runtime.set_lightweight_mode(true);
                #[cfg(target_os = "macos")]
                {
                    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                }
                if let Some(tray) = app.tray_by_id("meshdesk-tray") {
                    let _ = tray.set_tooltip(Some("MeshDesk · 后台轻量模式 (低内存运行中)"));
                }
                schedule_memory_reclaim(app.handle().clone());
            } else if let Ok(main_win) = create_main_window(app.handle(), "index.html".to_string()) {
                let _ = main_win.show();
                let _ = main_win.set_focus();
            }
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
        .build(app_context())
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
                    enter_lightweight_mode_internal(app, false);
                }
            }
            RunEvent::WindowEvent {
                label,
                event: WindowEvent::CloseRequested { api, .. },
                ..
            } if label == "mini" => {
                let quitting = app
                    .try_state::<DesktopState>()
                    .map(|state| state.quitting.load(Ordering::Relaxed))
                    .unwrap_or(false);
                if !quitting {
                    api.prevent_close();
                    close_mini_window(app);
                }
            }
            RunEvent::WindowEvent {
                label,
                event: WindowEvent::Focused(true),
                ..
            } if label == "main" || label == "mini" => {
                let allow_auto_release = app
                    .try_state::<DesktopState>()
                    .map(|state| {
                        state
                            .last_explicit_focus_at
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                            .map(|at| at.elapsed() > Duration::from_millis(450))
                            .unwrap_or(true)
                    })
                    .unwrap_or(false);
                if allow_auto_release {
                    return_kvm_to_local(app);
                }
            }
            RunEvent::WindowEvent {
                label,
                event: WindowEvent::Focused(false),
                ..
            } if label == "mini" => {
                let should_close = is_mini_visible(app)
                    && app
                        .try_state::<DesktopState>()
                        .map(|state| {
                            if state.mini_pinned.load(Ordering::Relaxed) {
                                return false;
                            }
                            let grace_passed = state
                                .mini_opened_at
                                .lock()
                                .unwrap_or_else(|poison| poison.into_inner())
                                .map(|opened| opened.elapsed() > Duration::from_millis(350))
                                .unwrap_or(true);
                            grace_passed
                        })
                        .unwrap_or(false);
                if should_close {
                    close_mini_window(app);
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
