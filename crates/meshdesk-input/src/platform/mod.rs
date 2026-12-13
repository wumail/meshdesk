//! Platform capture/injection boundary.
//!
//! The traits here are deliberately small and object-safe so `src-tauri` can
//! own a boxed platform backend while the remap/topology/controller logic
//! remains portable and fully unit-testable.

use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use meshdesk_proto::{DisplayRect, InputEvent, ModifierMask, OsKind};
use parking_lot::Mutex;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

/// A platform event captured before remapping. `event` already uses logical
/// keys and a device-independent modifier mask.
#[derive(Debug, Clone, PartialEq)]
pub struct CapturedInput {
    pub event: InputEvent,
    pub foreground_app: Option<String>,
    pub timestamp_ms: u64,
    /// Present for local-mode edge-probe pointer events so the controller can
    /// detect when the local cursor pushes across an outer screen edge.
    pub local_cursor: Option<(i32, i32)>,
}

impl CapturedInput {
    pub fn new(event: InputEvent) -> Self {
        Self {
            event,
            foreground_app: None,
            timestamp_ms: now_millis(),
            local_cursor: None,
        }
    }

    pub fn with_app(mut self, app: Option<String>) -> Self {
        self.foreground_app = app;
        self
    }

    pub fn raw(event: InputEvent, foreground_app: Option<String>) -> Self {
        Self {
            event,
            foreground_app,
            timestamp_ms: now_millis(),
            local_cursor: None,
        }
    }

    /// Construct a local-mode pointer sample for edge-crossing detection.
    pub fn local_move(x: i32, y: i32, dx: i32, dy: i32) -> Self {
        Self {
            event: InputEvent::MouseMoveRel { dx, dy },
            foreground_app: None,
            timestamp_ms: now_millis(),
            local_cursor: Some((x, y)),
        }
    }
}

pub fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// OS-level input capture. Implementations run their own thread/run loop as
/// needed; `start` returns once capture is live (or fails to start).
pub trait InputCapture: Send {
    fn start(&self, cb: Box<dyn FnMut(CapturedInput) + Send>) -> Result<()>;
    /// When active, local delivery is suppressed and events should be routed
    /// to the remote node. Implementations must always keep the panic hotkey
    /// working.
    fn set_capture_remote(&self, active: bool);
    /// Bitmask (`1 << slot` for slots `1..=9`) of active `Opt/Alt+1..9` focus slots.
    fn set_hotkey_slot_mask(&self, _mask: u16) {}
    /// Enable lossless macOS raw `CGEvent` passthrough when the focused remote
    /// peer is a compatible macOS host.
    ///
    /// - `gestures`: forward trackpad gesture/touch/pressure events raw.
    /// - `raw_continuous_scroll`: forward continuous phased trackpad scroll
    ///   events raw (disabled if the active profile requests `scroll_invert`).
    fn set_mac_raw_passthrough(&self, _gestures: bool, _raw_continuous_scroll: bool) {}
    /// Warp the local OS cursor to `(x, y)` (used when returning from remote).
    fn set_local_cursor_pos(&self, _x: i32, _y: i32) {}
    fn stop(&self);
    fn is_running(&self) -> bool {
        false
    }
    fn is_remote_active(&self) -> bool {
        false
    }
}

/// OS-level event injection, display enumeration and foreground-app lookup.
pub trait InputInjector: Send + Sync {
    fn inject(&self, event: &InputEvent) -> Result<()>;
    fn foreground_app(&self) -> Option<String>;
    fn displays(&self) -> Vec<DisplayRect>;
}

/// Host permission/elevation summary surfaced in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformCapabilities {
    pub os: OsKind,
    pub accessibility: bool,
    pub elevated: bool,
}

/// The OS this binary is compiled for.
pub const fn local_os() -> OsKind {
    #[cfg(target_os = "macos")]
    {
        OsKind::MacOs
    }
    #[cfg(target_os = "windows")]
    {
        OsKind::Windows
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        OsKind::Linux
    }
}

/// Whether the process has the platform's input-monitoring permission.
pub fn has_accessibility_permission() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::has_accessibility_permission()
    }
    #[cfg(target_os = "windows")]
    {
        true
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        false
    }
}

/// Prompt the OS Accessibility dialog when supported (macOS).
pub fn request_accessibility_permission() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::request_accessibility_permission()
    }
    #[cfg(not(target_os = "macos"))]
    {
        has_accessibility_permission()
    }
}

/// Relaunch elevated as Administrator on Windows.
pub fn relaunch_as_admin() -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        windows::relaunch_as_admin()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err(anyhow::anyhow!("Administrator relaunch is only needed on Windows"))
    }
}

/// When starting elevated on Windows, ask any existing non-elevated instance to exit cleanly.
pub fn handoff_existing_non_elevated_instance(identifier: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        windows::handoff_existing_non_elevated_instance(identifier)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = identifier;
        false
    }
}

/// Allow non-elevated launches to wake an elevated Windows background instance
/// through `tauri_plugin_single_instance`'s `WM_COPYDATA` window.
pub fn allow_non_elevated_single_instance_wakeup(identifier: &str) {
    #[cfg(target_os = "windows")]
    {
        windows::allow_non_elevated_single_instance_wakeup(identifier);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = identifier;
    }
}

/// Whether the process is running elevated (Windows) / trusted for
/// accessibility (macOS).
pub fn is_elevated() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows::is_elevated()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Enumerate active displays in virtual-canvas coordinates.
pub fn detect_displays() -> Vec<DisplayRect> {
    #[cfg(target_os = "macos")]
    {
        macos::detect_displays()
    }
    #[cfg(target_os = "windows")]
    {
        windows::detect_displays()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        linux::detect_displays()
    }
}

pub fn capabilities() -> PlatformCapabilities {
    PlatformCapabilities {
        os: local_os(),
        accessibility: has_accessibility_permission(),
        elevated: is_elevated(),
    }
}

/// Create the native capture backend.
pub fn default_capture() -> Result<Box<dyn InputCapture>> {
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(macos::MacInputCapture::new()?))
    }
    #[cfg(target_os = "windows")]
    {
        Ok(Box::new(windows::WindowsInputCapture::new()?))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Ok(Box::new(linux::LinuxInputCapture::new()))
    }
}

/// Create the native injection backend.
pub fn default_injector() -> Result<Box<dyn InputInjector>> {
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(macos::MacInputInjector::new()?))
    }
    #[cfg(target_os = "windows")]
    {
        Ok(Box::new(windows::WindowsInputInjector::new()?))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Ok(Box::new(linux::LinuxInputInjector::new()))
    }
}

/// Alias for [`default_capture`].
pub fn create_capture() -> Result<Box<dyn InputCapture>> {
    default_capture()
}

/// Alias for [`default_injector`].
pub fn create_injector() -> Result<Box<dyn InputInjector>> {
    default_injector()
}

// ---------------------------------------------------------------------------
// Test / headless backends
// ---------------------------------------------------------------------------

/// No-op capture used by tests and headless hosts.
#[derive(Default)]
pub struct NullCapture {
    state: Mutex<NullCaptureState>,
}

#[derive(Default)]
struct NullCaptureState {
    callback: Option<Box<dyn FnMut(CapturedInput) + Send>>,
    running: bool,
    remote: bool,
}

impl NullCapture {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a synthetic captured event to the installed callback (tests).
    pub fn emit(&self, input: CapturedInput) -> bool {
        let mut state = self.state.lock();
        if let Some(cb) = state.callback.as_mut() {
            cb(input);
            true
        } else {
            false
        }
    }
}

impl InputCapture for NullCapture {
    fn start(&self, cb: Box<dyn FnMut(CapturedInput) + Send>) -> Result<()> {
        let mut state = self.state.lock();
        state.callback = Some(cb);
        state.running = true;
        Ok(())
    }

    fn set_capture_remote(&self, active: bool) {
        self.state.lock().remote = active;
    }

    fn stop(&self) {
        let mut state = self.state.lock();
        state.callback = None;
        state.running = false;
        state.remote = false;
    }

    fn is_running(&self) -> bool {
        self.state.lock().running
    }

    fn is_remote_active(&self) -> bool {
        self.state.lock().remote
    }
}

/// No-op injector that records calls, useful in tests and on headless CI.
#[derive(Default)]
pub struct NullInjector {
    events: Mutex<Vec<InputEvent>>,
    remote_active: AtomicBool,
}

impl NullInjector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn injected(&self) -> Vec<InputEvent> {
        self.events.lock().clone()
    }

    pub fn clear(&self) {
        self.events.lock().clear();
    }

    pub fn set_remote_active(&self, active: bool) {
        self.remote_active.store(active, Ordering::SeqCst);
    }
}

impl InputInjector for NullInjector {
    fn inject(&self, event: &InputEvent) -> Result<()> {
        self.events.lock().push(event.clone());
        Ok(())
    }

    fn foreground_app(&self) -> Option<String> {
        None
    }

    fn displays(&self) -> Vec<DisplayRect> {
        vec![DisplayRect {
            id: "null-display".to_string(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale: 1.0,
            primary: true,
        }]
    }
}

/// Convenience for building a key event.
pub fn key_event(key: meshdesk_proto::LogicalKey, down: bool, mods: ModifierMask) -> InputEvent {
    InputEvent::Key { key, down, mods }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meshdesk_proto::LogicalKey;

    #[test]
    fn null_backends_satisfy_traits() {
        let capture = NullCapture::new();
        let received = std::sync::Arc::new(Mutex::new(Vec::new()));
        let sink = received.clone();
        capture
            .start(Box::new(move |input| sink.lock().push(input)))
            .unwrap();
        assert!(capture.is_running());
        capture.set_capture_remote(true);
        assert!(capture.is_remote_active());
        assert!(capture.emit(CapturedInput::new(key_event(
            LogicalKey::A,
            true,
            ModifierMask::EMPTY
        ))));
        assert_eq!(received.lock().len(), 1);
        capture.stop();
        assert!(!capture.is_running());

        let injector = NullInjector::new();
        injector
            .inject(&key_event(LogicalKey::B, false, ModifierMask::EMPTY))
            .unwrap();
        assert_eq!(injector.injected().len(), 1);
        assert_eq!(injector.displays().len(), 1);
    }

    #[test]
    fn local_os_matches_target_cfg() {
        #[cfg(target_os = "macos")]
        assert_eq!(local_os(), OsKind::MacOs);
        #[cfg(target_os = "windows")]
        assert_eq!(local_os(), OsKind::Windows);
        #[cfg(target_os = "linux")]
        assert_eq!(local_os(), OsKind::Linux);
    }
}
