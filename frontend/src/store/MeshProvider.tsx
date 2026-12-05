import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import type {
  AuditEvent,
  ClipboardItem,
  FileTransferRecord,
  FocusPayload,
  HostTelemetry,
  MeshStateSnapshot,
  PtyExitPayload,
  RemapMatrixConfig,
} from "../types/mesh";
import { api } from "../lib/ipc";
import { uid } from "../lib/utils";

export type ToastKind = "success" | "error" | "info";

export interface Toast {
  id: string;
  message: string;
  kind: ToastKind;
}

interface ExecuteOptions {
  success?: string;
  refreshKeymap?: boolean;
  silent?: boolean;
}

interface MeshContextValue {
  snapshot: MeshStateSnapshot | null;
  keymap: RemapMatrixConfig | null;
  loading: boolean;
  error: string | null;
  toasts: Toast[];
  toast: (message: string, kind?: ToastKind) => void;
  dismissToast: (id: string) => void;
  selectedNodeId: string | null;
  setSelectedNodeId: (nodeId: string | null) => void;
  refresh: () => Promise<void>;
  refreshKeymap: () => Promise<void>;
  execute: <T>(operation: () => Promise<T>, options?: ExecuteOptions) => Promise<T | undefined>;
}

const MeshContext = createContext<MeshContextValue | null>(null);

export function MeshProvider({
  children,
  skipKeymap = false,
}: {
  children: ReactNode;
  skipKeymap?: boolean;
}) {
  const [snapshot, setSnapshot] = useState<MeshStateSnapshot | null>(null);
  const [keymap, setKeymap] = useState<RemapMatrixConfig | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const timers = useRef<number[]>([]);

  const dismissToast = useCallback((id: string) => {
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  const toast = useCallback(
    (message: string, kind: ToastKind = "info") => {
      const id = uid("toast");
      setToasts((prev) => [...prev.slice(-3), { id, message, kind }]);
      const timer = window.setTimeout(() => dismissToast(id), 4_200);
      timers.current.push(timer);
    },
    [dismissToast],
  );

  const refresh = useCallback(async () => {
    try {
      const next = await api.getMeshState();
      setSnapshot(next);
      setError(null);
    } catch (err) {
      setError(String(err));
    }
  }, []);

  const refreshKeymap = useCallback(async () => {
    try {
      setKeymap(await api.getKeymapConfig());
    } catch (err) {
      toast(`读取键位映射失败：${String(err)}`, "error");
    }
  }, [toast]);

  const nodeIdsKey = snapshot?.nodes.map((node) => node.node_id).join("|") ?? "";

  useEffect(() => {
    if (!snapshot) return;
    setSelectedNodeId((prev) =>
      prev && snapshot.nodes.some((node) => node.node_id === prev) ? prev : snapshot.local_node_id,
    );
  }, [nodeIdsKey, snapshot?.local_node_id]);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const [state, map] = await Promise.all([
          api.getMeshState(),
          skipKeymap ? Promise.resolve(null) : api.getKeymapConfig(),
        ]);
        if (cancelled) return;
        setSnapshot(state);
        if (map) setKeymap(map);
        setError(null);
      } catch (err) {
        if (!cancelled) setError(String(err));
      } finally {
        if (!cancelled) setLoading(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [skipKeymap]);

  useEffect(() => {
    let cancelled = false;
    const unsubs: Array<() => void> = [];

    const register = (promise: Promise<() => void>) => {
      promise
        .then((unlisten) => {
          if (cancelled) unlisten();
          else unsubs.push(unlisten);
        })
        .catch((err) => console.warn("[meshdesk] event subscription failed", err));
    };

    register(api.onEvent<MeshStateSnapshot>("mesh:state", (state) => setSnapshot(state)));

    register(
      api.onEvent<HostTelemetry>("mesh:telemetry", (telemetry) => {
        setSnapshot((prev) =>
          prev
            ? { ...prev, telemetry: { ...prev.telemetry, [telemetry.node_id]: telemetry } }
            : prev,
        );
      }),
    );

    register(
      api.onEvent<ClipboardItem>("mesh:clipboard", (item) => {
        setSnapshot((prev) => {
          if (!prev) return prev;
          if (prev.clipboard_history.some((entry) => entry.id === item.id)) return prev;
          return {
            ...prev,
            clipboard_history: [item, ...prev.clipboard_history].slice(0, 80),
          };
        });
      }),
    );

    register(
      api.onEvent<FileTransferRecord>("mesh:transfer", (record) => {
        setSnapshot((prev) => {
          if (!prev) return prev;
          const exists = prev.transfers.some((entry) => entry.id === record.id);
          return {
            ...prev,
            transfers: exists
              ? prev.transfers.map((entry) => (entry.id === record.id ? record : entry))
              : [record, ...prev.transfers],
          };
        });
      }),
    );

    register(
      api.onEvent<AuditEvent>("mesh:audit", (event) => {
        setSnapshot((prev) => {
          if (!prev) return prev;
          if (prev.audit_events.some((entry) => entry.id === event.id)) return prev;
          return {
            ...prev,
            audit_events: [event, ...prev.audit_events].slice(0, 300),
          };
        });
      }),
    );

    register(
      api.onEvent<FocusPayload>("mesh:focus", (focus) => {
        setSnapshot((prev) =>
          prev
            ? {
                ...prev,
                focused_node_id: focus.focused_node_id,
                kvm_enabled: focus.kvm_enabled,
              }
            : prev,
        );
      }),
    );

    register(
      api.onEvent<PtyExitPayload>("mesh:pty-exit", (payload) => {
        setSnapshot((prev) =>
          prev
            ? {
                ...prev,
                pty_sessions: prev.pty_sessions.map((session) =>
                  session.session_id === payload.session_id
                    ? { ...session, alive: false }
                    : session,
                ),
              }
            : prev,
        );
      }),
    );

    return () => {
      cancelled = true;
      for (const unlisten of unsubs) {
        try {
          unlisten();
        } catch {
          /* noop */
        }
      }
    };
  }, []);

  useEffect(() => {
    return () => {
      for (const timer of timers.current) window.clearTimeout(timer);
    };
  }, []);

  const execute = useCallback(
    async <T,>(operation: () => Promise<T>, options?: ExecuteOptions): Promise<T | undefined> => {
      try {
        const result = await operation();
        if (options?.success) toast(options.success, "success");
        await refresh();
        if (options?.refreshKeymap) await refreshKeymap();
        return result;
      } catch (err) {
        const message = err instanceof Error ? err.message : String(err);
        if (!options?.silent) toast(message, "error");
        return undefined;
      }
    },
    [refresh, refreshKeymap, toast],
  );

  const value = useMemo<MeshContextValue>(
    () => ({
      snapshot,
      keymap,
      loading,
      error,
      toasts,
      toast,
      dismissToast,
      selectedNodeId,
      setSelectedNodeId,
      refresh,
      refreshKeymap,
      execute,
    }),
    [
      snapshot,
      keymap,
      loading,
      error,
      toasts,
      toast,
      dismissToast,
      selectedNodeId,
      setSelectedNodeId,
      refresh,
      refreshKeymap,
      execute,
    ],
  );

  return <MeshContext.Provider value={value}>{children}</MeshContext.Provider>;
}

export function useMesh(): MeshContextValue {
  const value = useContext(MeshContext);
  if (!value) throw new Error("useMesh must be used inside <MeshProvider>");
  return value;
}
