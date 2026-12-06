import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Copy,
  Crosshair,
  LayoutGrid,
  Maximize2,
  Minus,
  Monitor,
  Plus,
  RotateCcw,
  Save,
  Server,
  SquareTerminal,
  Trash2,
} from "lucide-react";
import type { DisplayRect, NodeInfo, NodePlacement, TopologyConfig } from "../types/mesh";
import type { DesktopPageProps } from "../lib/views";
import { api } from "../lib/ipc";
import { clamp, cn, copyText, formatGb, formatMb, osLabel, pct, statusLabel } from "../lib/utils";
import { useMesh } from "../store/MeshProvider";
import { NodeGlyph, OsIcon } from "../components/NodeVisuals";
import { Meter, StatusDot, Switch } from "../components/ui";

interface Point {
  x: number;
  y: number;
}

interface WorldRect {
  x: number;
  y: number;
  width: number;
  height: number;
  right: number;
  bottom: number;
  cx: number;
  cy: number;
}

interface LocalBounds {
  minX: number;
  minY: number;
  width: number;
  height: number;
  displays: DisplayRect[];
}

interface SnapGuide {
  axis: "x" | "y";
  pos: number;
  from: number;
  to: number;
}

interface DragState {
  mode: "node" | "pan";
  nodeId?: string;
  startClientX: number;
  startClientY: number;
  startWorldX: number;
  startWorldY: number;
  startPanX: number;
  startPanY: number;
}

interface CrossingSeam {
  key: string;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  active: boolean;
}

const VIRTUAL_FALLBACK_DISPLAY: DisplayRect = {
  id: "headless-virtual",
  x: 0,
  y: 0,
  width: 1920,
  height: 1080,
  scale: 1,
  primary: true,
};

function getNodeLocalBounds(node: NodeInfo): LocalBounds {
  const displays = node.displays.length > 0 ? node.displays : [VIRTUAL_FALLBACK_DISPLAY];
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const d of displays) {
    minX = Math.min(minX, d.x);
    minY = Math.min(minY, d.y);
    maxX = Math.max(maxX, d.x + d.width);
    maxY = Math.max(maxY, d.y + d.height);
  }
  return {
    minX,
    minY,
    width: Math.max(1, maxX - minX),
    height: Math.max(1, maxY - minY),
    displays,
  };
}

function makeWorldRect(x: number, y: number, width: number, height: number): WorldRect {
  return {
    x,
    y,
    width,
    height,
    right: x + width,
    bottom: y + height,
    cx: x + width / 2,
    cy: y + height / 2,
  };
}

function nodeWorldRect(node: NodeInfo, placement: Point | undefined): WorldRect {
  const local = getNodeLocalBounds(node);
  const ox = placement?.x ?? 0;
  const oy = placement?.y ?? 0;
  return makeWorldRect(ox + local.minX, oy + local.minY, local.width, local.height);
}

function computeContiguousAutoLayout(nodes: NodeInfo[]): Record<string, Point> {
  const next: Record<string, Point> = {};
  let cursorX = 0;
  for (const node of nodes) {
    const local = getNodeLocalBounds(node);
    next[node.node_id] = {
      x: Math.round(cursorX - local.minX),
      y: Math.round(-local.minY),
    };
    cursorX += local.width;
  }
  return next;
}

function normalizePlacements(
  nodes: NodeInfo[],
  saved: NodePlacement[],
): { map: Record<string, Point>; autoCorrected: boolean } {
  if (nodes.length === 0) return { map: {}, autoCorrected: false };
  if (saved.length === 0) {
    return { map: computeContiguousAutoLayout(nodes), autoCorrected: false };
  }

  const map: Record<string, Point> = {};
  const placedNodes: NodeInfo[] = [];
  const missingNodes: NodeInfo[] = [];

  for (const node of nodes) {
    const found = saved.find((item) => item.node_id === node.node_id);
    if (found) {
      map[node.node_id] = { x: found.x, y: found.y };
      placedNodes.push(node);
    } else {
      missingNodes.push(node);
    }
  }

  if (placedNodes.length === 0) {
    return { map: computeContiguousAutoLayout(nodes), autoCorrected: true };
  }

  // Only upgrade legacy small CSS-pixel layouts when two nodes with verified
  // display geometry (online or cached displays) heavily overlap (>50% of the
  // smaller node's area). Never let an offline node without display data wipe
  // a user-saved layout.
  const verifiedRects = placedNodes
    .filter((node) => node.status === "online" || node.displays.length > 0)
    .map((node) => nodeWorldRect(node, map[node.node_id]));
  let heavyOverlap = false;
  for (let i = 0; i < verifiedRects.length && !heavyOverlap; i += 1) {
    for (let j = i + 1; j < verifiedRects.length; j += 1) {
      const a = verifiedRects[i];
      const b = verifiedRects[j];
      const ox = Math.min(a.right, b.right) - Math.max(a.x, b.x);
      const oy = Math.min(a.bottom, b.bottom) - Math.max(a.y, b.y);
      if (ox > 0 && oy > 0) {
        const minArea = Math.max(1, Math.min(a.width * a.height, b.width * b.height));
        if (ox * oy * 2 > minArea) {
          heavyOverlap = true;
          break;
        }
      }
    }
  }
  if (heavyOverlap) {
    return { map: computeContiguousAutoLayout(nodes), autoCorrected: true };
  }

  // Preserve all existing placements and append only newly paired/missing nodes
  // contiguously to the right of the rightmost placed node.
  if (missingNodes.length > 0) {
    let nextX = Math.max(
      0,
      ...placedNodes.map((node) => nodeWorldRect(node, map[node.node_id]).right),
    );
    for (const node of missingNodes) {
      const local = getNodeLocalBounds(node);
      map[node.node_id] = {
        x: Math.round(nextX - local.minX),
        y: Math.round(-local.minY),
      };
      nextX += local.width;
    }
    return { map, autoCorrected: true };
  }

  return { map, autoCorrected: false };
}

function computeUnionBounds(nodes: NodeInfo[], positions: Record<string, Point>): WorldRect {
  if (nodes.length === 0) return makeWorldRect(0, 0, 1920, 1080);
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const node of nodes) {
    const r = nodeWorldRect(node, positions[node.node_id]);
    minX = Math.min(minX, r.x);
    minY = Math.min(minY, r.y);
    maxX = Math.max(maxX, r.right);
    maxY = Math.max(maxY, r.bottom);
  }
  return makeWorldRect(minX, minY, Math.max(1, maxX - minX), Math.max(1, maxY - minY));
}

export function TopologyCanvasPage({ onOpenTerminal }: DesktopPageProps) {
  const { snapshot, execute, toast, selectedNodeId, setSelectedNodeId } = useMesh();
  const viewportRef = useRef<HTMLDivElement | null>(null);
  const [viewportSize, setViewportSize] = useState({ width: 820, height: 620 });
  const [positions, setPositions] = useState<Record<string, Point>>(() =>
    snapshot ? normalizePlacements(snapshot.nodes, snapshot.topology.placements).map : {},
  );
  const [dirty, setDirty] = useState(false);
  const [drag, setDrag] = useState<DragState | null>(null);
  const [snapGuides, setSnapGuides] = useState<SnapGuide[]>([]);
  const [zoomMul, setZoomMul] = useState(1);
  const [pan, setPan] = useState<Point>({ x: 0, y: 0 });
  const [cameraBounds, setCameraBounds] = useState<WorldRect | null>(() => {
    if (!snapshot) return null;
    const { map } = normalizePlacements(snapshot.nodes, snapshot.topology.placements);
    return computeUnionBounds(snapshot.nodes, map);
  });
  const [hysteresisDraft, setHysteresisDraft] = useState(
    () => snapshot?.topology.edge_hysteresis_px ?? 12,
  );

  const nodes = snapshot?.nodes ?? [];
  const placementKey = snapshot?.topology.placements
    .map((placement) => `${placement.node_id}:${placement.x}:${placement.y}`)
    .join("|");
  const nodeIdsKey = nodes.map((n) => n.node_id).join("|");
  const dirtyRef = useRef(dirty);
  dirtyRef.current = dirty;
  const lastAppliedPlacementKeyRef = useRef<string | undefined>(placementKey);

  useEffect(() => {
    const el = viewportRef.current;
    if (!el) return;
    const update = () => {
      setViewportSize({
        width: Math.max(320, el.clientWidth),
        height: Math.max(280, el.clientHeight),
      });
    };
    update();
    const observer = new ResizeObserver(update);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!snapshot) return;
    const placementChanged = placementKey !== lastAppliedPlacementKeyRef.current;
    lastAppliedPlacementKeyRef.current = placementKey;
    if (!placementChanged && dirtyRef.current) {
      // Preserve in-progress unsaved drags when background peers connect/disconnect.
      setPositions((prev) => {
        const missing = snapshot.nodes.filter((n) => !prev[n.node_id]);
        if (missing.length === 0) return prev;
        const next = { ...prev };
        let nextX = Math.max(
          0,
          ...snapshot.nodes
            .filter((n) => prev[n.node_id])
            .map((n) => nodeWorldRect(n, prev[n.node_id]).right),
        );
        for (const node of missing) {
          const local = getNodeLocalBounds(node);
          next[node.node_id] = {
            x: Math.round(nextX - local.minX),
            y: Math.round(-local.minY),
          };
          nextX += local.width;
        }
        return next;
      });
      return;
    }
    const { map, autoCorrected } = normalizePlacements(
      snapshot.nodes,
      snapshot.topology.placements,
    );
    setPositions(map);
    setCameraBounds(computeUnionBounds(snapshot.nodes, map));
    setZoomMul(1);
    setPan({ x: 0, y: 0 });
    setDirty(autoCorrected);
    setHysteresisDraft(snapshot.topology.edge_hysteresis_px);
  }, [placementKey, nodeIdsKey]);

  const activeBounds = useMemo(
    () => cameraBounds ?? computeUnionBounds(nodes, positions),
    [cameraBounds, nodes, positions],
  );

  const fitScale = useMemo(() => {
    const padX = 128;
    const padY = 148;
    const availW = Math.max(280, viewportSize.width - padX);
    const availH = Math.max(220, viewportSize.height - padY);
    return clamp(Math.min(availW / activeBounds.width, availH / activeBounds.height), 0.035, 0.24);
  }, [activeBounds.width, activeBounds.height, viewportSize.width, viewportSize.height]);

  const scale = clamp(fitScale * zoomMul, 0.03, 0.35);

  const worldToScreen = useCallback(
    (wx: number, wy: number): Point => ({
      x: viewportSize.width / 2 + pan.x - 18 + (wx - activeBounds.cx) * scale,
      y: viewportSize.height / 2 + pan.y + (wy - activeBounds.cy) * scale - 4,
    }),
    [activeBounds.cx, activeBounds.cy, pan.x, pan.y, scale, viewportSize.height, viewportSize.width],
  );

  useEffect(() => {
    if (!drag) return;

    const onMove = (event: PointerEvent) => {
      const dxScreen = event.clientX - drag.startClientX;
      const dyScreen = event.clientY - drag.startClientY;

      if (drag.mode === "pan") {
        setPan({
          x: drag.startPanX + dxScreen,
          y: drag.startPanY + dyScreen,
        });
        return;
      }

      const nodeId = drag.nodeId;
      if (!nodeId) return;
      const draggedNode = nodes.find((n) => n.node_id === nodeId);
      if (!draggedNode) return;

      const local = getNodeLocalBounds(draggedNode);
      let rawOriginX = drag.startWorldX + dxScreen / scale;
      let rawOriginY = drag.startWorldY + dyScreen / scale;

      // Magnetic snap threshold in world pixels (~14 screen px).
      const snapThreshold = Math.round(14 / scale);
      let bestDx = Infinity;
      let bestDy = Infinity;
      let guideX: SnapGuide | null = null;
      let guideY: SnapGuide | null = null;

      const candRect = makeWorldRect(
        rawOriginX + local.minX,
        rawOriginY + local.minY,
        local.width,
        local.height,
      );

      for (const other of nodes) {
        if (other.node_id === nodeId) continue;
        const oRect = nodeWorldRect(other, positions[other.node_id]);

        // Snap X: touching left/right edges & aligning left/right edges
        const xCandidates: Array<{ target: number; guidePos: number }> = [
          { target: oRect.right, guidePos: oRect.right }, // cand.x -> oRect.right
          { target: oRect.x - candRect.width, guidePos: oRect.x }, // cand.right -> oRect.x
          { target: oRect.x, guidePos: oRect.x },
          { target: oRect.right - candRect.width, guidePos: oRect.right },
        ];
        for (const c of xCandidates) {
          const delta = c.target - candRect.x;
          if (Math.abs(delta) <= snapThreshold && Math.abs(delta) < Math.abs(bestDx)) {
            bestDx = delta;
            guideX = {
              axis: "x",
              pos: c.guidePos,
              from: Math.min(candRect.y, oRect.y) - 180,
              to: Math.max(candRect.bottom, oRect.bottom) + 180,
            };
          }
        }

        // Snap Y: touching top/bottom & aligning top/bottom/center
        const yCandidates: Array<{ target: number; guidePos: number }> = [
          { target: oRect.y, guidePos: oRect.y },
          { target: oRect.bottom - candRect.height, guidePos: oRect.bottom },
          { target: oRect.cy - candRect.height / 2, guidePos: oRect.cy },
          { target: oRect.bottom, guidePos: oRect.bottom }, // cand.y -> oRect.bottom
          { target: oRect.y - candRect.height, guidePos: oRect.y }, // cand.bottom -> oRect.y
        ];
        for (const c of yCandidates) {
          const delta = c.target - candRect.y;
          if (Math.abs(delta) <= snapThreshold && Math.abs(delta) < Math.abs(bestDy)) {
            bestDy = delta;
            guideY = {
              axis: "y",
              pos: c.guidePos,
              from: Math.min(candRect.x, oRect.x) - 180,
              to: Math.max(candRect.right, oRect.right) + 180,
            };
          }
        }
      }

      const guides: SnapGuide[] = [];
      if (Math.abs(bestDx) <= snapThreshold && guideX) {
        rawOriginX += bestDx;
        guides.push(guideX);
      }
      if (Math.abs(bestDy) <= snapThreshold && guideY) {
        rawOriginY += bestDy;
        guides.push(guideY);
      }

      setSnapGuides(guides);
      setPositions((prev) => ({
        ...prev,
        [nodeId]: { x: Math.round(rawOriginX), y: Math.round(rawOriginY) },
      }));
      setDirty(true);
    };

    const onUp = () => {
      setDrag(null);
      setSnapGuides([]);
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
    };
  }, [drag, nodes, positions, scale]);

  const crossingSeams = useMemo<CrossingSeam[]>(() => {
    if (!snapshot) return [];
    const seams: CrossingSeam[] = [];
    const tol = 6;
    for (let i = 0; i < nodes.length; i += 1) {
      for (let j = i + 1; j < nodes.length; j += 1) {
        const na = nodes[i];
        const nb = nodes[j];
        const a = nodeWorldRect(na, positions[na.node_id]);
        const b = nodeWorldRect(nb, positions[nb.node_id]);
        const active =
          snapshot.kvm_enabled &&
          (na.node_id === snapshot.focused_node_id || nb.node_id === snapshot.focused_node_id);

        const overlapYStart = Math.max(a.y, b.y);
        const overlapYEnd = Math.min(a.bottom, b.bottom);
        if (overlapYEnd > overlapYStart + 40) {
          if (Math.abs(a.right - b.x) <= tol) {
            seams.push({
              key: `${na.node_id}-${nb.node_id}-lr`,
              x1: (a.right + b.x) / 2,
              y1: overlapYStart,
              x2: (a.right + b.x) / 2,
              y2: overlapYEnd,
              active,
            });
          } else if (Math.abs(b.right - a.x) <= tol) {
            seams.push({
              key: `${nb.node_id}-${na.node_id}-lr`,
              x1: (b.right + a.x) / 2,
              y1: overlapYStart,
              x2: (b.right + a.x) / 2,
              y2: overlapYEnd,
              active,
            });
          }
        }

        const overlapXStart = Math.max(a.x, b.x);
        const overlapXEnd = Math.min(a.right, b.right);
        if (overlapXEnd > overlapXStart + 40) {
          if (Math.abs(a.bottom - b.y) <= tol) {
            seams.push({
              key: `${na.node_id}-${nb.node_id}-tb`,
              x1: overlapXStart,
              y1: (a.bottom + b.y) / 2,
              x2: overlapXEnd,
              y2: (a.bottom + b.y) / 2,
              active,
            });
          } else if (Math.abs(b.bottom - a.y) <= tol) {
            seams.push({
              key: `${nb.node_id}-${na.node_id}-tb`,
              x1: overlapXStart,
              y1: (b.bottom + a.y) / 2,
              x2: overlapXEnd,
              y2: (b.bottom + a.y) / 2,
              active,
            });
          }
        }
      }
    }
    return seams;
  }, [nodes, positions, snapshot]);

  const linkLines = useMemo(() => {
    if (!snapshot) return [];
    const localId = snapshot.local_node_id;
    const localNode = nodes.find((n) => n.node_id === localId);
    if (!localNode) return [];
    const fromRect = nodeWorldRect(localNode, positions[localId]);
    const seamPairs = new Set(crossingSeams.map((s) => s.key.split("-").slice(0, -1).join("-")));
    return nodes
      .filter((n) => n.node_id !== localId)
      .filter(
        (n) =>
          !seamPairs.has(`${localId}-${n.node_id}`) && !seamPairs.has(`${n.node_id}-${localId}`),
      )
      .map((remote) => {
        const toRect = nodeWorldRect(remote, positions[remote.node_id]);
        const active =
          snapshot.kvm_enabled &&
          (localId === snapshot.focused_node_id || remote.node_id === snapshot.focused_node_id);
        return {
          id: `${localId}-${remote.node_id}`,
          from: { x: fromRect.cx, y: fromRect.cy },
          to: { x: toRect.cx, y: toRect.cy },
          active,
          rtt: remote.rtt_ms,
        };
      });
  }, [crossingSeams, nodes, positions, snapshot]);

  // Precompute screen-space node geometries and collision-free nameplate positions
  // so floating device pills never overlap each other or neighboring monitor boxes.
  const renderedNodes = useMemo(() => {
    const items = nodes.map((node) => {
      const localBounds = getNodeLocalBounds(node);
      const placement = positions[node.node_id] ?? { x: 0, y: 0 };
      const worldBox = nodeWorldRect(node, placement);
      const topLeft = worldToScreen(worldBox.x, worldBox.y);
      const isHeadless = node.role === "headless";
      const hasUnknownDisplays = !isHeadless && node.displays.length === 0;
      const boxW =
        isHeadless || hasUnknownDisplays
          ? Math.max(112, worldBox.width * scale)
          : Math.max(84, worldBox.width * scale);
      const boxH =
        isHeadless || hasUnknownDisplays
          ? Math.max(64, worldBox.height * scale)
          : Math.max(52, worldBox.height * scale);
      return {
        node,
        localBounds,
        worldBox,
        topLeft,
        isHeadless,
        hasUnknownDisplays,
        boxW,
        boxH,
      };
    });

    const pillHeight = 24;
    const pillGap = 7;
    const tierStep = 28;
    const intersectsAnyBox = (
      x1: number,
      y1: number,
      x2: number,
      y2: number,
      ignoreId: string,
    ) =>
      items.some((other) => {
        if (other.node.node_id === ignoreId) return false;
        const ox1 = other.topLeft.x - 2;
        const oy1 = other.topLeft.y - 2;
        const ox2 = other.topLeft.x + other.boxW + 2;
        const oy2 = other.topLeft.y + other.boxH + 2;
        return x1 < ox2 && x2 > ox1 && y1 < oy2 && y2 > oy1;
      });

    const layoutMeta: Record<
      string,
      { side: "above" | "below"; tier: number; maxWidth: number }
    > = {};
    const placedPills: Array<{
      side: "above" | "below";
      x1: number;
      x2: number;
      y: number;
      tier: number;
    }> = [];

    const ordered = [...items].sort((a, b) => a.topLeft.x - b.topLeft.x || a.topLeft.y - b.topLeft.y);
    for (const item of ordered) {
      const maxWidth = Math.max(96, Math.floor(item.boxW - 6));
      const cx = item.topLeft.x + item.boxW / 2;
      const x1 = cx - maxWidth / 2;
      const x2 = cx + maxWidth / 2;

      const aboveY = item.topLeft.y - pillGap - pillHeight;
      const belowY = item.topLeft.y + item.boxH + pillGap;
      const aboveBlocked = intersectsAnyBox(x1, aboveY, x2, aboveY + pillHeight, item.node.node_id);
      const belowBlocked = intersectsAnyBox(x1, belowY, x2, belowY + pillHeight, item.node.node_id);
      const side: "above" | "below" = aboveBlocked && !belowBlocked ? "below" : "above";
      const baseY = side === "above" ? aboveY : belowY;

      let tier = 0;
      while (tier < 3) {
        const y = side === "above" ? baseY - tier * tierStep : baseY + tier * tierStep;
        const collidesPill = placedPills.some(
          (other) =>
            other.side === side &&
            Math.abs(other.y - y) < pillHeight + 2 &&
            x1 - 4 < other.x2 &&
            x2 + 4 > other.x1,
        );
        if (!collidesPill) {
          placedPills.push({ side, x1, x2, y, tier });
          break;
        }
        tier += 1;
      }

      layoutMeta[item.node.node_id] = { side, tier, maxWidth };
    }

    return items.map((item) => ({
      ...item,
      nameplate: layoutMeta[item.node.node_id] ?? {
        side: "above" as const,
        tier: 0,
        maxWidth: Math.max(96, Math.floor(item.boxW - 6)),
      },
    }));
  }, [nodes, positions, scale, worldToScreen]);

  if (!snapshot) return null;

  const local = nodes.find((node) => node.node_id === snapshot.local_node_id);
  const selected =
    nodes.find((node) => node.node_id === selectedNodeId) ??
    nodes.find((node) => node.node_id === snapshot.focused_node_id) ??
    local ??
    nodes[0];

  const startNodeDrag = (event: React.PointerEvent<HTMLDivElement>, node: NodeInfo) => {
    if (event.button !== 0) return;
    event.stopPropagation();
    setSelectedNodeId(node.node_id);
    const point = positions[node.node_id] ?? { x: 0, y: 0 };
    setDrag({
      mode: "node",
      nodeId: node.node_id,
      startClientX: event.clientX,
      startClientY: event.clientY,
      startWorldX: point.x,
      startWorldY: point.y,
      startPanX: pan.x,
      startPanY: pan.y,
    });
    event.preventDefault();
  };

  const startCanvasPan = (event: React.PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    setDrag({
      mode: "pan",
      startClientX: event.clientX,
      startClientY: event.clientY,
      startWorldX: 0,
      startWorldY: 0,
      startPanX: pan.x,
      startPanY: pan.y,
    });
  };

  const buildTopology = (overrideHysteresis?: number): TopologyConfig => {
    const merged = new Map<string, NodePlacement>();
    for (const existing of snapshot.topology.placements) {
      merged.set(existing.node_id, existing);
    }
    for (const node of nodes) {
      merged.set(node.node_id, {
        node_id: node.node_id,
        x: Math.round(positions[node.node_id]?.x ?? 0),
        y: Math.round(positions[node.node_id]?.y ?? 0),
      });
    }
    return {
      placements: Array.from(merged.values()),
      edge_hysteresis_px: overrideHysteresis ?? snapshot.topology.edge_hysteresis_px,
      hotkey_slots: snapshot.topology.hotkey_slots,
      updated_at_ms: snapshot.topology.updated_at_ms,
    };
  };

  const saveLayout = async () => {
    const saved = await execute(() => api.updateTopology(buildTopology()), {
      success: "拓扑布局已保存",
    });
    if (saved) setDirty(false);
  };

  const fitToView = () => {
    setCameraBounds(computeUnionBounds(nodes, positions));
    setZoomMul(1);
    setPan({ x: 0, y: 0 });
  };

  const autoArrange = () => {
    const next = computeContiguousAutoLayout(nodes);
    setPositions(next);
    setCameraBounds(computeUnionBounds(nodes, next));
    setZoomMul(1);
    setPan({ x: 0, y: 0 });
    setDirty(true);
    toast("已按实际显示器比例无缝排列，保存后生效", "info");
  };

  const resetLayout = () => {
    const { map } = normalizePlacements(nodes, snapshot.topology.placements);
    setPositions(map);
    setCameraBounds(computeUnionBounds(nodes, map));
    setZoomMul(1);
    setPan({ x: 0, y: 0 });
    setDirty(false);
    toast("已还原到上次保存的布局", "info");
  };

  const assignSlot = (slot: number) => {
    if (!selected) return;
    const next: Record<number, string> = {};
    for (const [key, id] of Object.entries(snapshot.topology.hotkey_slots)) {
      if (id !== selected.node_id) next[Number(key)] = id;
    }
    if (snapshot.topology.hotkey_slots[slot] !== selected.node_id) next[slot] = selected.node_id;
    void execute(
      () =>
        api.updateTopology({
          ...buildTopology(),
          hotkey_slots: next,
        }),
      {
        success:
          snapshot.topology.hotkey_slots[slot] === selected.node_id
            ? `已清除 Opt+${slot}`
            : `${selected.name} → Opt+${slot}`,
      },
    );
  };

  const saveHysteresis = (nextPx: number) => {
    const clamped = clamp(Math.round(nextPx), 0, 80);
    setHysteresisDraft(clamped);
    void execute(() => api.updateTopology(buildTopology(clamped)), {
      success: `边缘防抖已设为 ${clamped}px`,
    });
  };

  const currentSlot = selected
    ? Object.entries(snapshot.topology.hotkey_slots).find(([, id]) => id === selected.node_id)?.[0]
    : null;

  return (
    <div className="flex h-full min-h-0 w-full overflow-hidden">
      <section className="relative flex min-w-0 flex-1 flex-col overflow-hidden">
        {/* Top-left subtle HUD */}
        <div className="pointer-events-none absolute left-3.5 top-3.5 z-20 flex items-center gap-2">
          <div className="floating-pill pointer-events-auto flex h-7 items-center gap-2 px-2.5">
            <span className="h-2 w-2 rounded-full bg-emerald-400" />
            <span className="text-[11.5px] font-medium text-slate-200">
              {nodes.filter((node) => node.status === "online").length}/{nodes.length} 在线
            </span>
            <span className="h-3 w-px bg-white/10" />
            <span className="mono text-[11px] text-[#8f97a6]">
              边缘防抖 {snapshot.topology.edge_hysteresis_px}px
            </span>
          </div>

          {dirty ? (
            <div className="floating-pill pointer-events-auto flex h-7 items-center gap-1.5 border-amber-400/30 bg-amber-500/10 px-2.5">
              <span className="h-1.5 w-1.5 rounded-full bg-amber-400" />
              <span className="text-[11.5px] font-medium text-amber-200">布局未保存</span>
            </div>
          ) : null}
        </div>

        {/* Canvas viewport */}
        <div
          ref={viewportRef}
          onPointerDown={startCanvasPan}
          onWheel={(event) => {
            if (event.ctrlKey || event.metaKey) {
              event.preventDefault();
              setZoomMul((prev) => clamp(prev * (event.deltaY < 0 ? 1.1 : 0.91), 0.4, 2.5));
            }
          }}
          className={cn(
            "dot-grid relative min-h-0 flex-1 overflow-hidden",
            drag?.mode === "pan" ? "cursor-grabbing" : "cursor-grab",
          )}
        >
          {/* SVG links, snap guides & edge crossing seams */}
          <svg
            className="pointer-events-none absolute inset-0 z-10 h-full w-full"
            aria-hidden="true"
          >
            {/* Dashed hub links when separated */}
            {linkLines.map((link) => {
              const p1 = worldToScreen(link.from.x, link.from.y);
              const p2 = worldToScreen(link.to.x, link.to.y);
              const mx = (p1.x + p2.x) / 2;
              const my = (p1.y + p2.y) / 2 - Math.min(48, Math.abs(p2.x - p1.x) * 0.1);
              return (
                <g key={link.id}>
                  <path
                    d={`M ${p1.x} ${p1.y} Q ${mx} ${my} ${p2.x} ${p2.y}`}
                    fill="none"
                    stroke={link.active ? "rgba(16, 185, 129, 0.5)" : "rgba(148, 163, 184, 0.2)"}
                    strokeWidth={1.25}
                    strokeDasharray="4 4"
                  />
                  {link.rtt != null ? (
                    <g transform={`translate(${mx - 24}, ${my - 9})`}>
                      <rect
                        width="48"
                        height="18"
                        rx="5"
                        fill="#13161c"
                        stroke="rgba(255,255,255,0.12)"
                      />
                      <text
                        x="24"
                        y="12"
                        textAnchor="middle"
                        fill={link.active ? "#6ee7b7" : "#8f97a6"}
                        fontSize="10"
                        fontFamily="ui-monospace, monospace"
                      >
                        {link.rtt.toFixed(1)}ms
                      </text>
                    </g>
                  ) : null}
                </g>
              );
            })}

            {/* Magnetic alignment guides during drag */}
            {snapGuides.map((guide, idx) => {
              if (guide.axis === "x") {
                const a = worldToScreen(guide.pos, guide.from);
                const b = worldToScreen(guide.pos, guide.to);
                return (
                  <line
                    key={`gx-${idx}`}
                    x1={a.x}
                    y1={a.y}
                    x2={b.x}
                    y2={b.y}
                    stroke="#60a5fa"
                    strokeWidth={1.25}
                    strokeDasharray="4 3"
                  />
                );
              }
              const a = worldToScreen(guide.from, guide.pos);
              const b = worldToScreen(guide.to, guide.pos);
              return (
                <line
                  key={`gy-${idx}`}
                  x1={a.x}
                  y1={a.y}
                  x2={b.x}
                  y2={b.y}
                  stroke="#60a5fa"
                  strokeWidth={1.25}
                  strokeDasharray="4 3"
                />
              );
            })}

            {/* Glowing cursor-crossing edge seams */}
            {crossingSeams.map((seam) => {
              const p1 = worldToScreen(seam.x1, seam.y1);
              const p2 = worldToScreen(seam.x2, seam.y2);
              return (
                <g key={seam.key}>
                  <line
                    x1={p1.x}
                    y1={p1.y}
                    x2={p2.x}
                    y2={p2.y}
                    stroke={seam.active ? "rgba(16, 185, 129, 0.35)" : "rgba(59, 130, 246, 0.3)"}
                    strokeWidth={6}
                    strokeLinecap="round"
                  />
                  <line
                    x1={p1.x}
                    y1={p1.y}
                    x2={p2.x}
                    y2={p2.y}
                    stroke={seam.active ? "#34d399" : "#60a5fa"}
                    strokeWidth={2}
                    strokeLinecap="round"
                  />
                </g>
              );
            })}
          </svg>

          {/* Proportional device clusters */}
          {renderedNodes.map(
            ({
              node,
              localBounds,
              topLeft,
              isHeadless,
              hasUnknownDisplays,
              boxW,
              boxH,
              nameplate,
            }) => {
              const isFocused = snapshot.focused_node_id === node.node_id;
              const isSelected = selectedNodeId === node.node_id;
              const isDragging = drag?.mode === "node" && drag.nodeId === node.node_id;
              const slot = Object.entries(snapshot.topology.hotkey_slots).find(
                ([, id]) => id === node.node_id,
              )?.[0];
              const statusSuffix = node.is_local
                ? ""
                : node.rtt_ms != null
                  ? `${node.rtt_ms.toFixed(1)}ms`
                  : statusLabel(node.status);
              const pillOffsetPx = 7 + nameplate.tier * 28;
              const compactMeta = nameplate.maxWidth < 138;
              const tooltipTitle = [
                node.name,
                node.is_local ? "本机" : statusSuffix,
                slot ? `⌥${slot}` : "",
              ]
                .filter(Boolean)
                .join(" · ");

              return (
                <div
                  key={node.node_id}
                  onPointerDown={(event) => startNodeDrag(event, node)}
                  onClick={(event) => {
                    event.stopPropagation();
                    setSelectedNodeId(node.node_id);
                  }}
                  onDoubleClick={(event) => {
                    event.stopPropagation();
                    onOpenTerminal(node.node_id);
                  }}
                  style={{
                    left: topLeft.x,
                    top: topLeft.y,
                    width: boxW,
                    height: boxH,
                  }}
                  className={cn(
                    "group absolute z-20 select-none touch-none hover:z-30",
                    isDragging ? "cursor-grabbing z-40" : isSelected ? "cursor-grab z-30" : "cursor-grab",
                    node.status === "isolated" && "opacity-70",
                  )}
                >
                  {/* Floating device nameplate (width-clamped & collision-staggered) */}
                  <div
                    title={tooltipTitle}
                    style={{
                      maxWidth: nameplate.maxWidth,
                      ...(nameplate.side === "above"
                        ? { bottom: `calc(100% + ${pillOffsetPx}px)` }
                        : { top: `calc(100% + ${pillOffsetPx}px)` }),
                    }}
                    className={cn(
                      "absolute left-1/2 -translate-x-1/2 flex w-max items-center gap-1 rounded-full border px-2 py-0.5 shadow-lg backdrop-blur-md transition group-hover:z-40 group-hover:!max-w-[280px]",
                      isFocused && snapshot.kvm_enabled
                        ? "border-emerald-400/45 bg-[#10201b]/95 text-emerald-100"
                        : isSelected
                          ? "border-blue-400/50 bg-[#151e2e]/95 text-white"
                          : "border-white/12 bg-[#161a22]/92 text-slate-200",
                    )}
                  >
                    <OsIcon
                      os={node.os}
                      size={11}
                      className={cn(
                        "shrink-0",
                        isFocused && snapshot.kvm_enabled
                          ? "text-emerald-300"
                          : isSelected
                            ? "text-blue-300"
                            : "text-[#8f97a6]",
                      )}
                    />
                    <span className="min-w-0 truncate text-[11px] font-semibold leading-tight">
                      {node.name}
                    </span>
                    {node.is_local && !compactMeta ? (
                      <span className="shrink-0 rounded bg-white/10 px-1 py-0.5 text-[9.5px] leading-none text-slate-200">
                        本机
                      </span>
                    ) : null}
                    {slot && !compactMeta ? (
                      <span className="mono shrink-0 rounded border border-white/12 bg-black/30 px-1 py-0.5 text-[9.5px] leading-none text-[#a3aab8]">
                        ⌥{slot}
                      </span>
                    ) : null}
                    {statusSuffix ? (
                      <span className="mono shrink-0 text-[10px] text-[#8f97a6]">
                        {statusSuffix}
                      </span>
                    ) : null}
                  </div>

                  {/* Headless chassis vs offline desktop placeholder vs multi-display cluster */}
                  {isHeadless ? (
                    <div
                      className={cn(
                        "flex h-full w-full flex-col justify-between overflow-hidden rounded-[9px] border p-2.5 shadow-2xl transition",
                        isFocused && snapshot.kvm_enabled
                          ? "border-emerald-400/65 bg-gradient-to-b from-[#172220] to-[#0f1415] ring-2 ring-emerald-500/20"
                          : isSelected
                            ? "border-blue-400/75 bg-gradient-to-b from-[#1a202d] to-[#11151d] ring-2 ring-blue-500/20"
                            : "border-white/15 bg-gradient-to-b from-[#181c24] to-[#11141a] hover:border-white/25",
                      )}
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="mono flex items-center gap-1.5 text-[10px] font-medium uppercase tracking-wider text-[#8f97a6]">
                          <Server size={11} className="text-amber-400" />
                          Headless
                        </span>
                        <StatusDot status={node.status} />
                      </div>

                      <div className="my-auto space-y-1 opacity-55">
                        <div className="h-1 w-full rounded-full bg-white/[0.06]" />
                        <div className="h-1 w-4/5 rounded-full bg-white/[0.05]" />
                      </div>

                      <div className="mono flex items-center justify-between gap-1 text-[10px] text-[#8f97a6]">
                        <span className="truncate">{node.addr}</span>
                        <span className={node.ssh_enabled ? "text-emerald-300" : "text-[#727a8a]"}>
                          {node.ssh_enabled ? "SSH" : osLabel(node.os)}
                        </span>
                      </div>
                    </div>
                  ) : hasUnknownDisplays ? (
                    <div
                      className={cn(
                        "flex h-full w-full flex-col justify-between overflow-hidden rounded-[7px] border border-dashed p-2 shadow-[0_14px_34px_rgba(0,0,0,0.45)] transition",
                        isSelected
                          ? "border-blue-400/75 bg-gradient-to-b from-[#1a202d]/90 to-[#11151d]/90 ring-2 ring-blue-500/20"
                          : "border-white/20 bg-gradient-to-b from-[#161a24]/85 to-[#0e1118]/85 hover:border-white/35",
                      )}
                    >
                      <div className="flex items-center justify-between gap-1.5">
                        <span className="mono text-[9.5px] text-[#8f97a6]">{osLabel(node.os)}</span>
                        <StatusDot status={node.status} />
                      </div>
                      <div className="my-auto flex flex-col items-center justify-center text-center">
                        <Monitor size={13} className="text-[#727a8a]" />
                        <span className="mono mt-1 text-[9.5px] text-[#7d8696]">
                          离线 · 上线后同步分辨率
                        </span>
                      </div>
                      <span className="mono truncate text-[9.5px] text-[#6d7686]">{node.addr}</span>
                    </div>
                  ) : (
                    localBounds.displays.map((display) => {
                      const dl = (display.x - localBounds.minX) * scale;
                      const dt = (display.y - localBounds.minY) * scale;
                      const dw = Math.max(44, display.width * scale);
                      const dh = Math.max(32, display.height * scale);
                      const showMeta = dw >= 76 && dh >= 48;

                      return (
                        <div
                          key={display.id}
                          style={{ left: dl, top: dt, width: dw, height: dh }}
                          className={cn(
                            "absolute flex flex-col overflow-hidden rounded-[7px] border shadow-[0_14px_34px_rgba(0,0,0,0.5)] transition",
                            node.status === "offline" && "border-dashed opacity-70",
                            isFocused && snapshot.kvm_enabled
                              ? "border-emerald-400/75 bg-gradient-to-b from-[#172824] via-[#111c1a] to-[#0c1211] shadow-[0_0_0_1px_rgba(16,185,129,0.28),0_14px_34px_rgba(0,0,0,0.55)]"
                              : isSelected
                                ? "border-blue-400/80 bg-gradient-to-b from-[#1b2436] via-[#141a26] to-[#0e121a] shadow-[0_0_0_1px_rgba(59,130,246,0.32),0_14px_34px_rgba(0,0,0,0.55)]"
                                : display.primary
                                  ? "border-white/20 bg-gradient-to-b from-[#1a202c] via-[#131720] to-[#0e1118] hover:border-white/35"
                                  : "border-white/14 bg-gradient-to-b from-[#161a24] via-[#11151d] to-[#0d1016] hover:border-white/28",
                          )}
                        >
                          {/* Subtle OS menu strip */}
                          <div
                            className={cn(
                              "flex h-[6px] w-full shrink-0 items-center justify-between px-1.5",
                              display.primary ? "bg-white/[0.06]" : "bg-white/[0.03]",
                            )}
                          >
                            <span className="flex items-center gap-0.5">
                              <span className="h-[2.5px] w-[2.5px] rounded-full bg-white/30" />
                              <span className="h-[2.5px] w-[2.5px] rounded-full bg-white/20" />
                            </span>
                            {display.primary ? (
                              <span className="h-[2px] w-4 rounded-full bg-blue-400/50" />
                            ) : null}
                          </div>

                          {/* Screen label */}
                          <div className="flex flex-1 flex-col items-center justify-center px-1.5 text-center">
                            {showMeta ? (
                              <>
                                <span className="mono text-[11px] font-semibold tracking-tight text-slate-100">
                                  {display.width}×{display.height}
                                </span>
                                <span className="mono mt-0.5 flex items-center gap-1 text-[10px] text-[#8f97a6]">
                                  {display.scale !== 1 ? `@${display.scale}x` : "1x"}
                                  {display.primary ? (
                                    <span className="rounded bg-blue-500/20 px-1 text-[9.5px] text-blue-200">
                                      主屏
                                    </span>
                                  ) : null}
                                </span>
                              </>
                            ) : (
                              <Monitor size={12} className="text-[#8f97a6]" />
                            )}
                          </div>
                        </div>
                      );
                    })
                  )}
                </div>
              );
            },
          )}
        </div>

        {/* Bottom-center glass canvas controls */}
        <div className="pointer-events-none absolute bottom-4 left-1/2 z-20 -translate-x-1/2">
          <div className="floating-pill pointer-events-auto flex h-9 items-center gap-1.5 px-2">
            <button type="button" className="native-btn native-btn-sm" onClick={autoArrange}>
              <LayoutGrid size={12} />
              <span>自动排列</span>
            </button>
            <button type="button" className="native-btn native-btn-sm" onClick={fitToView}>
              <Maximize2 size={12} />
              <span>适应视图</span>
            </button>

            <span className="mx-0.5 h-4 w-px bg-white/10" />

            <button
              type="button"
              className="icon-btn h-6 w-6"
              title="缩小"
              onClick={() => setZoomMul((prev) => clamp(prev * 0.85, 0.4, 2.5))}
            >
              <Minus size={12} />
            </button>
            <span className="mono w-10 text-center text-[11px] text-[#a3aab8]">
              {Math.round(zoomMul * 100)}%
            </span>
            <button
              type="button"
              className="icon-btn h-6 w-6"
              title="放大"
              onClick={() => setZoomMul((prev) => clamp(prev * 1.18, 0.4, 2.5))}
            >
              <Plus size={12} />
            </button>

            <span className="mx-0.5 h-4 w-px bg-white/10" />

            <button
              type="button"
              className="native-btn native-btn-sm"
              onClick={resetLayout}
              disabled={!dirty}
            >
              <RotateCcw size={12} />
              <span>还原</span>
            </button>
            <button
              type="button"
              className={cn("native-btn native-btn-sm", dirty && "native-btn-primary")}
              onClick={() => void saveLayout()}
              disabled={!dirty}
            >
              <Save size={12} />
              <span>保存布局</span>
            </button>
          </div>
        </div>
      </section>

      {/* Right macOS Settings-style Inspector */}
      <aside className="flex w-[300px] shrink-0 flex-col border-l border-hairline bg-sidebar">
        <div className="pane-head pane-head-lg">
          <span className="text-[12.5px] font-semibold text-slate-200">节点检查器</span>
          {selected ? (
            <span className="native-badge">
              {selected.role === "headless" ? "Headless" : `${selected.displays.length} 块屏幕`}
            </span>
          ) : null}
        </div>

        {selected ? (
          <div className="min-h-0 flex-1 space-y-2.5 overflow-y-auto scroll-thin p-3">
            {/* Identity Card */}
            <div className="inspector-card">
              <div className="flex items-start gap-2.5">
                <NodeGlyph
                  os={selected.os}
                  focused={selected.node_id === snapshot.focused_node_id}
                  local={selected.is_local}
                  status={selected.status}
                  size="lg"
                />
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-1.5">
                    <p className="truncate text-[13px] font-semibold text-slate-100">
                      {selected.name}
                    </p>
                  </div>
                  <div className="mt-0.5 flex items-center gap-1.5">
                    <span className="mono text-[11px] text-[#8f97a6]">
                      {selected.addr}:{selected.control_port}
                    </span>
                    <button
                      type="button"
                      className="text-[#727a8a] transition hover:text-slate-200"
                      title="复制节点地址"
                      onClick={async () => {
                        const ok = await copyText(selected.addr);
                        toast(ok ? `已复制 ${selected.addr}` : "复制失败", ok ? "success" : "error");
                      }}
                    >
                      <Copy size={11} />
                    </button>
                  </div>
                </div>
              </div>

              <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
                <span className="native-badge">{osLabel(selected.os)}</span>
                <span className="native-badge">{selected.role}</span>
                <span className="native-badge">
                  <StatusDot status={selected.status} className="h-1.5 w-1.5" />
                  {statusLabel(selected.status)}
                </span>
                {selected.is_local ? (
                  <span className="native-badge border-emerald-500/25 bg-emerald-500/10 text-emerald-300">
                    本机
                  </span>
                ) : null}
              </div>
            </div>

            {/* KVM & Hotkey Card */}
            <div className="inspector-card space-y-3">
              <div className="flex items-center justify-between">
                <span className="panel-label">KVM 控制与快捷槽位</span>
                <span className="mono text-[11px] text-[#8f97a6]">
                  {currentSlot ? `Opt+${currentSlot}` : "未绑定"}
                </span>
              </div>

              <button
                type="button"
                className={cn(
                  "native-btn w-full",
                  selected.node_id !== snapshot.focused_node_id && "native-btn-primary",
                )}
                disabled={selected.status !== "online" || selected.node_id === snapshot.focused_node_id}
                onClick={() =>
                  void execute(() => api.focusNode(selected.node_id), {
                    success: `KVM 焦点 → ${selected.name}`,
                  })
                }
              >
                <Crosshair size={13} />
                <span>
                  {selected.node_id === snapshot.focused_node_id ? "当前已是 KVM 焦点" : "设为 KVM 焦点"}
                </span>
              </button>

              <div className="grid grid-cols-9 gap-1">
                {Array.from({ length: 9 }, (_, index) => index + 1).map((slot) => (
                  <button
                    key={slot}
                    type="button"
                    onClick={() => assignSlot(slot)}
                    className={cn(
                      "flex h-[26px] items-center justify-center rounded-md border font-mono text-[11px] font-medium transition",
                      currentSlot === String(slot)
                        ? "border-blue-400/55 bg-blue-500/22 text-blue-100"
                        : "border-white/10 bg-[#0d0f13] text-[#8f97a6] hover:border-white/20 hover:text-slate-200",
                    )}
                  >
                    {slot}
                  </button>
                ))}
              </div>

              <div className="flex items-center justify-between border-t border-hairline pt-2.5">
                <span className="text-[11.5px] text-[#a3aab8]">边缘防抖距离</span>
                <div className="flex items-center gap-1">
                  <button
                    type="button"
                    className="icon-btn h-6 w-6 border border-white/10 bg-[#0d0f13]"
                    onClick={() => saveHysteresis(hysteresisDraft - 4)}
                  >
                    <Minus size={11} />
                  </button>
                  <span className="mono w-11 text-center text-[11.5px] text-slate-200">
                    {hysteresisDraft}px
                  </span>
                  <button
                    type="button"
                    className="icon-btn h-6 w-6 border border-white/10 bg-[#0d0f13]"
                    onClick={() => saveHysteresis(hysteresisDraft + 4)}
                  >
                    <Plus size={11} />
                  </button>
                </div>
              </div>
            </div>

            {/* Displays Card */}
            <div className="inspector-card space-y-2">
              <div className="panel-label">显示器排布</div>
              {selected.displays.length === 0 ? (
                <p className="mono text-[11.5px] text-[#7d8696]">headless · 无物理显示器</p>
              ) : (
                <div className="space-y-1.5">
                  {selected.displays.map((display) => (
                    <div
                      key={display.id}
                      className="flex items-center gap-2 rounded-md border border-white/[0.06] bg-[#101319] px-2.5 py-2"
                    >
                      <Monitor
                        size={13}
                        className={display.primary ? "text-blue-400" : "text-[#7d8696]"}
                      />
                      <span className="mono min-w-0 flex-1 truncate text-[11.5px] text-slate-200">
                        {display.width}×{display.height}
                      </span>
                      <span className="mono text-[11px] text-[#8f97a6]">@{display.scale}x</span>
                      {display.primary ? (
                        <span className="native-badge h-[18px] border-blue-400/30 bg-blue-500/15 text-blue-200">
                          主屏
                        </span>
                      ) : null}
                    </div>
                  ))}
                </div>
              )}
            </div>

            {/* Input & Sync Card */}
            <div className="inspector-card space-y-2.5">
              <div className="panel-label">输入与同步</div>
              <ToggleRow
                label="滚轮方向反转"
                checked={selected.scroll_invert}
                onChange={(next) =>
                  void execute(() => api.setNodeScrollInvert(selected.node_id, next), {
                    success: `${selected.name} 滚轮方向已${next ? "反转" : "恢复"}`,
                  })
                }
              />
              <div className="border-t border-hairline pt-2.5">
                <span className="mb-1.5 block text-[11.5px] text-[#a3aab8]">剪贴板同步模式</span>
                <div className="seg w-full">
                  {(
                    [
                      ["bidirectional", "双向"],
                      ["send_only", "仅发"],
                      ["paused", "暂停"],
                    ] as const
                  ).map(([mode, label]) => (
                    <button
                      key={mode}
                      type="button"
                      className={cn("seg-btn flex-1", selected.clipboard_mode === mode && "seg-btn-active")}
                      onClick={() =>
                        void execute(() => api.setClipboardMode(selected.node_id, mode), {
                          success: `${selected.name} 剪贴板 → ${label}`,
                        })
                      }
                    >
                      {label}
                    </button>
                  ))}
                </div>
              </div>
            </div>

            {/* Telemetry Card */}
            <div className="inspector-card space-y-2.5">
              <div className="panel-label">实时资源</div>
              {(() => {
                const telemetry = snapshot.telemetry[selected.node_id];
                if (!telemetry) {
                  return <p className="mono text-[11.5px] text-[#7d8696]">等待主机遥测数据…</p>;
                }
                const gpu = telemetry.gpus[0];
                return (
                  <div className="space-y-2.5">
                    <MeterRow
                      label="CPU"
                      value={telemetry.cpu_pct}
                      text={`${telemetry.cpu_pct.toFixed(1)}%`}
                      tone={telemetry.cpu_pct > 82 ? "rose" : "blue"}
                    />
                    <MeterRow
                      label="RAM"
                      value={pct(telemetry.mem_used_mb, telemetry.mem_total_mb)}
                      text={`${formatMb(telemetry.mem_used_mb)} / ${formatMb(telemetry.mem_total_mb)}`}
                      tone="teal"
                    />
                    <MeterRow
                      label="GPU"
                      value={gpu?.util_pct ?? 0}
                      text={
                        gpu
                          ? `${gpu.util_pct.toFixed(0)}% · ${formatMb(gpu.mem_used_mb)}${gpu.temp_c != null ? ` · ${gpu.temp_c.toFixed(0)}°C` : ""}`
                          : "无 GPU"
                      }
                      tone={gpu && gpu.util_pct > 85 ? "rose" : "sky"}
                    />
                    <MeterRow
                      label="Disk"
                      value={pct(telemetry.disk_used_gb, telemetry.disk_total_gb)}
                      text={`${formatGb(telemetry.disk_used_gb)} / ${formatGb(telemetry.disk_total_gb)}`}
                      tone="amber"
                    />
                  </div>
                );
              })()}
            </div>

            {/* Node Services & Actions Card */}
            <div className="inspector-card space-y-2">
              <div className="panel-label">服务与操作</div>
              <ToggleRow
                label="节点网络隔离"
                checked={selected.status === "isolated"}
                disabled={selected.is_local}
                onChange={(next) =>
                  void execute(() => api.setNodeIsolation(selected.node_id, next), {
                    success: next ? `${selected.name} 已隔离` : `${selected.name} 已恢复入网`,
                  })
                }
              />
              <ToggleRow
                label="OpenSSH (sshd)"
                checked={snapshot.telemetry[selected.node_id]?.sshd_running ?? selected.ssh_enabled}
                disabled={selected.status !== "online"}
                onChange={(next) =>
                  void execute(() => api.toggleNodeSshd(selected.node_id, next), {
                    success: `${selected.name} sshd ${next ? "已启用" : "已停止"}`,
                  })
                }
              />

              <div className="grid grid-cols-2 gap-2 border-t border-hairline pt-2.5">
                <button
                  type="button"
                  className="native-btn native-btn-sm"
                  onClick={() => onOpenTerminal(selected.node_id)}
                >
                  <SquareTerminal size={12} />
                  <span>打开终端</span>
                </button>
                <button
                  type="button"
                  className="native-btn native-btn-sm native-btn-danger"
                  disabled={selected.is_local}
                  onClick={() => {
                    if (selected.is_local) return;
                    if (!window.confirm(`从 Mesh 中移除 ${selected.name}？相关 PTY 会话与任务会被清理。`)) return;
                    void execute(() => api.removePeer(selected.node_id), {
                      success: `已移除 ${selected.name}`,
                    });
                  }}
                >
                  <Trash2 size={12} />
                  <span>移除节点</span>
                </button>
              </div>
            </div>
          </div>
        ) : (
          <div className="flex flex-1 items-center justify-center px-4 text-center">
            <p className="text-[12px] text-[#7d8696]">在画布或侧边栏选择一个节点</p>
          </div>
        )}
      </aside>
    </div>
  );
}

function ToggleRow({
  label,
  checked,
  onChange,
  disabled,
}: {
  label: string;
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
}) {
  return (
    <div className="flex h-7 items-center justify-between gap-2">
      <span className="text-[12px] text-[#a3aab8]">{label}</span>
      <Switch checked={checked} onChange={onChange} disabled={disabled} label={label} />
    </div>
  );
}

function MeterRow({
  label,
  value,
  text,
  tone,
}: {
  label: string;
  value: number;
  text: string;
  tone: "blue" | "teal" | "amber" | "rose" | "sky";
}) {
  return (
    <div>
      <div className="flex items-center justify-between gap-2">
        <span className="mono text-[11px] font-medium uppercase text-[#8f97a6]">{label}</span>
        <span className="mono text-[11px] text-slate-300">{text}</span>
      </div>
      <Meter value={value} tone={tone} className="mt-1.5 h-[4px]" />
    </div>
  );
}
