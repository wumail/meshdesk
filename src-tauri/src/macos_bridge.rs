//! Safe Rust FFI wrapper around `native/macos_native.m` (macOS only).

#![cfg(target_os = "macos")]

use serde::Serialize;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::sync::OnceLock;
use tokio::sync::mpsc::UnboundedSender;

type MeshActionCallback = extern "C" fn(*const c_char);

extern "C" {
    fn mesh_native_init(
        tray_active_png: *const u8,
        tray_active_len: usize,
        tray_paused_png: *const u8,
        tray_paused_len: usize,
        app_icon_png: *const u8,
        app_icon_len: usize,
        cb: MeshActionCallback,
    );
    fn mesh_native_run_loop();
    fn mesh_native_stop_loop();
    fn mesh_native_update_state(state_json: *const c_char);
    fn mesh_native_show_hud(hud_json: *const c_char);
    fn mesh_native_show_mini();
    fn mesh_native_hide_mini();
    fn mesh_native_toast(message: *const c_char, is_error: c_int);
}

static ACTION_TX: OnceLock<UnboundedSender<String>> = OnceLock::new();

extern "C" fn on_native_action(ptr: *const c_char) {
    if ptr.is_null() {
        return;
    }
    let Ok(s) = unsafe { CStr::from_ptr(ptr) }.to_str() else {
        return;
    };
    if let Some(tx) = ACTION_TX.get() {
        let _ = tx.send(s.to_string());
    }
}

pub fn init(action_tx: UnboundedSender<String>) {
    let _ = ACTION_TX.set(action_tx);
    let tray_active: &[u8] = include_bytes!("../icons/tray-template.png");
    let tray_paused: &[u8] = include_bytes!("../icons/tray-template-paused.png");
    let app_icon: &[u8] = include_bytes!("../icons/128x128.png");
    unsafe {
        mesh_native_init(
            tray_active.as_ptr(),
            tray_active.len(),
            tray_paused.as_ptr(),
            tray_paused.len(),
            app_icon.as_ptr(),
            app_icon.len(),
            on_native_action,
        );
    }
}

pub fn run_loop() {
    unsafe {
        mesh_native_run_loop();
    }
}

pub fn stop_loop() {
    unsafe {
        mesh_native_stop_loop();
    }
}

pub fn update_state<T: Serialize>(state: &T) {
    let Ok(json) = serde_json::to_string(state) else {
        return;
    };
    if let Ok(cstr) = CString::new(json) {
        unsafe {
            mesh_native_update_state(cstr.as_ptr());
        }
    }
}

pub fn show_hud<T: Serialize>(payload: &T) {
    let Ok(json) = serde_json::to_string(payload) else {
        return;
    };
    if let Ok(cstr) = CString::new(json) {
        unsafe {
            mesh_native_show_hud(cstr.as_ptr());
        }
    }
}

pub fn show_mini() {
    unsafe {
        mesh_native_show_mini();
    }
}

pub fn hide_mini() {
    unsafe {
        mesh_native_hide_mini();
    }
}

pub fn toast(message: &str, is_error: bool) {
    if let Ok(cstr) = CString::new(message) {
        unsafe {
            mesh_native_toast(cstr.as_ptr(), if is_error { 1 } else { 0 });
        }
    }
}
