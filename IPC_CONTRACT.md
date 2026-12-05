# MeshDesk Tauri IPC & Event Contract

All Tauri commands live on the Rust `src-tauri` backend and return `Result<T, String>` using JSON-serialized types from `meshdesk-proto`. Frontend (`frontend/src/lib/ipc.ts`) and Rust (`src-tauri/src/lib.rs`) **MUST** match these exact names, parameter names (camelCase in JS → snake_case or `rename_all = "camelCase"` in Rust; use standard Tauri v2 automatic camelCase conversion in JS for snake_case Rust parameters), and event payloads.

> **Important Tauri v2 parameter rule:** By default, Tauri v2 converts Rust `fn foo(node_id: String)` to JS `invoke('foo', { nodeId })` (camelCase keys in JS!). Let's standardize on **camelCase keys in `invoke(...)` arguments** matching Rust `snake_case` argument names!

## 1. Tauri Commands (`invoke`)

### Mesh & Pairing & Topology
- `get_mesh_state() -> MeshStateSnapshot`
- `start_pairing() -> PairingSessionInfo`
- `join_peer(addr: String, control_port: u16, pairing_code: String) -> NodeInfo`
- `remove_peer(node_id: NodeId) -> ()`
- `set_node_isolation(node_id: NodeId, isolated: bool) -> ()`
- `update_topology(topology: TopologyConfig) -> TopologyConfig`
- `focus_node(node_id: NodeId) -> ()`
- `toggle_kvm_enabled(enabled: bool) -> bool`
- `trigger_panic_release() -> ()`
- `set_node_scroll_invert(node_id: NodeId, invert: bool) -> ()`

### Matrix Keymap & Remapper
- `get_keymap_config() -> RemapMatrixConfig`
- `save_keymap_config(config: RemapMatrixConfig) -> RemapMatrixConfig`
- `test_key_remap(source_os: OsKind, target_os: OsKind, target_node_id: Option<NodeId>, foreground_app: Option<String>, chord: KeyChord) -> KeyRemapTestResult`

### Multi-Node Clipboard & File Transfer
- `set_clipboard_mode(node_id: NodeId, mode: ClipboardSyncMode) -> ()`
- `push_clipboard_item(text: String) -> ClipboardItem`
- `send_files(target_nodes: Vec<NodeId>, file_paths: Vec<String>) -> Vec<FileTransferRecord>`

### Remote PTY Terminal & Generic Custom Tasks
- `pty_open(node_id: NodeId, title: Option<String>, cols: u16, rows: u16) -> PtySessionInfo`
- `pty_write(session_id: String, data_base64: String) -> ()`
- `pty_resize(session_id: String, cols: u16, rows: u16) -> ()`
- `pty_close(session_id: String) -> ()`
- `save_custom_task(spec: CustomTaskSpec) -> CustomTaskSpec`
- `delete_custom_task(task_id: String) -> ()`
- `run_custom_task(task_id: String) -> CustomTaskStatus`
- `stop_custom_task(task_id: String) -> CustomTaskStatus`

### Audit & Node Services
- `get_audit_events(node_id: Option<NodeId>, source: Option<AuditSource>, limit: Option<usize>) -> Vec<AuditEvent>`
- `clear_audit_events() -> ()`
- `toggle_node_sshd(node_id: NodeId, enable: bool) -> ()`

## 2. Tauri Events (`listen`)

- `mesh:state` -> `MeshStateSnapshot`
- `mesh:telemetry` -> `HostTelemetry`
- `mesh:clipboard` -> `ClipboardItem`
- `mesh:transfer` -> `FileTransferRecord`
- `mesh:pty-output` -> `{ session_id: string, data_base64: string }`
- `mesh:pty-exit` -> `{ session_id: string, exit_code: number | null }`
- `mesh:audit` -> `AuditEvent`
- `mesh:focus` -> `{ focused_node_id: string, kvm_enabled: boolean }`
