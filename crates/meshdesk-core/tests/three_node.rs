//! Three-node loopback integration test.
//!
//! Nodes A, B, and C use isolated temp data directories and ephemeral ports on
//! 127.0.0.1.  The test forms a full mesh (A–B, A–C, B–C), then exercises
//! pairing, anti-loop clipboard sync, multi-target file transfer, remote PTY,
//! audit propagation, and node isolation.

use base64::Engine;
use meshdesk_core::meshdesk_proto::{
    AuditSeverity, AuditSource, ClipboardContent, FileTransferRecord, InputEvent, LogicalKey,
    MeshStateSnapshot, ModifierMask, NodeId, PeerStatus, TransferStatus,
};
use meshdesk_core::{MeshRuntime, MeshRuntimeEvent, MeshStartOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::time::{timeout, Instant};
use uuid::Uuid;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!("meshdesk-it-{tag}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn start_node(name: &str, dir: &TempDir) -> Arc<MeshRuntime> {
    MeshRuntime::start(MeshStartOptions {
        node_name: Some(name.to_string()),
        data_dir: Some(dir.path().to_path_buf()),
        control_port: Some(0),
        input_port: Some(0),
        bind_addr: Some("127.0.0.1".to_string()),
        advertise_addr: Some("127.0.0.1".to_string()),
        receive_dir: Some(dir.path().join("received")),
        disable_clipboard: true,
        disable_mdns: true,
    })
    .await
    .expect("start node")
}

async fn wait_for<F>(
    receiver: &mut broadcast::Receiver<MeshRuntimeEvent>,
    mut predicate: F,
    duration: Duration,
) -> Option<MeshRuntimeEvent>
where
    F: FnMut(&MeshRuntimeEvent) -> bool,
{
    let deadline = Instant::now() + duration;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        match timeout(remaining, receiver.recv()).await {
            Ok(Ok(event)) => {
                if predicate(&event) {
                    return Some(event);
                }
            }
            Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
            Ok(Err(broadcast::error::RecvError::Closed)) => return None,
            Err(_) => return None,
        }
    }
}

async fn wait_for_clipboard(
    receiver: &mut broadcast::Receiver<MeshRuntimeEvent>,
    sha256: &str,
    duration: Duration,
) -> Option<ClipboardContent> {
    let event = wait_for(
        receiver,
        |event| {
            matches!(
                event,
                MeshRuntimeEvent::Clipboard(item) if item.sha256 == sha256
            )
        },
        duration,
    )
    .await?;
    match event {
        MeshRuntimeEvent::Clipboard(item) => Some(item.content),
        _ => None,
    }
}

async fn count_clipboard_after(
    receiver: &mut broadcast::Receiver<MeshRuntimeEvent>,
    sha256: &str,
    duration: Duration,
) -> usize {
    let deadline = Instant::now() + duration;
    let mut count = 0;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return count;
        }
        match timeout(remaining, receiver.recv()).await {
            Ok(Ok(MeshRuntimeEvent::Clipboard(item))) if item.sha256 == sha256 => count += 1,
            Ok(Ok(_)) => {}
            Ok(Err(broadcast::error::RecvError::Lagged(_))) => {}
            Ok(Err(broadcast::error::RecvError::Closed)) => return count,
            Err(_) => return count,
        }
    }
}

async fn wait_for_online_peers(runtime: &MeshRuntime, expected: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let snapshot = runtime.state_snapshot();
        let online = snapshot
            .nodes
            .iter()
            .filter(|node| !node.is_local && node.status == PeerStatus::Online)
            .count();
        if online >= expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {expected} online peers on {}; snapshot: {:?}",
            runtime.local_node_name(),
            snapshot.nodes
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn node_ids(snapshot: &MeshStateSnapshot) -> Vec<NodeId> {
    snapshot
        .nodes
        .iter()
        .filter(|node| !node.is_local)
        .map(|node| node.node_id.clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_node_mesh_end_to_end() {
    let dir_a = TempDir::new("a");
    let dir_b = TempDir::new("b");
    let dir_c = TempDir::new("c");

    let node_a = start_node("node_a", &dir_a).await;
    let node_b = start_node("node_b", &dir_b).await;
    let node_c = start_node("node_c", &dir_c).await;

    // ---- 1. Pairing: A accepts B and C; B accepts C (full mesh) -----------
    let pairing_a = node_a.start_pairing();
    assert_eq!(pairing_a.code.len(), 6);
    let info_b = node_b
        .join_peer(
            "127.0.0.1".into(),
            node_a.control_port(),
            pairing_a.code.clone(),
        )
        .await
        .expect("B joins A");
    // Pairing codes are single-use; generate a fresh code for Node C.
    let pairing_a2 = node_a.start_pairing();
    let info_c = node_c
        .join_peer(
            "127.0.0.1".into(),
            node_a.control_port(),
            pairing_a2.code.clone(),
        )
        .await
        .expect("C joins A");
    assert_eq!(info_b.name, "node_a");
    assert_eq!(info_c.name, "node_a");
    assert_eq!(info_b.node_id, node_a.local_node_id());
    assert_eq!(info_c.node_id, node_a.local_node_id());

    let pairing_b = node_b.start_pairing();
    node_c
        .join_peer(
            "127.0.0.1".into(),
            node_b.control_port(),
            pairing_b.code.clone(),
        )
        .await
        .expect("C joins B");

    wait_for_online_peers(&node_a, 2).await;
    wait_for_online_peers(&node_b, 2).await;
    wait_for_online_peers(&node_c, 2).await;

    let a_id = node_a.local_node_id();
    let b_id = node_b.local_node_id();
    let c_id = node_c.local_node_id();
    let a_nodes = node_ids(&node_a.state_snapshot());
    let b_nodes = node_ids(&node_b.state_snapshot());
    let c_nodes = node_ids(&node_c.state_snapshot());
    assert!(a_nodes.contains(&b_id) && a_nodes.contains(&c_id));
    assert!(b_nodes.contains(&a_id) && b_nodes.contains(&c_id));
    assert!(c_nodes.contains(&a_id) && c_nodes.contains(&b_id));

    // ---- 2. Anti-loop clipboard sync: A -> B and C exactly once -----------
    let mut b_events = node_b.subscribe();
    let mut c_events = node_c.subscribe();
    let clipboard_item = node_a
        .push_clipboard_text("meshdesk clipboard sync marker".into())
        .expect("push clipboard");
    assert_eq!(clipboard_item.origin_node, a_id);
    let b_content = wait_for_clipboard(
        &mut b_events,
        &clipboard_item.sha256,
        Duration::from_secs(10),
    )
    .await
    .expect("B receives clipboard");
    let c_content = wait_for_clipboard(
        &mut c_events,
        &clipboard_item.sha256,
        Duration::from_secs(10),
    )
    .await
    .expect("C receives clipboard");
    assert_eq!(
        b_content,
        ClipboardContent::Text {
            text: "meshdesk clipboard sync marker".into()
        }
    );
    assert_eq!(b_content, c_content);
    // No echo: neither peer re-broadcasts the item, and A must not echo it back.
    assert_eq!(
        count_clipboard_after(
            &mut b_events,
            &clipboard_item.sha256,
            Duration::from_millis(500)
        )
        .await,
        0,
        "B received the clipboard item more than once"
    );
    assert_eq!(
        count_clipboard_after(
            &mut c_events,
            &clipboard_item.sha256,
            Duration::from_millis(500)
        )
        .await,
        0,
        "C received the clipboard item more than once"
    );
    assert_eq!(clipboard_item.sha256.len(), 64);

    // ---- 3. Multi-target file transfer: A -> B and C -----------------------
    let payload = b"MeshDesk multi-target transfer payload\n".repeat(4096);
    let source_path = dir_a.path().join("meshdesk-payload.bin");
    std::fs::write(&source_path, &payload).expect("write source file");
    let expected_sha = meshdesk_core::clipboard::sha256_hex(&payload);
    let records: Vec<FileTransferRecord> = node_a
        .send_files(
            vec![b_id.clone(), c_id.clone()],
            vec![source_path.to_string_lossy().to_string()],
        )
        .await
        .expect("send files");
    assert_eq!(records.len(), 2, "one record per target");
    for record in &records {
        assert_eq!(record.status, TransferStatus::Completed, "{record:?}");
        assert_eq!(record.sha256, expected_sha);
        assert_eq!(record.transferred_bytes, payload.len() as u64);
        let saved = record.saved_path.as_ref().expect("saved path");
        let saved_bytes = std::fs::read(saved).expect("read saved file");
        assert_eq!(saved_bytes, payload);
        meshdesk_core::transfer::verify_file_sha256(Path::new(saved), &expected_sha)
            .expect("receiver digest");
    }
    assert_eq!(records[0].target_nodes, vec![b_id.clone()]);
    assert_eq!(records[1].target_nodes, vec![c_id.clone()]);

    // ---- 4. Remote PTY: open on B from A, write, observe output, close ----
    let mut a_events = node_a.subscribe();
    let pty = node_a
        .pty_open(b_id.clone(), Some("meshdesk-test".into()), 100, 30)
        .await
        .expect("open remote PTY");
    assert_eq!(pty.node_id, b_id);
    let command = base64::engine::general_purpose::STANDARD.encode(b"echo meshdesk_ok\n");
    node_a
        .pty_write(pty.session_id.clone(), command)
        .expect("write PTY");
    let mut decoded = String::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match timeout(remaining, a_events.recv()).await {
            Ok(Ok(MeshRuntimeEvent::PtyOutput {
                session_id,
                data_base64,
            })) if session_id == pty.session_id => {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(data_base64)
                    .expect("decode PTY output");
                decoded.push_str(&String::from_utf8_lossy(&bytes));
                if decoded.contains("meshdesk_ok") {
                    break;
                }
            }
            Ok(Ok(_)) | Ok(Err(broadcast::error::RecvError::Lagged(_))) => {}
            Ok(Err(broadcast::error::RecvError::Closed)) => break,
            Err(_) => break,
        }
    }
    assert!(
        decoded.contains("meshdesk_ok"),
        "remote PTY output was {decoded:?}"
    );
    node_a.pty_close(pty.session_id.clone()).expect("close PTY");

    // ---- 5. Audit propagation: B -> A -------------------------------------
    let mut a_events = node_a.subscribe();
    node_b.record_audit_local(
        AuditSource::System,
        AuditSeverity::Info,
        "integration-test".into(),
        "meshdesk_audit_marker".into(),
        Some("propagated from node_b".into()),
        Some(0),
    );
    let audit_event = wait_for(
        &mut a_events,
        |event| {
            matches!(
                event,
                MeshRuntimeEvent::Audit(event)
                    if event.command_or_summary == "meshdesk_audit_marker"
                        && event.node_id == b_id
            )
        },
        Duration::from_secs(10),
    )
    .await
    .expect("A receives audit event from B");
    match audit_event {
        MeshRuntimeEvent::Audit(event) => {
            assert_eq!(event.node_name, "node_b");
            assert_eq!(event.source, AuditSource::System);
            assert_eq!(event.exit_code, Some(0));
        }
        _ => unreachable!(),
    }
    assert!(node_a
        .get_audit_events(Some(b_id.clone()), Some(AuditSource::System), Some(10))
        .iter()
        .any(|event| event.command_or_summary == "meshdesk_audit_marker"));

    // ---- 6. Isolation blocks input/clipboard from A to B ------------------
    node_a.set_node_isolation(&b_id, true).expect("isolate B");
    assert_eq!(
        node_a
            .state_snapshot()
            .nodes
            .iter()
            .find(|node| node.node_id == b_id)
            .map(|node| node.status),
        Some(PeerStatus::Isolated)
    );
    let input_error = node_a
        .send_input_datagram(
            &b_id,
            InputEvent::Key {
                key: LogicalKey::A,
                down: true,
                mods: ModifierMask::default(),
            },
        )
        .await
        .expect_err("isolated node must reject input");
    assert!(input_error.to_string().contains("isolated"));

    let mut b_events = node_b.subscribe();
    let mut c_events = node_c.subscribe();
    let blocked_item = node_a
        .push_clipboard_text("meshdesk isolated clipboard".into())
        .expect("push clipboard while isolated");
    assert_eq!(
        count_clipboard_after(
            &mut b_events,
            &blocked_item.sha256,
            Duration::from_millis(600)
        )
        .await,
        0,
        "isolated B must not receive clipboard"
    );
    assert!(
        wait_for_clipboard(&mut c_events, &blocked_item.sha256, Duration::from_secs(5))
            .await
            .is_some(),
        "non-isolated C must still receive clipboard"
    );

    // Unisolate and prove input flows again.
    node_a
        .set_node_isolation(&b_id, false)
        .expect("unisolate B");
    let mut b_events = node_b.subscribe();
    node_a
        .send_input_datagram(
            &b_id,
            InputEvent::Key {
                key: LogicalKey::B,
                down: true,
                mods: ModifierMask::default(),
            },
        )
        .await
        .expect("input after unisolate");
    let remote = wait_for(
        &mut b_events,
        |event| {
            matches!(
                event,
                MeshRuntimeEvent::RemoteInput(datagram)
                    if datagram.source_node == a_id && datagram.target_node == b_id
            )
        },
        Duration::from_secs(5),
    )
    .await
    .expect("B receives input after unisolate");
    match remote {
        MeshRuntimeEvent::RemoteInput(datagram) => {
            assert_eq!(
                datagram.event,
                InputEvent::Key {
                    key: LogicalKey::B,
                    down: true,
                    mods: ModifierMask::default()
                }
            );
        }
        _ => unreachable!(),
    }

    node_a.shutdown();
    node_b.shutdown();
    node_c.shutdown();
}
