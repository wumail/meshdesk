//! Linux backend.
//!
//! This is intentionally a safe, dependency-free stub: it satisfies the
//! capture/injection traits and provides a `/sys/class/drm` display fallback so
//! MeshDesk builds and runs on headless Linux CI without `/dev/input` or X11
//! privileges. A production build can swap in evdev/libinput and uinput
//! backends behind the same traits.

use std::fs;
use std::path::Path;

use anyhow::Result;
use meshdesk_proto::{DisplayRect, InputEvent};
use parking_lot::Mutex;

use crate::platform::{CapturedInput, InputCapture, InputInjector};

#[derive(Default)]
struct LinuxCaptureState {
    callback: Option<Box<dyn FnMut(CapturedInput) + Send>>,
    running: bool,
    remote: bool,
}

/// Headless-safe capture stub. `start` simply installs the callback.
#[derive(Default)]
pub struct LinuxInputCapture {
    state: Mutex<LinuxCaptureState>,
}

impl LinuxInputCapture {
    pub fn new() -> Self {
        Self::default()
    }
}

impl InputCapture for LinuxInputCapture {
    fn start(&self, cb: Box<dyn FnMut(CapturedInput) + Send>) -> Result<()> {
        let mut state = self.state.lock();
        state.callback = Some(cb);
        state.running = true;
        tracing::info!("linux input capture started (stub backend)");
        Ok(())
    }

    fn set_capture_remote(&self, active: bool) {
        let mut state = self.state.lock();
        state.remote = active;
        tracing::info!(active, "linux input capture remote mode");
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

/// Headless-safe injector stub. Events are logged, not delivered.
#[derive(Default)]
pub struct LinuxInputInjector {
    injected: Mutex<Vec<InputEvent>>,
}

impl LinuxInputInjector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn injected(&self) -> Vec<InputEvent> {
        self.injected.lock().clone()
    }
}

impl InputInjector for LinuxInputInjector {
    fn inject(&self, event: &InputEvent) -> Result<()> {
        tracing::trace!(?event, "linux input injection (stub)");
        self.injected.lock().push(event.clone());
        Ok(())
    }

    fn foreground_app(&self) -> Option<String> {
        None
    }

    fn displays(&self) -> Vec<DisplayRect> {
        detect_displays()
    }
}

/// Discover connected DRM outputs and their preferred modes. Falls back to a
/// single 1920x1080 virtual display in headless containers.
pub fn detect_displays() -> Vec<DisplayRect> {
    let mut found: Vec<(String, u32, u32)> = Vec::new();
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if !is_output_dir(&name, &path) {
                continue;
            }
            let status = fs::read_to_string(path.join("status"))
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            if status != "connected" && status != "enabled" {
                continue;
            }
            if let Some((w, h)) = read_mode(&path) {
                found.push((name, w, h));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));

    if found.is_empty() {
        return vec![DisplayRect {
            id: "drm-fallback".to_string(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale: 1.0,
            primary: true,
        }];
    }

    let mut x = 0i32;
    found
        .into_iter()
        .enumerate()
        .map(|(idx, (name, width, height))| {
            let rect = DisplayRect {
                id: name,
                x,
                y: 0,
                width: width.max(1),
                height: height.max(1),
                scale: 1.0,
                primary: idx == 0,
            };
            x += rect.width as i32;
            rect
        })
        .collect()
}

fn is_output_dir(name: &str, path: &Path) -> bool {
    // Connector directories look like card0-HDMI-A-1 or card0-eDP-1.
    name.starts_with("card") && name.contains('-') && path.is_dir()
}

fn read_mode(path: &Path) -> Option<(u32, u32)> {
    let modes = fs::read_to_string(path.join("modes")).ok()?;
    let first = modes.lines().next()?.trim();
    let (w, h) = first.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displays_are_always_available() {
        let displays = detect_displays();
        assert!(!displays.is_empty());
        assert!(displays.iter().all(|d| d.width > 0 && d.height > 0));
        assert_eq!(displays.iter().filter(|d| d.primary).count().min(1), 1);
    }

    #[test]
    fn stub_traits_work() {
        let capture = LinuxInputCapture::new();
        assert!(!capture.is_running());
        capture
            .start(Box::new(|input| {
                let _ = input;
            }))
            .unwrap();
        assert!(capture.is_running());
        capture.set_capture_remote(true);
        assert!(capture.is_remote_active());
        capture.stop();
        assert!(!capture.is_running());

        let injector = LinuxInputInjector::new();
        injector
            .inject(&InputEvent::MouseMoveRel { dx: 1, dy: 2 })
            .unwrap();
        assert_eq!(injector.injected().len(), 1);
    }
}
