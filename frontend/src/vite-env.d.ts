/// <reference types="vite/client" />

interface Window {
  /** Set by the Tauri v2 runtime before the webview loads. */
  __TAURI_INTERNALS__?: unknown;
}
