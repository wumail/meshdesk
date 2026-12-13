//! `KvmController` glues the topology router, remap engine, stuck-key guard,
//! platform capture and platform injector together for `src-tauri`.
//!
//! Capture runs on the platform thread and pushes into a bounded-by-lifetime
//! `mpsc` channel. `poll()` drains it on the controller thread, so callbacks
//! never need to re-enter controller state and no lock is held while platform
//! APIs run.

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use anyhow::Result;
use meshdesk_proto::{
    DisplayRect, InputDatagram, InputEvent, KeyChord, LogicalKey, ModifierMask, NodeId, NodeInfo,
    OsKind, PeerStatus, RemapMatrixConfig, RemapTarget, TopologyConfig,
};
use parking_lot::Mutex;

use crate::platform::{self, CapturedInput, InputCapture, InputInjector};
use crate::remap::{default_matrix_config, is_panic_hotkey, RemapEngine, StuckKeyGuard};
use crate::topology::{StepResult, TopologyRouter};

const REMOTE_ECHO_GUARD: Duration = Duration::from_millis(750);
const LOCAL_EDGE_REENTRY_COOLDOWN: Duration = Duration::from_millis(280);

/// One remapped outbound event together with the exact peer node ID that
/// should receive it (ensuring `ReleaseAll`/`LeaveFocus` go to the previous
/// target even when focus has already moved back to local or another peer).
#[derive(Debug, Clone, PartialEq)]
pub struct OutboundInput {
    pub target_node_id: NodeId,
    pub event: InputEvent,
}

/// High-level KVM orchestration facade.
pub struct KvmController {
    router: TopologyRouter,
    remap: RemapEngine,
    guard: StuckKeyGuard,
    capture: Box<dyn InputCapture>,
    injector: Box<dyn InputInjector>,
    local_os: OsKind,
    kvm_enabled: bool,
    scroll_invert: bool,
    tx: Option<Sender<CapturedInput>>,
    rx: Option<Receiver<CapturedInput>>,
    outbound: Vec<OutboundInput>,
    last_remote_input: Mutex<Option<Instant>>,
    step_rem_x: f32,
    step_rem_y: f32,
    last_edge_switch_at: Option<Instant>,
}

impl KvmController {
    /// Build a controller with the native platform backends.
    pub fn new(
        local_node_id: NodeId,
        nodes: Vec<NodeInfo>,
        topology: TopologyConfig,
    ) -> Result<Self> {
        Self::new_with_matrix(local_node_id, nodes, topology, default_matrix_config())
    }

    pub fn new_with_matrix(
        local_node_id: NodeId,
        nodes: Vec<NodeInfo>,
        topology: TopologyConfig,
        matrix: RemapMatrixConfig,
    ) -> Result<Self> {
        let local_os = platform::local_os();
        let capture = platform::default_capture()?;
        let injector = platform::default_injector()?;
        Ok(Self::with_platform(
            local_node_id,
            local_os,
            nodes,
            topology,
            matrix,
            capture,
            injector,
        ))
    }

    /// Construct with explicit backends (used by tests and alternate hosts).
    pub fn with_platform(
        local_node_id: NodeId,
        local_os: OsKind,
        nodes: Vec<NodeInfo>,
        topology: TopologyConfig,
        matrix: RemapMatrixConfig,
        capture: Box<dyn InputCapture>,
        injector: Box<dyn InputInjector>,
    ) -> Self {
        let router = TopologyRouter::new(local_node_id, nodes, topology);
        let remap = RemapEngine::new(matrix);
        let mut controller = Self {
            router,
            remap,
            guard: StuckKeyGuard::new(),
            capture,
            injector,
            local_os,
            kvm_enabled: true,
            scroll_invert: false,
            tx: None,
            rx: None,
            outbound: Vec::new(),
            last_remote_input: Mutex::new(None),
            step_rem_x: 0.0,
            step_rem_y: 0.0,
            last_edge_switch_at: None,
        };
        controller.refresh_focus_runtime();
        controller
    }

    pub fn router(&self) -> &TopologyRouter {
        &self.router
    }

    pub fn router_mut(&mut self) -> &mut TopologyRouter {
        &mut self.router
    }

    pub fn remap(&self) -> &RemapEngine {
        &self.remap
    }

    pub fn guard(&self) -> &StuckKeyGuard {
        &self.guard
    }

    pub fn local_os(&self) -> OsKind {
        self.local_os
    }

    pub fn kvm_enabled(&self) -> bool {
        self.kvm_enabled
    }

    pub fn scroll_invert(&self) -> bool {
        self.scroll_invert
    }

    pub fn is_remote_focused(&self) -> bool {
        self.kvm_enabled
            && !self.router.is_local_focused()
            && self
                .router
                .focused_node()
                .map(|n| n.status == PeerStatus::Online)
                .unwrap_or(false)
    }

    pub fn is_remote_capture_active(&self) -> bool {
        self.capture.is_remote_active()
    }

    pub fn is_capture_running(&self) -> bool {
        self.capture.is_running()
    }

    pub fn set_corner_deadzone_px(&mut self, px: i32) {
        self.router.set_corner_deadzone_px(px);
    }

    pub fn set_matrix_config(&mut self, matrix: RemapMatrixConfig) {
        self.remap.set_config(matrix);
        self.refresh_scroll_invert();
        self.refresh_mac_raw_passthrough();
    }

    pub fn set_nodes(&mut self, nodes: Vec<NodeInfo>) {
        self.router.set_nodes(nodes);
        self.refresh_focus_runtime();
    }

    pub fn set_topology(&mut self, topology: TopologyConfig) {
        self.router.set_config(topology);
        self.refresh_focus_runtime();
    }

    /// Start native capture. Captured events are queued for [`Self::poll`].
    pub fn start(&mut self) -> Result<()> {
        if self.rx.is_some() {
            return Err(anyhow::anyhow!("KVM controller capture already started"));
        }
        let (tx, rx) = mpsc::channel();
        let callback_tx = tx.clone();
        self.capture.start(Box::new(move |input| {
            let _ = callback_tx.send(input);
        }))?;
        self.tx = Some(tx);
        self.rx = Some(rx);
        Ok(())
    }

    pub fn stop(&mut self) {
        self.capture.stop();
        self.tx = None;
        self.rx = None;
        self.guard.clear();
        self.outbound.clear();
    }

    pub fn is_started(&self) -> bool {
        self.rx.is_some()
    }

    /// Drain queued platform events, remap them and return the events that
    /// should be sent to the currently focused remote node.
    pub fn poll(&mut self) -> Vec<InputEvent> {
        self.poll_routed()
            .into_iter()
            .map(|item| item.event)
            .collect()
    }

    /// Drain queued platform events with explicit target attribution per event.
    pub fn poll_routed(&mut self) -> Vec<OutboundInput> {
        let mut queued = Vec::new();
        if let Some(rx) = &self.rx {
            while let Ok(input) = rx.try_recv() {
                queued.push(input);
            }
        }
        let mut all = Vec::with_capacity(queued.len());
        for input in queued {
            all.extend(self.handle_captured_routed(input));
        }
        all
    }

    /// Process one captured event. Returns outbound events for the focused
    /// remote node (empty when local focus is active).
    pub fn handle_captured(&mut self, input: CapturedInput) -> Vec<InputEvent> {
        self.handle_captured_routed(input)
            .into_iter()
            .map(|item| item.event)
            .collect()
    }

    /// Process one captured event, returning target-attributed outbound items.
    pub fn handle_captured_routed(&mut self, input: CapturedInput) -> Vec<OutboundInput> {
        self.outbound.clear();
        if let (Some((lx, ly)), InputEvent::MouseMoveRel { dx, dy }) =
            (input.local_cursor, &input.event)
        {
            let suppressed_by_remote = self
                .last_remote_input
                .lock()
                .map(|at| at.elapsed() < REMOTE_ECHO_GUARD)
                .unwrap_or(false);
            let suppressed_by_cooldown = self
                .last_edge_switch_at
                .map(|at| at.elapsed() < LOCAL_EDGE_REENTRY_COOLDOWN)
                .unwrap_or(false);
            if !suppressed_by_remote
                && !suppressed_by_cooldown
                && self.kvm_enabled
                && self.router.is_local_focused()
            {
                let step = self.router.handle_local_cursor(lx, ly, *dx, *dy);
                if step.changed {
                    self.last_edge_switch_at = Some(Instant::now());
                    self.step_rem_x = 0.0;
                    self.step_rem_y = 0.0;
                    self.refresh_focus_runtime();
                    if let (Some(edge), Some(norm_pos)) = (step.crossed_edge, step.norm_pos) {
                        self.push_outbound(
                            step.focused_node_id,
                            InputEvent::EnterEdge { edge, norm_pos },
                        );
                    }
                }
            }
            return std::mem::take(&mut self.outbound);
        }
        let app = input.foreground_app.clone();
        match input.event.clone() {
            InputEvent::Key { key, down, mods } => {
                self.handle_key(key, down, mods, app.as_deref());
            }
            InputEvent::MouseMoveRel { dx, dy } => self.handle_mouse_move_rel(dx, dy),
            InputEvent::MouseMoveAbs { nx, ny } => {
                if self.is_remote_focused() {
                    let target = self.router.focused_node_id().to_string();
                    self.push_outbound(target, InputEvent::MouseMoveAbs { nx, ny });
                }
            }
            InputEvent::MouseButton { button, down } => {
                if self.is_remote_focused() {
                    let target = self.router.focused_node_id().to_string();
                    self.push_outbound(target, InputEvent::MouseButton { button, down });
                }
            }
            InputEvent::MouseScroll { dx, dy, pixel } => {
                if self.is_remote_focused() {
                    let dy = if self.scroll_invert { -dy } else { dy };
                    let dx = if self.scroll_invert { -dx } else { dx };
                    if dx != 0 || dy != 0 {
                        let target = self.router.focused_node_id().to_string();
                        self.push_outbound(target, InputEvent::MouseScroll { dx, dy, pixel });
                    }
                }
            }
            InputEvent::MacRawEvent {
                event_type,
                data_base64,
            } => {
                if self.is_remote_focused() {
                    if let Some(node) = self.router.focused_node() {
                        if node.os == OsKind::MacOs && node.supports_mac_raw_events {
                            let target = node.node_id.clone();
                            self.push_outbound(
                                target,
                                InputEvent::MacRawEvent {
                                    event_type,
                                    data_base64,
                                },
                            );
                        }
                    }
                }
            }
            InputEvent::ReleaseAll => self.append_panic_release(true),
            InputEvent::LeaveFocus => {
                let old_target = self.router.focused_node_id().to_string();
                let was_remote = self.is_remote_focused();
                if was_remote {
                    self.append_release_active_to(&old_target);
                    self.push_outbound(old_target, InputEvent::LeaveFocus);
                }
                if self.capture.is_remote_active() {
                    self.capture.set_capture_remote(false);
                }
                self.focus_local_internal();
                self.refresh_focus_runtime();
            }
            InputEvent::EnterEdge { .. } => {
                if self.is_remote_focused() {
                    let target = self.router.focused_node_id().to_string();
                    self.push_outbound(target, input.event);
                }
            }
        }
        std::mem::take(&mut self.outbound)
    }

    /// Explicit focus change (hotkey slot, UI click, etc.).
    pub fn focus_node(&mut self, node_id: &str) -> bool {
        let was_remote = self.is_remote_focused();
        let old = self.router.focused_node_id().to_string();
        if !self.router.focus_node(node_id) {
            return false;
        }
        let now_id = self.router.focused_node_id().to_string();
        if old != now_id && was_remote {
            self.append_release_active_to(&old);
            if self.router.is_local_focused() {
                self.push_outbound(&old, InputEvent::LeaveFocus);
            }
        }
        self.refresh_focus_runtime();
        if old != now_id && self.is_remote_focused() {
            self.push_outbound(now_id, InputEvent::MouseMoveAbs { nx: 0.5, ny: 0.5 });
        }
        true
    }

    pub fn focus_by_slot(&mut self, slot: u8) -> Option<NodeId> {
        let was_remote = self.is_remote_focused();
        let old = self.router.focused_node_id().to_string();
        let node = self.router.focus_by_slot(slot)?;
        if old != node && was_remote {
            self.append_release_active_to(&old);
        }
        self.refresh_focus_runtime();
        Some(node)
    }

    /// Move the virtual cursor and update focus/capture state if an edge is
    /// crossed. Any generated `LeaveFocus`/`EnterEdge` is appended to the
    /// outbound buffer (retrieve with [`Self::take_outbound`]).
    pub fn step_cursor(&mut self, dx: i32, dy: i32) -> StepResult {
        let was_remote = self.is_remote_focused();
        let old = self.router.focused_node_id().to_string();
        let step = self.router.step_cursor(dx, dy);
        if step.changed {
            self.last_edge_switch_at = Some(Instant::now());
            self.step_rem_x = 0.0;
            self.step_rem_y = 0.0;
            if was_remote {
                self.append_release_active_to(&old);
            }
            self.refresh_focus_runtime();
            if self.router.is_local_focused() {
                if was_remote {
                    self.push_outbound(old, InputEvent::LeaveFocus);
                }
                if let Some((cx, cy)) = step.target_pixel {
                    let (ox, oy) = self.router.local_placement_offset();
                    self.capture.set_local_cursor_pos(cx - ox, cy - oy);
                }
            } else if let (Some(edge), Some(norm_pos)) = (step.crossed_edge, step.norm_pos) {
                self.push_outbound(
                    step.focused_node_id.clone(),
                    InputEvent::EnterEdge { edge, norm_pos },
                );
            }
        }
        step
    }

    /// Return outbound events accumulated by focus/edge transitions.
    pub fn take_outbound(&mut self) -> Vec<InputEvent> {
        self.take_outbound_routed()
            .into_iter()
            .map(|item| item.event)
            .collect()
    }

    /// Return target-attributed outbound events accumulated by focus/edge transitions.
    pub fn take_outbound_routed(&mut self) -> Vec<OutboundInput> {
        std::mem::take(&mut self.outbound)
    }

    /// Emergency: release remote keys, restore local capture, focus local.
    pub fn panic_release(&mut self) -> Vec<InputEvent> {
        self.panic_release_routed()
            .into_iter()
            .map(|item| item.event)
            .collect()
    }

    /// Target-attributed variant of [`Self::panic_release`].
    pub fn panic_release_routed(&mut self) -> Vec<OutboundInput> {
        self.outbound.clear();
        self.append_panic_release(true);
        std::mem::take(&mut self.outbound)
    }

    pub fn set_kvm_enabled(&mut self, enabled: bool) -> Vec<InputEvent> {
        self.set_kvm_enabled_routed(enabled)
            .into_iter()
            .map(|item| item.event)
            .collect()
    }

    pub fn set_kvm_enabled_routed(&mut self, enabled: bool) -> Vec<OutboundInput> {
        if self.kvm_enabled == enabled {
            return Vec::new();
        }
        self.outbound.clear();
        if !enabled && self.is_remote_focused() {
            let old = self.router.focused_node_id().to_string();
            self.append_release_active_to(&old);
            self.push_outbound(old, InputEvent::LeaveFocus);
            if self.capture.is_remote_active() {
                self.capture.set_capture_remote(false);
            }
            self.focus_local_internal();
        }
        self.kvm_enabled = enabled;
        self.refresh_focus_runtime();
        std::mem::take(&mut self.outbound)
    }

    /// Inject an event on the local host (used on the receiving/target node).
    pub fn inject(&self, event: &InputEvent) -> Result<()> {
        self.injector.inject(event)
    }

    /// Handle an input datagram received from a peer on the target node.
    ///
    /// This is the receiving half of the KVM input plane: the event has already
    /// been remapped by the sender, so it is injected directly into the local
    /// OS input stack.
    pub fn handle_remote_input(&self, datagram: &InputDatagram) -> Result<()> {
        if matches!(datagram.event, InputEvent::LeaveFocus | InputEvent::ReleaseAll) {
            *self.last_remote_input.lock() = None;
        } else {
            *self.last_remote_input.lock() = Some(Instant::now());
            if self.capture.is_remote_active() {
                self.capture.set_capture_remote(false);
            }
        }
        self.inject(&datagram.event)
    }

    pub fn foreground_app(&self) -> Option<String> {
        self.injector.foreground_app()
    }

    pub fn displays(&self) -> Vec<DisplayRect> {
        self.injector.displays()
    }

    pub fn capabilities(&self) -> platform::PlatformCapabilities {
        platform::capabilities()
    }

    // -- internals ---------------------------------------------------------

    fn handle_key(
        &mut self,
        key: LogicalKey,
        down: bool,
        mods: ModifierMask,
        foreground_app: Option<&str>,
    ) {
        if down && is_panic_hotkey(key, mods) {
            self.append_panic_release(true);
            return;
        }
        if down && self.kvm_enabled {
            if let Some(slot) = crate::remap::hotkey_slot_from_key(key, mods) {
                let was_remote = self.is_remote_focused();
                let old_id = self.router.focused_node_id().to_string();
                if let Some(target_id) = self.focus_by_slot(slot) {
                    if target_id != old_id && self.router.is_local_focused() && was_remote {
                        self.push_outbound(old_id, InputEvent::LeaveFocus);
                    }
                    return;
                }
            }
        }
        if !self.is_remote_focused() {
            return;
        }
        let Some((target_os, target_node)) = self.focused_target() else {
            return;
        };

        // Key-up always releases exactly what key-down emitted, regardless of
        // the currently resolved profile.
        if !down {
            if let Some(chord) = self.guard.on_up(key) {
                self.push_outbound(
                    target_node,
                    InputEvent::Key {
                        key: chord.key,
                        down: false,
                        mods: chord.mods,
                    },
                );
            }
            return;
        }

        let output = self.remap.remap_key(
            self.local_os,
            target_os,
            Some(&target_node),
            key,
            mods,
            foreground_app,
        );
        let chord = match output {
            RemapTarget::Swallow => return,
            RemapTarget::Passthrough => KeyChord { key, mods },
            RemapTarget::Chord(chord) => chord,
        };
        self.guard.on_key_down(key, chord.clone());
        self.push_outbound(
            target_node,
            InputEvent::Key {
                key: chord.key,
                down: true,
                mods: chord.mods,
            },
        );
    }

    fn handle_mouse_move_rel(&mut self, dx: i32, dy: i32) {
        if !self.is_remote_focused() {
            return;
        }
        let target = self.router.focused_node_id().to_string();
        let ratio = match (
            self.router.node_bounds(&target),
            self.router.node_bounds(self.router.local_node_id()),
        ) {
            (Some(target_b), Some(local_b)) if local_b.height > 0 => {
                (target_b.height as f32 / local_b.height as f32).clamp(0.5, 2.5)
            }
            _ => 1.0,
        };
        self.step_rem_x += dx as f32 * ratio;
        self.step_rem_y += dy as f32 * ratio;
        let sdx = self.step_rem_x.trunc() as i32;
        let sdy = self.step_rem_y.trunc() as i32;
        self.step_rem_x -= sdx as f32;
        self.step_rem_y -= sdy as f32;
        if sdx == 0 && sdy == 0 {
            return;
        }
        let step = self.step_cursor(sdx, sdy);
        if !step.changed {
            if let Some(bounds) = self.router.node_bounds(&target) {
                let (cx, cy) = self.router.cursor();
                let nx = ((cx - bounds.x) as f32 / (bounds.width - 1).max(1) as f32).clamp(0.0, 1.0);
                let ny =
                    ((cy - bounds.y) as f32 / (bounds.height - 1).max(1) as f32).clamp(0.0, 1.0);
                self.push_outbound(target, InputEvent::MouseMoveAbs { nx, ny });
            } else {
                self.push_outbound(target, InputEvent::MouseMoveRel { dx: sdx, dy: sdy });
            }
        }
    }

    fn focused_target(&self) -> Option<(OsKind, NodeId)> {
        let node = self.router.focused_node()?;
        Some((node.os, node.node_id.clone()))
    }

    fn push_outbound(&mut self, target_node_id: impl Into<NodeId>, event: InputEvent) {
        let target_node_id = target_node_id.into();
        if target_node_id.is_empty() || target_node_id == self.router.local_node_id() {
            return;
        }
        self.outbound.push(OutboundInput {
            target_node_id,
            event,
        });
    }

    fn refresh_focus_runtime(&mut self) {
        let remote = self.is_remote_focused();
        if self.capture.is_remote_active() != remote {
            self.capture.set_capture_remote(remote);
        }
        self.refresh_hotkey_mask(remote);
        if remote {
            self.refresh_scroll_invert();
        } else {
            self.scroll_invert = false;
        }
        self.refresh_mac_raw_passthrough();
    }

    fn refresh_mac_raw_passthrough(&self) {
        let remote = self.is_remote_focused();
        let target_supports_mac_raw = self.local_os == OsKind::MacOs
            && remote
            && self
                .router
                .focused_node()
                .map(|n| n.os == OsKind::MacOs && n.supports_mac_raw_events)
                .unwrap_or(false);
        self.capture.set_mac_raw_passthrough(
            target_supports_mac_raw,
            target_supports_mac_raw && !self.scroll_invert,
        );
    }

    fn refresh_hotkey_mask(&self, remote: bool) {
        if !self.kvm_enabled {
            self.capture.set_hotkey_slot_mask(0);
            return;
        }
        let mut mask: u16 = 0;
        let nodes = self.router.nodes();
        let slots = &self.router.config().hotkey_slots;
        for slot in 1..=9u8 {
            let target_id = slots
                .get(&slot)
                .map(String::as_str)
                .or_else(|| nodes.get((slot as usize) - 1).map(|n| n.node_id.as_str()));
            if let Some(id) = target_id {
                let online = nodes
                    .iter()
                    .find(|n| n.node_id == id)
                    .map(|n| n.status == meshdesk_proto::PeerStatus::Online)
                    .unwrap_or(false);
                if online && (remote || id != self.router.local_node_id()) {
                    mask |= 1u16 << slot;
                }
            }
        }
        self.capture.set_hotkey_slot_mask(mask);
    }

    fn refresh_scroll_invert(&mut self) {
        self.scroll_invert = match self.focused_target() {
            Some((target_os, node)) if self.is_remote_focused() => {
                self.remap
                    .scroll_invert(self.local_os, target_os, Some(&node))
            }
            _ => false,
        };
    }

    fn focus_local_internal(&mut self) {
        if let Some(local) = self
            .router
            .nodes()
            .iter()
            .find(|n| n.is_local || n.node_id == *self.router.local_node_id())
        {
            let id = local.node_id.clone();
            self.router.focus_node(&id);
        }
        self.scroll_invert = false;
    }

    fn append_release_active_to(&mut self, target: &str) {
        let keys = self.guard.panic_release_all();
        if target.is_empty() || target == self.router.local_node_id() {
            return;
        }
        for (key, mods) in keys {
            self.push_outbound(
                target,
                InputEvent::Key {
                    key,
                    down: false,
                    mods,
                },
            );
        }
        self.push_outbound(target, InputEvent::ReleaseAll);
    }

    fn append_panic_release(&mut self, restore_local: bool) {
        let target = self.router.focused_node_id().to_string();
        self.append_release_active_to(&target);
        if self.capture.is_remote_active() {
            self.capture.set_capture_remote(false);
        }
        if restore_local {
            self.focus_local_internal();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{NullCapture, NullInjector};
    use crate::topology::slots_for_nodes;
    use meshdesk_proto::{
        ClipboardSyncMode, DisplayRect, NodeRole, PeerStatus, DEFAULT_CONTROL_PORT,
        DEFAULT_INPUT_PORT,
    };

    fn display(id: &str, x: i32, y: i32, w: u32, h: u32, primary: bool) -> DisplayRect {
        DisplayRect {
            id: id.to_string(),
            x,
            y,
            width: w,
            height: h,
            scale: 1.0,
            primary,
        }
    }

    fn node(id: &str, os: OsKind, displays: Vec<DisplayRect>, is_local: bool) -> NodeInfo {
        NodeInfo {
            node_id: id.to_string(),
            name: id.to_string(),
            os,
            role: NodeRole::Desktop,
            addr: "10.0.0.2".to_string(),
            control_port: DEFAULT_CONTROL_PORT,
            input_port: DEFAULT_INPUT_PORT,
            displays,
            status: PeerStatus::Online,
            rtt_ms: Some(2.0),
            clipboard_mode: ClipboardSyncMode::Bidirectional,
            scroll_invert: false,
            ssh_enabled: false,
            is_local,
            is_elevated: false,
            has_accessibility: true,
            supports_mac_raw_events: os == OsKind::MacOs,
        }
    }

    fn controller() -> KvmController {
        let nodes = vec![
            node(
                "mac",
                OsKind::MacOs,
                vec![display("mac-main", 0, 0, 1920, 1080, true)],
                true,
            ),
            node(
                "win",
                OsKind::Windows,
                vec![display("win-main", 0, 0, 2560, 1440, true)],
                false,
            ),
            node(
                "linux",
                OsKind::Linux,
                vec![display("linux-main", 0, 0, 1920, 1080, true)],
                false,
            ),
        ];
        let topology = TopologyConfig {
            placements: Vec::new(),
            edge_hysteresis_px: 12,
            hotkey_slots: slots_for_nodes(&nodes),
            updated_at_ms: 0,
        };
        KvmController::with_platform(
            "mac".to_string(),
            OsKind::MacOs,
            nodes,
            topology,
            default_matrix_config(),
            Box::new(NullCapture::new()),
            Box::new(NullInjector::new()),
        )
    }

    fn key(key: LogicalKey, down: bool, mods: ModifierMask) -> CapturedInput {
        CapturedInput::new(InputEvent::Key { key, down, mods })
    }

    fn mods(ctrl: bool, alt: bool, shift: bool, meta: bool) -> ModifierMask {
        ModifierMask {
            ctrl,
            alt,
            shift,
            meta,
        }
    }

    #[test]
    fn controller_remaps_cmd_c_to_ctrl_c() {
        let mut c = controller();
        assert!(c.focus_node("win"));
        assert!(c.is_remote_focused());
        assert!(c.is_remote_capture_active());
        assert!(c.scroll_invert(), "mac -> win profile inverts scrolling");

        let down = c.handle_captured(key(LogicalKey::C, true, mods(false, false, false, true)));
        assert_eq!(
            down,
            vec![InputEvent::Key {
                key: LogicalKey::C,
                down: true,
                mods: mods(true, false, false, false)
            }]
        );
        let up = c.handle_captured(key(LogicalKey::C, false, mods(false, false, false, true)));
        assert_eq!(
            up,
            vec![InputEvent::Key {
                key: LogicalKey::C,
                down: false,
                mods: mods(true, false, false, false)
            }]
        );
        assert_eq!(c.guard().active_len(), 0);
    }

    #[test]
    fn controller_terminal_ctrl_c_passthrough() {
        let mut c = controller();
        assert!(c.focus_node("win"));
        let input = key(LogicalKey::C, true, mods(true, false, false, false))
            .with_app(Some("com.apple.Terminal".to_string()));
        let out = c.handle_captured(input);
        assert_eq!(
            out,
            vec![InputEvent::Key {
                key: LogicalKey::C,
                down: true,
                mods: mods(true, false, false, false)
            }]
        );
        let up = c.handle_captured(key(LogicalKey::C, false, mods(true, false, false, false)));
        // The guard releases the exact passthrough chord, even without the app
        // context on key-up.
        assert_eq!(
            up,
            vec![InputEvent::Key {
                key: LogicalKey::C,
                down: false,
                mods: mods(true, false, false, false)
            }]
        );
    }

    #[test]
    fn controller_out_of_order_modifier_release_stays_clean() {
        let mut c = controller();
        assert!(c.focus_node("win"));

        let cmd_down = c.handle_captured(key(
            LogicalKey::LeftMeta,
            true,
            mods(false, false, false, true),
        ));
        assert_eq!(cmd_down.len(), 1);
        let c_down = c.handle_captured(key(LogicalKey::C, true, mods(false, false, false, true)));
        assert_eq!(c_down.len(), 1);
        assert_eq!(c.guard().active_len(), 2);

        // Release Cmd first, then C.
        let cmd_up = c.handle_captured(key(
            LogicalKey::LeftMeta,
            false,
            mods(false, false, false, false),
        ));
        assert_eq!(cmd_up.len(), 1);
        let c_up = c.handle_captured(key(LogicalKey::C, false, mods(false, false, false, false)));
        assert_eq!(c_up.len(), 1);
        assert_eq!(c.guard().active_len(), 0);
    }

    #[test]
    fn controller_panic_hotkey_releases_everything() {
        let mut c = controller();
        assert!(c.focus_node("win"));
        c.handle_captured(key(
            LogicalKey::LeftCtrl,
            true,
            mods(true, false, false, false),
        ));
        c.handle_captured(key(LogicalKey::C, true, mods(true, false, false, false)));
        assert_eq!(c.guard().active_len(), 2);
        let released =
            c.handle_captured(key(LogicalKey::Escape, true, mods(true, true, true, false)));
        assert!(released.contains(&InputEvent::ReleaseAll));
        assert!(released
            .iter()
            .any(|e| matches!(e, InputEvent::Key { down: false, .. })));
        assert_eq!(c.guard().active_len(), 0);
        assert!(c.router().is_local_focused());
        assert!(!c.is_remote_capture_active());
    }

    #[test]
    fn controller_focus_by_slot_updates_capture_mode() {
        let mut c = controller();
        assert!(!c.is_remote_capture_active());
        assert_eq!(c.focus_by_slot(2), Some("win".to_string()));
        assert!(c.is_remote_capture_active());
        assert!(c.scroll_invert());
        assert_eq!(c.focus_by_slot(1), Some("mac".to_string()));
        assert!(!c.is_remote_capture_active());
        assert!(!c.scroll_invert());
        assert_eq!(c.focus_by_slot(9), None);
    }

    #[test]
    fn controller_step_across_edge_emits_enter_edge() {
        let mut c = controller();
        assert!(c.focus_node("win"));
        let win = c.router().node_bounds("win").unwrap();
        c.router_mut().set_cursor(win.right() - 1, win.center().1);
        let step = c.step_cursor(4, 0);
        assert!(step.changed);
        assert_eq!(step.focused_node_id, "linux");
        let out = c.take_outbound();
        assert!(out
            .iter()
            .any(|e| matches!(e, InputEvent::EnterEdge { .. })));
    }

    #[test]
    fn controller_scroll_inversion_is_profile_driven() {
        let mut c = controller();
        assert!(c.focus_node("win"));
        let out = c.handle_captured(CapturedInput::new(InputEvent::MouseScroll {
            dx: 0,
            dy: 3,
            pixel: false,
        }));
        assert_eq!(
            out,
            vec![InputEvent::MouseScroll {
                dx: 0,
                dy: -3,
                pixel: false,
            }]
        );

        let px_out = c.handle_captured(CapturedInput::new(InputEvent::MouseScroll {
            dx: 5,
            dy: -12,
            pixel: true,
        }));
        assert_eq!(
            px_out,
            vec![InputEvent::MouseScroll {
                dx: -5,
                dy: 12,
                pixel: true,
            }]
        );

        // Local focus never forwards input.
        assert!(c.focus_node("mac"));
        let out = c.handle_captured(CapturedInput::new(InputEvent::MouseScroll {
            dx: 0,
            dy: 3,
            pixel: false,
        }));
        assert!(out.is_empty());
    }

    #[test]
    fn controller_can_start_and_poll_null_capture() {
        let mut c = controller();
        c.start().unwrap();
        assert!(c.is_started());
        assert!(c.is_capture_running());
        assert!(c.poll().is_empty());
        c.stop();
        assert!(!c.is_started());
    }

    #[test]
    fn controller_local_edge_crossing_activates_remote_capture() {
        let mut c = controller();
        assert!(c.router().is_local_focused());
        assert!(!c.is_remote_capture_active());
        let mac = c.router().node_bounds("mac").unwrap();
        let out = c.handle_captured(CapturedInput::local_move(mac.width - 1, mac.center().1, 12, 0));
        assert!(c.is_remote_capture_active());
        assert_eq!(c.router().focused_node_id(), "win");
        assert!(out
            .iter()
            .any(|e| matches!(e, InputEvent::EnterEdge { .. })));
    }

    #[test]
    fn controller_global_slot_hotkey_switches_from_local_and_remote() {
        let mut c = controller();
        let alt_mods = ModifierMask {
            ctrl: false,
            alt: true,
            shift: false,
            meta: false,
        };
        // Opt+2 from local jumps straight to win without blocking other local keys.
        let out = c.handle_captured(CapturedInput::new(InputEvent::Key {
            key: LogicalKey::Key2,
            down: true,
            mods: alt_mods,
        }));
        assert!(out.is_empty());
        assert_eq!(c.router().focused_node_id(), "win");
        assert!(c.is_remote_capture_active());

        // Opt+1 from remote returns to local mac and emits LeaveFocus + release.
        let out = c.handle_captured(CapturedInput::new(InputEvent::Key {
            key: LogicalKey::Key1,
            down: true,
            mods: alt_mods,
        }));
        assert_eq!(c.router().focused_node_id(), "mac");
        assert!(!c.is_remote_capture_active());
        assert!(out.iter().any(|e| matches!(e, InputEvent::LeaveFocus)));
    }

    struct CountingCapture {
        remote: std::sync::atomic::AtomicBool,
        calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl CountingCapture {
        fn new(calls: std::sync::Arc<std::sync::atomic::AtomicUsize>) -> Self {
            Self {
                remote: std::sync::atomic::AtomicBool::new(false),
                calls,
            }
        }
    }

    impl crate::platform::InputCapture for CountingCapture {
        fn start(&self, _cb: Box<dyn FnMut(CapturedInput) + Send>) -> Result<()> {
            Ok(())
        }
        fn set_capture_remote(&self, active: bool) {
            self.remote.store(active, std::sync::atomic::Ordering::SeqCst);
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        fn stop(&self) {}
        fn is_remote_active(&self) -> bool {
            self.remote.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[test]
    fn refresh_focus_runtime_is_idempotent_across_state_ticks() {
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let nodes = vec![
            node(
                "mac",
                OsKind::MacOs,
                vec![display("mac-main", 0, 0, 1920, 1080, true)],
                true,
            ),
            node(
                "win",
                OsKind::Windows,
                vec![display("win-main", 0, 0, 2560, 1440, true)],
                false,
            ),
        ];
        let topology = TopologyConfig {
            placements: Vec::new(),
            edge_hysteresis_px: 12,
            hotkey_slots: slots_for_nodes(&nodes),
            updated_at_ms: 0,
        };
        let mut c = KvmController::with_platform(
            "mac".to_string(),
            OsKind::MacOs,
            nodes.clone(),
            topology.clone(),
            default_matrix_config(),
            Box::new(CountingCapture::new(calls.clone())),
            Box::new(NullInjector::new()),
        );
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(c.focus_node("win"));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        // Repeated telemetry/topology sync ticks must never re-warp or re-lock capture.
        for _ in 0..10 {
            c.set_nodes(nodes.clone());
            c.set_topology(topology.clone());
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        // Dropping peer offline must automatically unlock local capture.
        let mut offline = nodes.clone();
        offline[1].status = PeerStatus::Offline;
        c.set_nodes(offline);
        assert!(!c.is_remote_capture_active());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn leave_focus_and_routed_attribution_unlock_without_disabling_kvm() {
        let mut c = controller();
        assert!(c.focus_node("win"));
        let focus_out = c.take_outbound_routed();
        assert!(focus_out.iter().any(|o| {
            o.target_node_id == "win"
                && matches!(o.event, InputEvent::MouseMoveAbs { .. })
        }));

        // Triple-Esc emits LeaveFocus -> sends ReleaseAll + LeaveFocus to "win"
        // and restores local focus with KVM still enabled.
        let out = c.handle_captured_routed(CapturedInput::new(InputEvent::LeaveFocus));
        assert!(c.kvm_enabled());
        assert!(c.router().is_local_focused());
        assert!(!c.is_remote_capture_active());
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|o| o.target_node_id == "win"));
        assert_eq!(out[0].event, InputEvent::ReleaseAll);
        assert_eq!(out[1].event, InputEvent::LeaveFocus);
    }

    #[test]
    fn remote_input_suppresses_echo_edge_crossing() {
        let mut c = controller();
        let datagram = InputDatagram {
            seq: 1,
            source_node: "win".to_string(),
            target_node: "mac".to_string(),
            event: InputEvent::MouseMoveRel { dx: 10, dy: 0 },
        };
        c.handle_remote_input(&datagram).unwrap();
        let mac = c.router().node_bounds("mac").unwrap();
        let out = c.handle_captured(CapturedInput::local_move(mac.width - 1, mac.center().1, 10, 0));
        assert!(out.is_empty());
        assert!(c.router().is_local_focused());
    }

    #[test]
    fn remote_mouse_move_emits_lockstep_absolute_and_return_has_cooldown() {
        let mut c = controller();
        let mac = c.router().node_bounds("mac").unwrap();
        // Cross from mac -> win.
        let cross = c.handle_captured(CapturedInput::local_move(mac.width - 1, mac.center().1, 12, 0));
        assert!(cross.iter().any(|e| matches!(e, InputEvent::EnterEdge { .. })));
        assert_eq!(c.router().focused_node_id(), "win");

        // Relative move while focused on remote emits MouseMoveAbs in lock-step.
        let out = c.handle_captured(CapturedInput::new(InputEvent::MouseMoveRel { dx: 30, dy: 10 }));
        assert_eq!(out.len(), 1);
        assert!(matches!(out[0], InputEvent::MouseMoveAbs { .. }));

        // Return across left edge back to local mac -> triggers cooldown.
        let win = c.router().node_bounds("win").unwrap();
        c.router_mut().set_cursor(win.x, win.center().1);
        let ret = c.handle_captured(CapturedInput::new(InputEvent::MouseMoveRel { dx: -30, dy: 0 }));
        assert!(ret.iter().any(|e| matches!(e, InputEvent::LeaveFocus)));
        assert!(c.router().is_local_focused());

        // Immediate jitter at mac's right edge within 280ms must NOT bounce back to win.
        let rebound = c.handle_captured(CapturedInput::local_move(mac.width - 1, mac.center().1, 6, 0));
        assert!(rebound.is_empty());
        assert!(c.router().is_local_focused());
    }

    struct PassthroughSpyCapture {
        remote: std::sync::atomic::AtomicBool,
        flags: std::sync::Arc<parking_lot::Mutex<(bool, bool)>>,
    }

    impl PassthroughSpyCapture {
        fn new(flags: std::sync::Arc<parking_lot::Mutex<(bool, bool)>>) -> Self {
            Self {
                remote: std::sync::atomic::AtomicBool::new(false),
                flags,
            }
        }
    }

    impl InputCapture for PassthroughSpyCapture {
        fn start(&self, _cb: Box<dyn FnMut(CapturedInput) + Send>) -> Result<()> {
            Ok(())
        }
        fn set_capture_remote(&self, active: bool) {
            self.remote.store(active, std::sync::atomic::Ordering::SeqCst);
        }
        fn set_mac_raw_passthrough(&self, gestures: bool, raw_continuous_scroll: bool) {
            *self.flags.lock() = (gestures, raw_continuous_scroll);
        }
        fn stop(&self) {}
        fn is_remote_active(&self) -> bool {
            self.remote.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[test]
    fn mac_raw_passthrough_negotiates_only_for_capable_mac_peers() {
        let flags = std::sync::Arc::new(parking_lot::Mutex::new((false, false)));
        let mut legacy_mac = node(
            "mac-old",
            OsKind::MacOs,
            vec![display("old-main", 0, 0, 1920, 1080, true)],
            false,
        );
        legacy_mac.supports_mac_raw_events = false;

        let nodes = vec![
            node(
                "mac-local",
                OsKind::MacOs,
                vec![display("local-main", 0, 0, 1920, 1080, true)],
                true,
            ),
            node(
                "mac-peer",
                OsKind::MacOs,
                vec![display("peer-main", 0, 0, 2560, 1440, true)],
                false,
            ),
            legacy_mac,
            node(
                "win",
                OsKind::Windows,
                vec![display("win-main", 0, 0, 1920, 1080, true)],
                false,
            ),
        ];
        let topology = TopologyConfig {
            placements: Vec::new(),
            edge_hysteresis_px: 12,
            hotkey_slots: slots_for_nodes(&nodes),
            updated_at_ms: 0,
        };
        let mut c = KvmController::with_platform(
            "mac-local".to_string(),
            OsKind::MacOs,
            nodes,
            topology,
            default_matrix_config(),
            Box::new(PassthroughSpyCapture::new(flags.clone())),
            Box::new(NullInjector::new()),
        );

        let raw_gesture = InputEvent::MacRawEvent {
            event_type: 29,
            data_base64: "AQID".to_string(),
        };

        // Focused locally: disabled.
        assert_eq!(*flags.lock(), (false, false));

        // Focused on compatible Mac peer: both gestures and raw continuous scroll enabled.
        assert!(c.focus_node("mac-peer"));
        assert_eq!(*flags.lock(), (true, true));
        let out = c.handle_captured(CapturedInput::new(raw_gesture.clone()));
        assert_eq!(out, vec![raw_gesture.clone()]);

        // Focused on legacy Mac peer (supports_mac_raw_events = false): disabled & filtered.
        assert!(c.focus_node("mac-old"));
        assert_eq!(*flags.lock(), (false, false));
        let out_old = c.handle_captured(CapturedInput::new(raw_gesture.clone()));
        assert!(out_old.is_empty());

        // Focused on Windows peer: disabled & filtered.
        assert!(c.focus_node("win"));
        assert_eq!(*flags.lock(), (false, false));
        let out_win = c.handle_captured(CapturedInput::new(raw_gesture));
        assert!(out_win.is_empty());
    }
}
