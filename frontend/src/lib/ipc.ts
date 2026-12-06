import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  AuditEvent,
  AuditSource,
  ClipboardItem,
  ClipboardSyncMode,
  CustomTaskSpec,
  CustomTaskStatus,
  FileMeta,
  FileTransferRecord,
  HostTelemetry,
  KeyChord,
  KeyRemapTestResult,
  MeshEventName,
  MeshStateSnapshot,
  NodeId,
  NodeInfo,
  OsKind,
  PairingSessionInfo,
  PtySessionInfo,
  RemapMatrixConfig,
  TopologyConfig,
} from "../types/mesh";
import { MockBackend } from "./mock";

export interface RuntimeStats {
  processRssMb: number;
  lightweightMode: boolean;
  closeToLightweight: boolean;
  miniPinned: boolean;
  autostartEnabled: boolean;
  edgeCornerDeadzonePx: number;
  showSwitchHud: boolean;
  receiveDir: string;
  connectedPeers: number;
}

export interface DesktopPreferencesPatch {
  closeToLightweight?: boolean;
  miniPinned?: boolean;
  edgeCornerDeadzonePx?: number;
  showSwitchHud?: boolean;
}

export interface MainWindowTarget {
  view?: string | null;
  nodeId?: string | null;
  action?: string | null;
}

export const isTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

const mock = new MockBackend();

type Unlisten = () => void;

function mockOn<T>(event: MeshEventName, handler: (payload: T) => void): Unlisten {
  return mock.on(event, handler as (payload: unknown) => void);
}

async function tauriOn<T>(event: MeshEventName, handler: (payload: T) => void): Promise<Unlisten> {
  return listen<T>(event, (message) => handler(message.payload));
}

/**
 * Uniform command surface. Every command name and argument key matches the
 * frozen IPC contract exactly (Tauri v2 camelCase argument keys in JS).
 */
export const api = {
  isTauri,

  // Mesh / pairing / topology -------------------------------------------------
  getMeshState(): Promise<MeshStateSnapshot> {
    return isTauri ? invoke<MeshStateSnapshot>("get_mesh_state") : mock.getMeshState();
  },

  startPairing(): Promise<PairingSessionInfo> {
    return isTauri ? invoke<PairingSessionInfo>("start_pairing") : mock.startPairing();
  },

  joinPeer(addr: string, controlPort: number, pairingCode: string): Promise<NodeInfo> {
    return isTauri
      ? invoke<NodeInfo>("join_peer", { addr, controlPort, pairingCode })
      : mock.joinPeer(addr, controlPort, pairingCode);
  },

  removePeer(nodeId: NodeId): Promise<void> {
    return isTauri ? invoke<void>("remove_peer", { nodeId }) : mock.removePeer(nodeId);
  },

  setNodeIsolation(nodeId: NodeId, isolated: boolean): Promise<void> {
    return isTauri
      ? invoke<void>("set_node_isolation", { nodeId, isolated })
      : mock.setIsolation(nodeId, isolated);
  },

  updateTopology(topology: TopologyConfig): Promise<TopologyConfig> {
    return isTauri
      ? invoke<TopologyConfig>("update_topology", { topology })
      : mock.updateTopology(topology);
  },

  focusNode(nodeId: NodeId): Promise<void> {
    return isTauri ? invoke<void>("focus_node", { nodeId }) : mock.focusNode(nodeId);
  },

  toggleKvmEnabled(enabled: boolean): Promise<boolean> {
    return isTauri
      ? invoke<boolean>("toggle_kvm_enabled", { enabled })
      : mock.toggleKvmEnabled(enabled);
  },

  triggerPanicRelease(): Promise<void> {
    return isTauri ? invoke<void>("trigger_panic_release") : mock.triggerPanicRelease();
  },

  setNodeScrollInvert(nodeId: NodeId, invert: boolean): Promise<void> {
    return isTauri
      ? invoke<void>("set_node_scroll_invert", { nodeId, invert })
      : mock.setNodeScrollInvert(nodeId, invert);
  },

  // Keymap --------------------------------------------------------------------
  getKeymapConfig(): Promise<RemapMatrixConfig> {
    return isTauri ? invoke<RemapMatrixConfig>("get_keymap_config") : mock.getKeymapConfig();
  },

  saveKeymapConfig(config: RemapMatrixConfig): Promise<RemapMatrixConfig> {
    return isTauri
      ? invoke<RemapMatrixConfig>("save_keymap_config", { config })
      : mock.saveKeymapConfig(config);
  },

  testKeyRemap(
    sourceOs: OsKind,
    targetOs: OsKind,
    targetNodeId: NodeId | null,
    foregroundApp: string | null,
    chord: KeyChord,
  ): Promise<KeyRemapTestResult> {
    return isTauri
      ? invoke<KeyRemapTestResult>("test_key_remap", {
          sourceOs,
          targetOs,
          targetNodeId,
          foregroundApp,
          chord,
        })
      : mock.testKeyRemap(sourceOs, targetOs, targetNodeId, foregroundApp, chord);
  },

  // Clipboard & file transfer --------------------------------------------------
  setClipboardMode(nodeId: NodeId, mode: ClipboardSyncMode): Promise<void> {
    return isTauri
      ? invoke<void>("set_clipboard_mode", { nodeId, mode })
      : mock.setClipboardMode(nodeId, mode);
  },

  pushClipboardItem(text: string): Promise<ClipboardItem> {
    return isTauri
      ? invoke<ClipboardItem>("push_clipboard_item", { text })
      : mock.pushClipboardItem(text);
  },

  sendFiles(
    targetNodes: NodeId[],
    filePaths: string[],
    meta?: FileMeta[],
  ): Promise<FileTransferRecord[]> {
    return isTauri
      ? invoke<FileTransferRecord[]>("send_files", { targetNodes, filePaths })
      : mock.sendFiles(targetNodes, filePaths, meta);
  },

  // PTY & custom tasks ---------------------------------------------------------
  ptyOpen(
    nodeId: NodeId,
    title: string | null,
    cols: number,
    rows: number,
  ): Promise<PtySessionInfo> {
    return isTauri
      ? invoke<PtySessionInfo>("pty_open", { nodeId, title, cols, rows })
      : mock.ptyOpen(nodeId, title, cols, rows);
  },

  ptyWrite(sessionId: string, dataBase64: string): Promise<void> {
    return isTauri
      ? invoke<void>("pty_write", { sessionId, dataBase64 })
      : mock.ptyWrite(sessionId, dataBase64);
  },

  ptyResize(sessionId: string, cols: number, rows: number): Promise<void> {
    return isTauri
      ? invoke<void>("pty_resize", { sessionId, cols, rows })
      : mock.ptyResize(sessionId, cols, rows);
  },

  ptyClose(sessionId: string): Promise<void> {
    return isTauri ? invoke<void>("pty_close", { sessionId }) : mock.ptyClose(sessionId);
  },

  saveCustomTask(spec: CustomTaskSpec): Promise<CustomTaskSpec> {
    return isTauri
      ? invoke<CustomTaskSpec>("save_custom_task", { spec })
      : mock.saveCustomTask(spec);
  },

  deleteCustomTask(taskId: string): Promise<void> {
    return isTauri
      ? invoke<void>("delete_custom_task", { taskId })
      : mock.deleteCustomTask(taskId);
  },

  runCustomTask(taskId: string): Promise<CustomTaskStatus> {
    return isTauri
      ? invoke<CustomTaskStatus>("run_custom_task", { taskId })
      : mock.runCustomTask(taskId);
  },

  stopCustomTask(taskId: string): Promise<CustomTaskStatus> {
    return isTauri
      ? invoke<CustomTaskStatus>("stop_custom_task", { taskId })
      : mock.stopCustomTask(taskId);
  },

  // Audit & services -----------------------------------------------------------
  getAuditEvents(
    nodeId: NodeId | null,
    source: AuditSource | null,
    limit: number | null,
  ): Promise<AuditEvent[]> {
    return isTauri
      ? invoke<AuditEvent[]>("get_audit_events", { nodeId, source, limit })
      : mock.getAuditEvents(nodeId, source, limit);
  },

  clearAuditEvents(): Promise<void> {
    return isTauri ? invoke<void>("clear_audit_events") : mock.clearAuditEvents();
  },

  toggleNodeSshd(nodeId: NodeId, enable: boolean): Promise<void> {
    return isTauri
      ? invoke<void>("toggle_node_sshd", { nodeId, enable })
      : mock.toggleNodeSshd(nodeId, enable);
  },

  // Runtime & lightweight background mode --------------------------------------
  enterLightweightMode(showMini = true): Promise<void> {
    return isTauri
      ? invoke<void>("enter_lightweight_mode", { showMini })
      : mock.enterLightweightMode(showMini);
  },

  openMainWindow(target?: MainWindowTarget): Promise<void> {
    return isTauri
      ? invoke<void>("open_main_window", {
          view: target?.view ?? null,
          nodeId: target?.nodeId ?? null,
          action: target?.action ?? null,
        })
      : mock.openMainWindow(target);
  },

  dismissMiniWindow(): Promise<void> {
    return isTauri ? invoke<void>("dismiss_mini_window") : mock.dismissMiniWindow();
  },

  miniReady(): Promise<void> {
    return isTauri ? invoke<void>("mini_ready") : Promise.resolve();
  },

  hudReady(): Promise<void> {
    return isTauri ? invoke<void>("hud_ready") : Promise.resolve();
  },

  setMiniPinned(pinned: boolean): Promise<boolean> {
    return isTauri
      ? invoke<boolean>("set_mini_pinned", { pinned })
      : mock.setMiniPinned(pinned);
  },

  quitApp(): Promise<void> {
    return isTauri ? invoke<void>("quit_app") : mock.quitApp();
  },

  getRuntimeStats(): Promise<RuntimeStats> {
    return isTauri ? invoke<RuntimeStats>("get_runtime_stats") : mock.getRuntimeStats();
  },

  setCloseToLightweight(enabled: boolean): Promise<boolean> {
    return isTauri
      ? invoke<boolean>("set_close_to_lightweight", { enabled })
      : mock.setCloseToLightweight(enabled);
  },

  setAutostartEnabled(enabled: boolean): Promise<boolean> {
    return isTauri
      ? invoke<boolean>("set_autostart_enabled", { enabled })
      : mock.setAutostartEnabled(enabled);
  },

  setDesktopPreferences(patch: DesktopPreferencesPatch): Promise<RuntimeStats> {
    return isTauri
      ? invoke<RuntimeStats>("set_desktop_preferences", {
          closeToLightweight: patch.closeToLightweight ?? null,
          miniPinned: patch.miniPinned ?? null,
          edgeCornerDeadzonePx: patch.edgeCornerDeadzonePx ?? null,
          showSwitchHud: patch.showSwitchHud ?? null,
        })
      : mock.setDesktopPreferences(patch);
  },

  openAccessibilitySettings(): Promise<void> {
    return isTauri
      ? invoke<void>("open_accessibility_settings")
      : mock.openAccessibilitySettings();
  },

  relaunchAsAdmin(): Promise<void> {
    return isTauri ? invoke<void>("relaunch_as_admin") : mock.relaunchAsAdmin();
  },

  revealPath(path?: string | null): Promise<void> {
    return isTauri
      ? invoke<void>("reveal_path", { path: path ?? null })
      : mock.revealPath(path);
  },

  // Events ---------------------------------------------------------------------
  async onEvent<T>(event: MeshEventName, handler: (payload: T) => void): Promise<Unlisten> {
    return isTauri ? tauriOn(event, handler) : mockOn(event, handler);
  },

  async onTelemetry(handler: (payload: HostTelemetry) => void): Promise<Unlisten> {
    return this.onEvent<HostTelemetry>("mesh:telemetry", handler);
  },
};

/**
 * Tauri v2 webview drag-drop. In a normal browser this is a no-op and the page
 * uses HTML5 drop events + a file input instead.
 */
export interface WebviewDragDropPayload {
  type: "enter" | "over" | "drop" | "leave";
  paths?: string[];
  position?: { x: number; y: number };
}

export async function listenFileDropEvents(
  callback: (event: WebviewDragDropPayload) => void,
): Promise<Unlisten> {
  if (!isTauri) return () => {};
  try {
    const { getCurrentWebview } = await import("@tauri-apps/api/webview");
    return await getCurrentWebview().onDragDropEvent((event) => {
      const payload = event.payload;
      const dpr = window.devicePixelRatio || 1;
      if (payload.type === "enter") {
        callback({
          type: "enter",
          paths: payload.paths,
          position: { x: payload.position.x / dpr, y: payload.position.y / dpr },
        });
      } else if (payload.type === "over") {
        callback({
          type: "over",
          position: { x: payload.position.x / dpr, y: payload.position.y / dpr },
        });
      } else if (payload.type === "drop") {
        callback({
          type: "drop",
          paths: payload.paths,
          position: { x: payload.position.x / dpr, y: payload.position.y / dpr },
        });
      } else {
        callback({ type: "leave" });
      }
    });
  } catch (error) {
    console.warn("[meshdesk] webview drag-drop unavailable", error);
    return () => {};
  }
}

export async function listenFileDrop(
  callback: (paths: string[]) => void,
): Promise<Unlisten> {
  return listenFileDropEvents((event) => {
    if (event.type === "drop" && event.paths) {
      callback(event.paths);
    }
  });
}

export { mock as mockBackend };
