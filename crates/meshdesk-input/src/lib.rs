//! MeshDesk input plane: logical keymaps, cross-OS shortcut matrix remapping,
//! virtual-canvas topology routing, stuck-key safety and platform capture /
//! injection backends.
//!
//! The public entry point for `src-tauri` is [`KvmController`].

pub use meshdesk_proto;

pub mod controller;
pub mod keymap;
pub mod platform;
pub mod remap;
pub mod topology;

pub use controller::{KvmController, OutboundInput};
pub use keymap::{
    linux_keycode_to_logical, logical_to_linux_keycode, logical_to_mac_keycode, logical_to_win,
    logical_to_win_scan, logical_to_win_vk, mac_flags_to_modifiers, mac_flags_to_mods,
    mac_keycode_to_logical, modifiers_to_mac_flags, mods_to_mac_flags, win_translate, CGEventFlags,
    CGKeyCode, WinKeyCode, ALL_LOGICAL_KEYS,
};
pub use platform::{
    allow_non_elevated_single_instance_wakeup, capabilities, create_capture, create_injector,
    default_capture, default_injector, detect_displays, handoff_existing_non_elevated_instance,
    has_accessibility_permission, is_elevated, local_os, relaunch_as_admin,
    request_accessibility_permission, CapturedInput, InputCapture, InputInjector, NullCapture,
    NullInjector, PlatformCapabilities,
};
pub use remap::{
    default_matrix_config, hotkey_slot_from_key, is_panic_hotkey, swap_modifiers, RemapEngine,
    StuckKeyGuard, TERMINAL_APP_FILTER,
};
pub use topology::{CanvasRect, StepResult, TopologyRouter};
