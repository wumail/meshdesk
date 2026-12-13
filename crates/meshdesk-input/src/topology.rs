//! Virtual-canvas topology routing for a multi-node KVM.
//!
//! Each node owns one or more displays. A node's canvas footprint is the
//! union of all its display rectangles after applying the node's placement.
//! When the cursor leaves the focused node's footprint through an edge that
//! touches an adjacent node, focus moves to that node and the cursor is
//! placed just inside the target edge with a normalized entry position.
//!
//! `edge_hysteresis_px` is a reverse-crossing threshold: a small jitter just
//! after entering a node cannot immediately bounce focus back.

use std::collections::BTreeMap;

use meshdesk_proto::{
    DisplayRect, EdgeSide, NodeId, NodeInfo, NodePlacement, OsKind, PeerStatus, TopologyConfig,
};

/// Axis-aligned rectangle on the virtual canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanvasRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl CanvasRect {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width: width.max(1),
            height: height.max(1),
        }
    }

    pub fn right(&self) -> i32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.height
    }

    pub fn center(&self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    fn union(self, other: Self) -> Self {
        let left = self.x.min(other.x);
        let top = self.y.min(other.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Self::new(left, top, right - left, bottom - top)
    }

    fn overlaps_vertical(&self, other: &Self) -> bool {
        self.y < other.bottom() && self.bottom() > other.y
    }

    fn overlaps_horizontal(&self, other: &Self) -> bool {
        self.x < other.right() && self.right() > other.x
    }
}

/// Result of moving the virtual cursor one step.
#[derive(Debug, Clone, PartialEq)]
pub struct StepResult {
    pub previous_node_id: NodeId,
    pub focused_node_id: NodeId,
    pub changed: bool,
    /// Side of the *target* node that the cursor entered through.
    pub crossed_edge: Option<EdgeSide>,
    /// Position along the entry edge, `0.0..=1.0`.
    pub norm_pos: Option<f32>,
    pub cursor: (i32, i32),
    /// Normalized entry position translated into target pixel coordinates.
    pub target_pixel: Option<(i32, i32)>,
}

impl StepResult {
    fn unchanged(node_id: &str, cursor: (i32, i32)) -> Self {
        Self {
            previous_node_id: node_id.to_string(),
            focused_node_id: node_id.to_string(),
            changed: false,
            crossed_edge: None,
            norm_pos: None,
            cursor,
            target_pixel: None,
        }
    }
}

#[derive(Debug, Clone)]
struct EdgeEntry {
    edge: EdgeSide,
    /// Canvas coordinate of the target edge (left, right, top or bottom).
    boundary: i32,
    reverse_accum: i32,
}

/// Routes cursor movement across a topology of local and remote nodes.
#[derive(Debug, Clone)]
pub struct TopologyRouter {
    nodes: Vec<NodeInfo>,
    config: TopologyConfig,
    focused_node_id: NodeId,
    local_node_id: NodeId,
    cursor: (i32, i32),
    edge_entry: Option<EdgeEntry>,
    corner_deadzone_px: i32,
}

impl TopologyRouter {
    /// Create a router. Empty placements are auto-laid out left-to-right in
    /// the order of `nodes`.
    pub fn new(local_node_id: NodeId, nodes: Vec<NodeInfo>, config: TopologyConfig) -> Self {
        let focused = if nodes.iter().any(|n| n.node_id == local_node_id) {
            local_node_id.clone()
        } else {
            nodes
                .first()
                .map(|n| n.node_id.clone())
                .unwrap_or_else(|| local_node_id.clone())
        };
        let mut router = Self {
            nodes,
            config,
            focused_node_id: focused,
            local_node_id,
            cursor: (0, 0),
            edge_entry: None,
            corner_deadzone_px: 48,
        };
        router.ensure_layout();
        if let Some(bounds) = router.node_bounds(&router.focused_node_id.clone()) {
            router.cursor = bounds.center();
        }
        router
    }

    /// Create a router from the local OS without any peers yet.
    pub fn empty(local_node_id: NodeId, local_os: OsKind) -> Self {
        let node = NodeInfo {
            node_id: local_node_id.clone(),
            name: "Local".to_string(),
            os: local_os,
            role: meshdesk_proto::NodeRole::Desktop,
            addr: "127.0.0.1".to_string(),
            control_port: meshdesk_proto::DEFAULT_CONTROL_PORT,
            input_port: meshdesk_proto::DEFAULT_INPUT_PORT,
            displays: vec![default_display()],
            status: meshdesk_proto::PeerStatus::Online,
            rtt_ms: None,
            clipboard_mode: meshdesk_proto::ClipboardSyncMode::Bidirectional,
            scroll_invert: false,
            ssh_enabled: false,
            is_local: true,
            is_elevated: false,
            has_accessibility: false,
            supports_mac_raw_events: local_os == OsKind::MacOs,
        };
        Self::new(local_node_id, vec![node], TopologyConfig::default())
    }

    pub fn nodes(&self) -> &[NodeInfo] {
        &self.nodes
    }

    pub fn config(&self) -> &TopologyConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut TopologyConfig {
        &mut self.config
    }

    pub fn set_nodes(&mut self, nodes: Vec<NodeInfo>) {
        let prev_bounds = self.all_node_bounds();
        self.nodes = nodes;
        self.ensure_layout();
        let focused_valid = if let Some(node) =
            self.nodes.iter().find(|n| n.node_id == self.focused_node_id)
        {
            node.is_local
                || node.node_id == self.local_node_id
                || node.status == PeerStatus::Online
        } else {
            false
        };
        if !focused_valid {
            self.focused_node_id = self
                .nodes
                .iter()
                .find(|n| n.is_local || n.node_id == self.local_node_id)
                .map(|n| n.node_id.clone())
                .or_else(|| self.nodes.first().map(|n| n.node_id.clone()))
                .unwrap_or_default();
            if let Some(bounds) = self.node_bounds(&self.focused_node_id.clone()) {
                self.cursor = bounds.center();
            }
            self.edge_entry = None;
        } else if self.all_node_bounds() != prev_bounds {
            self.edge_entry = None;
        }
    }

    pub fn set_config(&mut self, config: TopologyConfig) {
        let prev_bounds = self.all_node_bounds();
        let prev_hyst = self.config.edge_hysteresis_px;
        self.config = config;
        self.ensure_layout();
        if self.all_node_bounds() != prev_bounds || self.config.edge_hysteresis_px != prev_hyst {
            self.edge_entry = None;
        }
    }

    fn all_node_bounds(&self) -> Vec<(NodeId, CanvasRect)> {
        self.nodes
            .iter()
            .filter_map(|n| self.node_bounds(&n.node_id).map(|b| (n.node_id.clone(), b)))
            .collect()
    }

    pub fn local_node_id(&self) -> &str {
        &self.local_node_id
    }

    pub fn set_local_node_id(&mut self, node_id: NodeId) {
        self.local_node_id = node_id;
    }

    pub fn focused_node_id(&self) -> &str {
        &self.focused_node_id
    }

    pub fn focused_node(&self) -> Option<&NodeInfo> {
        self.nodes
            .iter()
            .find(|n| n.node_id == self.focused_node_id)
    }

    pub fn is_local_focused(&self) -> bool {
        self.focused_node_id == self.local_node_id
            || self.focused_node().map(|n| n.is_local).unwrap_or(false)
    }

    pub fn cursor(&self) -> (i32, i32) {
        self.cursor
    }

    pub fn corner_deadzone_px(&self) -> i32 {
        self.corner_deadzone_px
    }

    pub fn set_corner_deadzone_px(&mut self, px: i32) {
        self.corner_deadzone_px = px.clamp(0, 240);
    }

    pub fn local_placement_offset(&self) -> (i32, i32) {
        self.config
            .placements
            .iter()
            .find(|p| p.node_id == self.local_node_id)
            .map(|p| (p.x, p.y))
            .unwrap_or((0, 0))
    }

    pub fn set_cursor(&mut self, x: i32, y: i32) {
        self.cursor = (x, y);
        self.edge_entry = None;
    }

    /// Place the cursor at the center of `node_id` and focus it.
    pub fn focus_node(&mut self, node_id: &str) -> bool {
        let Some(node) = self.nodes.iter().find(|n| n.node_id == node_id) else {
            return false;
        };
        if node_id != self.local_node_id && !node.is_local && node.status != PeerStatus::Online {
            return false;
        }
        if let Some(bounds) = self.node_bounds(node_id) {
            self.focused_node_id = node_id.to_string();
            self.cursor = bounds.center();
            self.edge_entry = None;
            true
        } else {
            false
        }
    }

    /// Focus a configured hotkey slot (`1..=9`). Falls back to node order when
    /// no explicit slot mapping exists.
    pub fn focus_by_slot(&mut self, slot: u8) -> Option<NodeId> {
        if !(1..=9).contains(&slot) {
            return None;
        }
        let node_id = self.config.hotkey_slots.get(&slot).cloned().or_else(|| {
            self.nodes
                .get((slot as usize).saturating_sub(1))
                .map(|n| n.node_id.clone())
        })?;
        let online = self
            .nodes
            .iter()
            .find(|n| n.node_id == node_id)
            .map(|n| n.status == PeerStatus::Online)
            .unwrap_or(false);
        if !online {
            return None;
        }
        if self.focus_node(&node_id) {
            Some(node_id)
        } else {
            None
        }
    }

    /// Canvas footprint for one node.
    pub fn node_bounds(&self, node_id: &str) -> Option<CanvasRect> {
        let node = self.nodes.iter().find(|n| n.node_id == node_id)?;
        let placement = self.config.placements.iter().find(|p| p.node_id == node_id);
        Some(node_bounds_at(node, placement))
    }

    /// Union of every node's canvas footprint.
    pub fn canvas_bounds(&self) -> Option<CanvasRect> {
        let mut iter = self.nodes.iter().filter_map(|node| {
            let placement = self
                .config
                .placements
                .iter()
                .find(|p| p.node_id == node.node_id);
            Some(node_bounds_at(node, placement))
        });
        let first = iter.next()?;
        Some(iter.fold(first, CanvasRect::union))
    }

    /// Auto-layout every node horizontally (left-to-right) with no gaps.
    pub fn auto_layout(&mut self) {
        let mut next_x = 0;
        let mut placements = Vec::with_capacity(self.nodes.len());
        for node in &self.nodes {
            let (local, _) = local_bounds(node);
            placements.push(NodePlacement {
                node_id: node.node_id.clone(),
                x: next_x - local.x,
                y: -local.y,
            });
            next_x += local.width;
        }
        self.config.placements = placements;
        self.edge_entry = None;
    }

    fn ensure_layout(&mut self) {
        if self.nodes.is_empty() {
            return;
        }
        if self.config.placements.is_empty() {
            self.auto_layout();
            return;
        }

        // Collect rects of nodes that already have an explicit placement.
        // Track whether each placed node has verified display geometry (online or cached displays)
        // so an offline peer with legacy empty displays never triggers a destructive layout reset.
        let mut placed_rects: Vec<(CanvasRect, bool)> = Vec::with_capacity(self.nodes.len());
        let mut missing_nodes: Vec<&NodeInfo> = Vec::new();
        for node in &self.nodes {
            if let Some(p) = self
                .config
                .placements
                .iter()
                .find(|p| p.node_id == node.node_id)
            {
                let has_known_bounds =
                    node.status == PeerStatus::Online || !node.displays.is_empty();
                placed_rects.push((node_bounds_at(node, Some(p)), has_known_bounds));
            } else {
                missing_nodes.push(node);
            }
        }

        // If any two distinct online/known-bounds placed nodes heavily overlap (>50% of the smaller
        // node's area), re-lay out contiguously so edge crossing never deadlocks.
        for i in 0..placed_rects.len() {
            for j in (i + 1)..placed_rects.len() {
                if !placed_rects[i].1 || !placed_rects[j].1 {
                    continue;
                }
                let a = placed_rects[i].0;
                let b = placed_rects[j].0;
                let ox = overlap_len(a.x, a.right(), b.x, b.right()) as i64;
                let oy = overlap_len(a.y, a.bottom(), b.y, b.bottom()) as i64;
                if ox > 0 && oy > 0 {
                    let area_a = a.width as i64 * a.height as i64;
                    let area_b = b.width as i64 * b.height as i64;
                    let min_area = area_a.min(area_b).max(1);
                    if ox * oy * 2 > min_area {
                        self.auto_layout();
                        return;
                    }
                }
            }
        }

        // Append any newly discovered/paired nodes contiguously to the right of
        // the rightmost placed node instead of letting them default to (0, 0).
        if !missing_nodes.is_empty() {
            let mut next_x = placed_rects
                .iter()
                .map(|(r, _)| r.right())
                .max()
                .unwrap_or(0);
            for node in missing_nodes {
                let (local, _) = local_bounds(node);
                self.config.placements.push(NodePlacement {
                    node_id: node.node_id.clone(),
                    x: next_x - local.x,
                    y: -local.y,
                });
                next_x += local.width;
            }
        }
    }

    /// Translate a normalized entry position into target pixel coordinates.
    pub fn entry_target(&self, node_id: &str, edge: EdgeSide, norm_pos: f32) -> Option<(i32, i32)> {
        let bounds = self.node_bounds(node_id)?;
        Some(entry_pixel(
            bounds,
            edge,
            norm_pos,
            self.config.edge_hysteresis_px,
        ))
    }

    /// Move the virtual cursor. If it leaves the focused node through a
    /// touching edge, focus switches to the adjacent node.
    pub fn step_cursor(&mut self, dx: i32, dy: i32) -> StepResult {
        let current_id = self.focused_node_id.clone();
        let Some(current) = self.node_bounds(&current_id) else {
            return StepResult::unchanged(&current_id, self.cursor);
        };

        let hyst = self.config.edge_hysteresis_px.max(0);
        let mut nx = self.cursor.0.saturating_add(dx);
        let mut ny = self.cursor.1.saturating_add(dy);

        // -- reverse-crossing latch ----------------------------------------
        if let Some(entry) = self.edge_entry.clone() {
            let moving_back = match entry.edge {
                EdgeSide::Left => dx < 0,
                EdgeSide::Right => dx > 0,
                EdgeSide::Top => dy < 0,
                EdgeSide::Bottom => dy > 0,
            };
            if moving_back {
                let delta = match entry.edge {
                    EdgeSide::Left | EdgeSide::Right => dx.abs(),
                    EdgeSide::Top | EdgeSide::Bottom => dy.abs(),
                };
                let accum = entry.reverse_accum.saturating_add(delta);
                if accum <= hyst {
                    // Clamp just inside the entered edge and keep focus.
                    let (cx, cy) = clamp_inside_entry(&entry, hyst);
                    self.edge_entry = Some(EdgeEntry {
                        reverse_accum: accum,
                        ..entry
                    });
                    // Retain the perpendicular coordinate where possible.
                    match entry.edge {
                        EdgeSide::Left | EdgeSide::Right => {
                            nx = cx;
                            ny = ny.clamp(current.y, (current.bottom() - 1).max(current.y));
                        }
                        EdgeSide::Top | EdgeSide::Bottom => {
                            ny = cy;
                            nx = nx.clamp(current.x, (current.right() - 1).max(current.x));
                        }
                    }
                    self.cursor = (nx, ny);
                    return StepResult::unchanged(&current_id, self.cursor);
                }
                self.edge_entry = None;
            } else {
                self.edge_entry = None;
            }
        }

        // -- edge crossing --------------------------------------------------
        // Dominant axis chooses the edge when a diagonal step hits a corner.
        let horizontal_first = dx.abs() >= dy.abs();
        if horizontal_first {
            if let Some(result) = self.try_cross_horizontal(&current_id, &current, nx, ny, hyst) {
                return result;
            }
            if let Some(result) = self.try_cross_vertical(&current_id, &current, nx, ny, hyst) {
                return result;
            }
        } else {
            if let Some(result) = self.try_cross_vertical(&current_id, &current, nx, ny, hyst) {
                return result;
            }
            if let Some(result) = self.try_cross_horizontal(&current_id, &current, nx, ny, hyst) {
                return result;
            }
        }

        // -- stay inside the focused node ----------------------------------
        nx = nx.clamp(current.x, (current.right() - 1).max(current.x));
        ny = ny.clamp(current.y, (current.bottom() - 1).max(current.y));
        self.cursor = (nx, ny);
        StepResult::unchanged(&current_id, self.cursor)
    }

    /// Evaluate a local OS pointer sample near the local display boundaries and
    /// cross into an adjacent online remote node when the user pushes across an
    /// outer edge (outside the corner dead-zone).
    pub fn handle_local_cursor(
        &mut self,
        local_x: i32,
        local_y: i32,
        dx: i32,
        dy: i32,
    ) -> StepResult {
        if !self.is_local_focused() || (dx == 0 && dy == 0) {
            return StepResult::unchanged(&self.focused_node_id, self.cursor);
        }
        let current_id = self.focused_node_id.clone();
        let Some(current) = self.node_bounds(&current_id) else {
            return StepResult::unchanged(&current_id, self.cursor);
        };
        let (ox, oy) = self.local_placement_offset();
        let cx = local_x.saturating_add(ox);
        let cy = local_y.saturating_add(oy);
        self.cursor = (cx, cy);

        // If we just returned through an edge, clear the latch once the cursor moves inside.
        if let Some(entry) = self.edge_entry.clone() {
            let hyst = self.config.edge_hysteresis_px.max(0);
            let pushed_back = match entry.edge {
                EdgeSide::Left => cx <= current.x + 2 && dx < 0,
                EdgeSide::Right => cx >= current.right() - 3 && dx > 0,
                EdgeSide::Top => cy <= current.y + 2 && dy < 0,
                EdgeSide::Bottom => cy >= current.bottom() - 3 && dy > 0,
            };
            if pushed_back {
                let delta = match entry.edge {
                    EdgeSide::Left | EdgeSide::Right => dx.abs(),
                    EdgeSide::Top | EdgeSide::Bottom => dy.abs(),
                };
                if entry.reverse_accum.saturating_add(delta) <= hyst {
                    self.edge_entry = Some(EdgeEntry {
                        reverse_accum: entry.reverse_accum.saturating_add(delta),
                        ..entry
                    });
                    return StepResult::unchanged(&current_id, self.cursor);
                }
            }
            self.edge_entry = None;
        }

        let hyst = self.config.edge_hysteresis_px.max(0);
        let at_left = cx <= current.x + 4 && dx < 0;
        let at_right = cx >= current.right() - 5 && dx > 0;
        let at_top = cy <= current.y + 4 && dy < 0;
        let at_bottom = cy >= current.bottom() - 5 && dy > 0;

        if at_left || at_right {
            let probe_x = if at_left {
                current.x - 1
            } else {
                current.right()
            };
            if let Some(res) = self.try_cross_horizontal(&current_id, &current, probe_x, cy, hyst) {
                return res;
            }
        }
        if at_top || at_bottom {
            let probe_y = if at_top {
                current.y - 1
            } else {
                current.bottom()
            };
            if let Some(res) = self.try_cross_vertical(&current_id, &current, cx, probe_y, hyst) {
                return res;
            }
        }
        StepResult::unchanged(&current_id, self.cursor)
    }

    fn try_cross_horizontal(
        &mut self,
        current_id: &str,
        current: &CanvasRect,
        nx: i32,
        ny: i32,
        hyst: i32,
    ) -> Option<StepResult> {
        // Apply corner dead-zone only when leaving the local machine; returning
        // from a remote node must always succeed anywhere along the shared edge.
        let dz = if current_id == self.local_node_id {
            self.corner_deadzone_px.min(current.height / 4)
        } else {
            0
        };
        if dz > 0 && (ny < current.y + dz || ny >= current.bottom() - dz) {
            return None;
        }
        let (search_edge, entry_edge) = if nx >= current.right() {
            // Moving right: find the node to our right, and enter through its
            // left edge.
            (EdgeSide::Right, EdgeSide::Left)
        } else if nx < current.x {
            // Moving left: find the node to our left, and enter through its
            // right edge.
            (EdgeSide::Left, EdgeSide::Right)
        } else {
            return None;
        };
        let target = self.find_neighbor(current_id, search_edge)?;
        Some(self.enter_neighbor(current_id, target, entry_edge, ny, hyst))
    }

    fn try_cross_vertical(
        &mut self,
        current_id: &str,
        current: &CanvasRect,
        nx: i32,
        ny: i32,
        hyst: i32,
    ) -> Option<StepResult> {
        let dz = if current_id == self.local_node_id {
            self.corner_deadzone_px.min(current.width / 4)
        } else {
            0
        };
        if dz > 0 && (nx < current.x + dz || nx >= current.right() - dz) {
            return None;
        }
        let (search_edge, entry_edge) = if ny >= current.bottom() {
            // Moving down: find the node below, enter through its top edge.
            (EdgeSide::Bottom, EdgeSide::Top)
        } else if ny < current.y {
            // Moving up: find the node above, enter through its bottom edge.
            (EdgeSide::Top, EdgeSide::Bottom)
        } else {
            return None;
        };
        let target = self.find_neighbor(current_id, search_edge)?;
        Some(self.enter_neighbor(current_id, target, entry_edge, nx, hyst))
    }

    fn enter_neighbor(
        &mut self,
        current_id: &str,
        target_idx: usize,
        edge: EdgeSide,
        along: i32,
        hyst: i32,
    ) -> StepResult {
        let target_id = self.nodes[target_idx].node_id.clone();
        let target = self.node_bounds(&target_id).expect("neighbor has bounds");
        let norm = match edge {
            EdgeSide::Left | EdgeSide::Right => {
                ((along - target.y) as f32 / target.height.max(1) as f32).clamp(0.0, 1.0)
            }
            EdgeSide::Top | EdgeSide::Bottom => {
                ((along - target.x) as f32 / target.width.max(1) as f32).clamp(0.0, 1.0)
            }
        };
        let inset = if target_id == self.local_node_id {
            hyst.max(24)
        } else {
            hyst
        };
        let pixel = entry_pixel(target, edge, norm, inset);
        let boundary = match edge {
            EdgeSide::Left => target.x,
            EdgeSide::Right => target.right(),
            EdgeSide::Top => target.y,
            EdgeSide::Bottom => target.bottom(),
        };
        self.focused_node_id = target_id.clone();
        self.cursor = pixel;
        self.edge_entry = Some(EdgeEntry {
            edge,
            boundary,
            reverse_accum: 0,
        });
        StepResult {
            previous_node_id: current_id.to_string(),
            focused_node_id: target_id,
            changed: true,
            crossed_edge: Some(edge),
            norm_pos: Some(norm),
            cursor: pixel,
            target_pixel: Some(pixel),
        }
    }

    fn find_neighbor(&self, from_id: &str, edge: EdgeSide) -> Option<usize> {
        let from = self.node_bounds(from_id)?;
        let mut best: Option<(usize, i32, i32)> = None;
        for (idx, node) in self.nodes.iter().enumerate() {
            if node.node_id == from_id || node.status != PeerStatus::Online {
                continue;
            }
            let Some(bounds) = self.node_bounds(&node.node_id) else {
                continue;
            };
            let (eligible, distance, overlap) = match edge {
                EdgeSide::Left => (
                    bounds.x < from.x
                        && bounds.right() <= from.x + 32
                        && bounds.overlaps_vertical(&from),
                    (from.x - bounds.right()).max(0),
                    overlap_len(from.y, from.bottom(), bounds.y, bounds.bottom()),
                ),
                EdgeSide::Right => (
                    bounds.right() > from.right()
                        && bounds.x >= from.right() - 32
                        && bounds.overlaps_vertical(&from),
                    (bounds.x - from.right()).max(0),
                    overlap_len(from.y, from.bottom(), bounds.y, bounds.bottom()),
                ),
                EdgeSide::Top => (
                    bounds.y < from.y
                        && bounds.bottom() <= from.y + 32
                        && bounds.overlaps_horizontal(&from),
                    (from.y - bounds.bottom()).max(0),
                    overlap_len(from.x, from.right(), bounds.x, bounds.right()),
                ),
                EdgeSide::Bottom => (
                    bounds.bottom() > from.bottom()
                        && bounds.y >= from.bottom() - 32
                        && bounds.overlaps_horizontal(&from),
                    (bounds.y - from.bottom()).max(0),
                    overlap_len(from.x, from.right(), bounds.x, bounds.right()),
                ),
            };
            if !eligible {
                continue;
            }
            let dist = distance.max(0);
            let candidate = (idx, dist, overlap);
            best = match best {
                None => Some(candidate),
                Some(current_best) => {
                    if dist < current_best.1 || (dist == current_best.1 && overlap > current_best.2)
                    {
                        Some(candidate)
                    } else {
                        Some(current_best)
                    }
                }
            };
        }
        best.map(|(idx, _, _)| idx)
    }
}

fn overlap_len(a_start: i32, a_end: i32, b_start: i32, b_end: i32) -> i32 {
    (a_end.min(b_end) - a_start.max(b_start)).max(0)
}

fn clamp_inside_entry(entry: &EdgeEntry, hyst: i32) -> (i32, i32) {
    // Only the axis of the entered edge is clamped; perpendicular stays fluid.
    match entry.edge {
        EdgeSide::Left => (entry.boundary + hyst, i32::MIN),
        EdgeSide::Right => (entry.boundary - 1 - hyst, i32::MIN),
        EdgeSide::Top => (i32::MIN, entry.boundary + hyst),
        EdgeSide::Bottom => (i32::MIN, entry.boundary - 1 - hyst),
    }
}

fn entry_pixel(bounds: CanvasRect, edge: EdgeSide, norm_pos: f32, hyst: i32) -> (i32, i32) {
    let norm = norm_pos.clamp(0.0, 1.0);
    let hyst = hyst.max(0);
    match edge {
        EdgeSide::Left => {
            let inset = hyst.min(bounds.width.saturating_sub(1) / 2);
            let y = bounds.y + (norm * (bounds.height.max(1) - 1) as f32).round() as i32;
            (bounds.x + inset, y)
        }
        EdgeSide::Right => {
            let inset = hyst.min(bounds.width.saturating_sub(1) / 2);
            let y = bounds.y + (norm * (bounds.height.max(1) - 1) as f32).round() as i32;
            (bounds.right() - 1 - inset, y)
        }
        EdgeSide::Top => {
            let inset = hyst.min(bounds.height.saturating_sub(1) / 2);
            let x = bounds.x + (norm * (bounds.width.max(1) - 1) as f32).round() as i32;
            (x, bounds.y + inset)
        }
        EdgeSide::Bottom => {
            let inset = hyst.min(bounds.height.saturating_sub(1) / 2);
            let x = bounds.x + (norm * (bounds.width.max(1) - 1) as f32).round() as i32;
            (x, bounds.bottom() - 1 - inset)
        }
    }
}

fn default_display() -> DisplayRect {
    DisplayRect {
        id: "display-0".to_string(),
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
        scale: 1.0,
        primary: true,
    }
}

/// Local (node-relative) union of display rectangles and the primary display.
fn local_bounds(node: &NodeInfo) -> (CanvasRect, Option<&DisplayRect>) {
    let primary = node
        .displays
        .iter()
        .find(|d| d.primary)
        .or_else(|| node.displays.first());
    if node.displays.is_empty() {
        return (CanvasRect::new(0, 0, 1920, 1080), None);
    }
    let mut iter = node.displays.iter();
    let first = iter.next().expect("non-empty");
    let mut rect = CanvasRect::new(first.x, first.y, first.width as i32, first.height as i32);
    for d in iter {
        rect = rect.union(CanvasRect::new(d.x, d.y, d.width as i32, d.height as i32));
    }
    (rect, primary)
}

fn node_bounds_at(node: &NodeInfo, placement: Option<&NodePlacement>) -> CanvasRect {
    let (local, _) = local_bounds(node);
    let (ox, oy) = placement.map(|p| (p.x, p.y)).unwrap_or((0, 0));
    CanvasRect::new(ox + local.x, oy + local.y, local.width, local.height)
}

/// Slot helper map builder for the common Opt+1..9 use case.
pub fn slots_for_nodes(nodes: &[NodeInfo]) -> BTreeMap<u8, NodeId> {
    nodes
        .iter()
        .take(9)
        .enumerate()
        .map(|(i, n)| ((i + 1) as u8, n.node_id.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meshdesk_proto::{
        ClipboardSyncMode, NodeRole, PeerStatus, DEFAULT_CONTROL_PORT, DEFAULT_INPUT_PORT,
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
            addr: "10.0.0.1".to_string(),
            control_port: DEFAULT_CONTROL_PORT,
            input_port: DEFAULT_INPUT_PORT,
            displays,
            status: PeerStatus::Online,
            rtt_ms: Some(5.0),
            clipboard_mode: ClipboardSyncMode::Bidirectional,
            scroll_invert: false,
            ssh_enabled: false,
            is_local,
            is_elevated: false,
            has_accessibility: true,
            supports_mac_raw_events: os == OsKind::MacOs,
        }
    }

    fn three_node_router() -> TopologyRouter {
        let mac = node(
            "mac",
            OsKind::MacOs,
            vec![display("mac-main", 0, 0, 1920, 1080, true)],
            true,
        );
        let win = node(
            "win",
            OsKind::Windows,
            vec![
                display("win-left", 0, 0, 2560, 1440, true),
                display("win-right", 2560, 0, 2560, 1440, false),
            ],
            false,
        );
        let linux = node(
            "linux",
            OsKind::Linux,
            vec![display("linux-main", 0, 0, 1920, 1080, true)],
            false,
        );
        let nodes = vec![mac, win, linux];
        let config = TopologyConfig {
            placements: Vec::new(),
            edge_hysteresis_px: 12,
            hotkey_slots: slots_for_nodes(&nodes),
            updated_at_ms: 0,
        };
        TopologyRouter::new("mac".to_string(), nodes, config)
    }

    #[test]
    fn auto_layout_is_contiguous_and_spans_multi_display_nodes() {
        let router = three_node_router();
        let mac = router.node_bounds("mac").unwrap();
        let win = router.node_bounds("win").unwrap();
        let linux = router.node_bounds("linux").unwrap();

        assert_eq!(mac, CanvasRect::new(0, 0, 1920, 1080));
        assert_eq!(win, CanvasRect::new(1920, 0, 5120, 1440));
        assert_eq!(linux, CanvasRect::new(7040, 0, 1920, 1080));

        let canvas = router.canvas_bounds().unwrap();
        assert_eq!(canvas, CanvasRect::new(0, 0, 8960, 1440));
        assert_eq!(router.focused_node_id(), "mac");
        assert!(router.is_local_focused());
    }

    #[test]
    fn crossing_right_through_all_nodes() {
        let mut router = three_node_router();

        // Mac -> Windows.
        let mac = router.node_bounds("mac").unwrap();
        router.set_cursor(mac.right() - 1, mac.center().1);
        let step = router.step_cursor(2, 0);
        assert!(step.changed);
        assert_eq!(step.previous_node_id, "mac");
        assert_eq!(step.focused_node_id, "win");
        assert_eq!(step.crossed_edge, Some(EdgeSide::Left));
        assert!(step.norm_pos.unwrap() > 0.0 && step.norm_pos.unwrap() < 1.0);
        assert_eq!(step.target_pixel, Some(step.cursor));
        assert_eq!(router.focused_node_id(), "win");
        assert!(!router.is_local_focused());

        // Windows -> Linux, starting at the far right of the second display.
        let win = router.node_bounds("win").unwrap();
        router.set_cursor(win.right() - 1, win.center().1);
        let step = router.step_cursor(3, 0);
        assert!(step.changed);
        assert_eq!(step.previous_node_id, "win");
        assert_eq!(step.focused_node_id, "linux");
        assert_eq!(step.crossed_edge, Some(EdgeSide::Left));
    }

    #[test]
    fn crossing_right_to_left_and_hysteresis_prevents_bounce() {
        let mut router = three_node_router();
        assert!(router.focus_node("linux"));

        // Linux -> Windows (moving left, entering the target's right edge).
        let linux = router.node_bounds("linux").unwrap();
        router.set_cursor(linux.x, linux.center().1);
        let step = router.step_cursor(-2, 0);
        assert!(step.changed);
        assert_eq!(step.focused_node_id, "win");
        assert_eq!(step.crossed_edge, Some(EdgeSide::Right));
        let entry_x = router.cursor().0;
        let win = router.node_bounds("win").unwrap();
        assert_eq!(entry_x, win.right() - 1 - 12);

        // A small jitter back toward Linux must be swallowed by hysteresis.
        let bounce = router.step_cursor(5, 0);
        assert!(!bounce.changed);
        assert_eq!(bounce.focused_node_id, "win");
        assert_eq!(router.cursor().0, entry_x);

        // Moving inward clears the latch, so normal routing resumes.
        let inward = router.step_cursor(-40, 0);
        assert!(!inward.changed);
        assert_eq!(router.focused_node_id(), "win");
        assert!(router.cursor().0 < entry_x - 20);
    }

    #[test]
    fn no_bounce_without_neighbor_clamps_inside_node() {
        let mut router = three_node_router();
        assert!(router.focus_node("mac"));
        let mac = router.node_bounds("mac").unwrap();
        router.set_cursor(mac.x, mac.center().1);
        let step = router.step_cursor(-100, 0);
        assert!(!step.changed);
        assert_eq!(step.focused_node_id, "mac");
        assert_eq!(router.cursor().0, mac.x);

        router.set_cursor(mac.right() - 1, mac.center().1);
        let step = router.step_cursor(100, 0);
        assert!(step.changed);
        assert_eq!(step.focused_node_id, "win");
    }

    #[test]
    fn focus_by_slot_and_focus_node() {
        let mut router = three_node_router();
        assert_eq!(router.focus_by_slot(2), Some("win".to_string()));
        assert_eq!(router.focused_node_id(), "win");
        assert_eq!(router.focus_by_slot(3), Some("linux".to_string()));
        assert_eq!(router.focus_by_slot(9), None);
        assert_eq!(router.focus_by_slot(0), None);
        assert!(router.focus_node("mac"));
        assert_eq!(router.focused_node_id(), "mac");
        assert!(!router.focus_node("does-not-exist"));
    }

    #[test]
    fn normalized_entry_translation() {
        let router = three_node_router();
        let win = router.node_bounds("win").unwrap();
        let (x, y) = router.entry_target("win", EdgeSide::Left, 0.25).unwrap();
        assert_eq!(x, win.x + 12);
        assert_eq!(y, win.y + (0.25 * (win.height - 1) as f32).round() as i32);
        let (_, top_y) = router.entry_target("win", EdgeSide::Top, 0.5).unwrap();
        assert_eq!(top_y, win.y + 12);
        // Out-of-range normalization is clamped, not extrapolated.
        let (_, clamped_y) = router.entry_target("win", EdgeSide::Left, 4.0).unwrap();
        assert_eq!(clamped_y, win.bottom() - 1);
    }

    #[test]
    fn multi_display_node_is_one_canvas_footprint() {
        let router = three_node_router();
        let win = router.node_bounds("win").unwrap();
        assert_eq!(win.width, 5120);
        assert!(win.contains(1960, 100));
        // Both displays are part of the same node, so no internal edge
        // crossing occurs between them.
        let mut router = router;
        assert!(router.focus_node("win"));
        router.set_cursor(2559, 700);
        let step = router.step_cursor(2, 0);
        assert!(!step.changed);
        assert_eq!(router.focused_node_id(), "win");
    }

    #[test]
    fn empty_router_is_safe() {
        let mut router = TopologyRouter::empty("local".to_string(), OsKind::Linux);
        assert_eq!(router.nodes().len(), 1);
        assert_eq!(router.focused_node_id(), "local");
        let step = router.step_cursor(10, 10);
        assert!(!step.changed);
    }

    #[test]
    fn corner_deadzone_blocks_corner_but_allows_center_crossing() {
        let mut router = three_node_router();
        let mac = router.node_bounds("mac").unwrap();
        // Top corner within 48px deadzone is blocked.
        router.set_cursor(mac.right() - 1, mac.y + 8);
        let corner_step = router.step_cursor(20, 0);
        assert!(!corner_step.changed);
        assert_eq!(router.focused_node_id(), "mac");

        // Center crosses cleanly.
        router.set_cursor(mac.right() - 1, mac.center().1);
        let center_step = router.step_cursor(20, 0);
        assert!(center_step.changed);
        assert_eq!(center_step.focused_node_id, "win");
    }

    #[test]
    fn offline_neighbor_does_not_trap_cursor() {
        let mut router = three_node_router();
        let mut updated = router.nodes().to_vec();
        updated[1].status = PeerStatus::Offline;
        router.set_nodes(updated.clone());
        let mac = router.node_bounds("mac").unwrap();
        router.set_cursor(mac.right() - 1, mac.center().1);
        // Offline middle node ("win") is skipped and focus jumps directly to online "linux".
        let step = router.step_cursor(30, 0);
        assert!(step.changed);
        assert_eq!(step.focused_node_id, "linux");
        assert_eq!(router.focus_by_slot(2), None);

        // When every neighbor is offline, focus stays on local "mac".
        assert!(router.focus_node("mac"));
        updated[2].status = PeerStatus::Offline;
        router.set_nodes(updated);
        router.set_cursor(mac.right() - 1, mac.center().1);
        let blocked = router.step_cursor(30, 0);
        assert!(!blocked.changed);
        assert_eq!(router.focused_node_id(), "mac");
    }

    #[test]
    fn local_cursor_at_edge_crosses_into_remote_neighbor() {
        let mut router = three_node_router();
        let mac = router.node_bounds("mac").unwrap();
        let step = router.handle_local_cursor(mac.width - 1, mac.center().1, 10, 0);
        assert!(step.changed);
        assert_eq!(step.focused_node_id, "win");
        assert_eq!(step.crossed_edge, Some(EdgeSide::Left));
    }

    #[test]
    fn partial_placements_append_new_nodes_without_overlapping_local() {
        let mac = node(
            "mac",
            OsKind::MacOs,
            vec![display("mac-main", 0, 0, 1920, 1080, true)],
            true,
        );
        let win = node(
            "win",
            OsKind::Windows,
            vec![display("win-main", 0, 0, 2560, 1440, true)],
            false,
        );
        let config = TopologyConfig {
            placements: vec![NodePlacement {
                node_id: "mac".to_string(),
                x: 0,
                y: 0,
            }],
            edge_hysteresis_px: 12,
            hotkey_slots: BTreeMap::new(),
            updated_at_ms: 0,
        };
        let mut router = TopologyRouter::new("mac".to_string(), vec![mac.clone()], config);
        router.set_nodes(vec![mac, win]);
        let mac_rect = router.node_bounds("mac").unwrap();
        let win_rect = router.node_bounds("win").unwrap();
        assert_eq!(mac_rect, CanvasRect::new(0, 0, 1920, 1080));
        assert_eq!(win_rect, CanvasRect::new(1920, 0, 2560, 1440));
    }

    #[test]
    fn focus_rejects_offline_peer_and_resets_when_focused_peer_drops() {
        let mut router = three_node_router();
        assert!(router.focus_node("win"));
        assert_eq!(router.focused_node_id(), "win");

        let mut updated = router.nodes().to_vec();
        updated[1].status = PeerStatus::Offline;
        router.set_nodes(updated);
        assert_eq!(router.focused_node_id(), "mac");
        assert!(router.is_local_focused());
        assert!(!router.focus_node("win"));
    }

    #[test]
    fn returning_from_remote_ignores_corner_deadzone_and_lands_24px_inside_local() {
        let mut router = three_node_router();
        assert!(router.focus_node("win"));
        let win = router.node_bounds("win").unwrap();
        let mac = router.node_bounds("mac").unwrap();

        // Push left inside the top 8px corner of remote "win" — must STILL cross back to local.
        router.set_cursor(win.x, win.y + 8);
        let step = router.step_cursor(-10, 0);
        assert!(step.changed);
        assert_eq!(step.focused_node_id, "mac");
        assert_eq!(step.crossed_edge, Some(EdgeSide::Right));
        // Lands at least 24px inside local mac's right edge, well clear of edge-probe zone.
        assert!(step.cursor.0 <= mac.right() - 1 - 24);
    }

    #[test]
    fn offline_peer_without_displays_does_not_reset_saved_layout() {
        let mut offline_air = node("air", OsKind::MacOs, Vec::new(), false);
        offline_air.status = PeerStatus::Offline;
        let local_mini = node(
            "mini",
            OsKind::MacOs,
            vec![display("mini-main", 0, 0, 2560, 1440, true)],
            true,
        );
        let win = node(
            "win",
            OsKind::Windows,
            vec![display("win-main", 0, 0, 3840, 2160, true)],
            false,
        );
        // Saved while `air` was a 1440px laptop to the left of `mini`, and `win` on the right.
        let config = TopologyConfig {
            placements: vec![
                NodePlacement {
                    node_id: "air".into(),
                    x: -1440,
                    y: 0,
                },
                NodePlacement {
                    node_id: "mini".into(),
                    x: 0,
                    y: 0,
                },
                NodePlacement {
                    node_id: "win".into(),
                    x: 2560,
                    y: -360,
                },
            ],
            edge_hysteresis_px: 12,
            hotkey_slots: BTreeMap::new(),
            updated_at_ms: 100,
        };
        let router = TopologyRouter::new(
            "mini".into(),
            vec![offline_air, local_mini, win],
            config.clone(),
        );
        // Saved placements for mini and win must be preserved intact despite offline fallback overlap.
        assert_eq!(router.node_bounds("mini"), Some(CanvasRect::new(0, 0, 2560, 1440)));
        assert_eq!(router.node_bounds("win"), Some(CanvasRect::new(2560, -360, 3840, 2160)));
    }
}
