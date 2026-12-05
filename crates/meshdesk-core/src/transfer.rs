//! Chunked file transfer with SHA-256 verification.
//!
//! Wire messages are defined by `meshdesk-proto` (`FileOffer` → `FileChunk` →
//! `FileAck`).  Chunks are base64 encoded inside the length-prefixed JSON
//! control frames.  Received files are written to a configurable directory
//! (default: the user's Downloads/MeshDesk folder).

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use chrono::Utc;
use meshdesk_proto::{FileTransferRecord, NodeId, TransferStatus};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use uuid::Uuid;

use crate::clipboard::sha256_hex;

const RECORD_LIMIT: usize = 200;

#[derive(Debug)]
struct IncomingTransfer {
    filename: String,
    size_bytes: u64,
    sha256: String,
    data: Vec<u8>,
    record: FileTransferRecord,
}

/// Result of feeding one chunk into the receiver.
#[derive(Debug, Clone)]
pub struct ChunkOutcome {
    pub transfer_id: String,
    pub accepted: bool,
    pub received_bytes: u64,
    pub saved_path: Option<String>,
    pub error: Option<String>,
    /// `Some` for every chunk (progress) and for the final chunk (completion).
    pub record: Option<FileTransferRecord>,
}

/// Tracks inbound transfers and recent transfer records.
#[derive(Debug)]
pub struct TransferManager {
    receive_dir: PathBuf,
    incoming: Mutex<HashMap<String, IncomingTransfer>>,
    records: Mutex<VecDeque<FileTransferRecord>>,
}

impl TransferManager {
    pub fn new(receive_dir: PathBuf) -> Self {
        Self {
            receive_dir,
            incoming: Mutex::new(HashMap::new()),
            records: Mutex::new(VecDeque::new()),
        }
    }

    pub fn receive_dir(&self) -> &Path {
        &self.receive_dir
    }

    fn incoming_lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, IncomingTransfer>> {
        self.incoming
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn records_lock(&self) -> std::sync::MutexGuard<'_, VecDeque<FileTransferRecord>> {
        self.records
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Record/update a transfer in the recent-records list.
    pub fn track(&self, record: FileTransferRecord) {
        let mut records = self.records_lock();
        if let Some(existing) = records.iter_mut().find(|item| item.id == record.id) {
            *existing = record;
        } else {
            records.push_back(record);
            while records.len() > RECORD_LIMIT {
                records.pop_front();
            }
        }
    }

    pub fn records(&self) -> Vec<FileTransferRecord> {
        self.records_lock().iter().cloned().collect()
    }

    /// Register an offered transfer and return its initial record.
    pub fn begin_offer(
        &self,
        transfer_id: &str,
        filename: &str,
        size_bytes: u64,
        sha256: &str,
        source_node: &str,
        target_nodes: &[NodeId],
    ) -> FileTransferRecord {
        let record = FileTransferRecord {
            id: transfer_id.to_string(),
            filename: filename.to_string(),
            size_bytes,
            source_node: source_node.to_string(),
            target_nodes: target_nodes.to_vec(),
            transferred_bytes: 0,
            status: TransferStatus::InProgress,
            sha256: sha256.to_string(),
            saved_path: None,
            error: None,
        };
        let incoming = IncomingTransfer {
            filename: filename.to_string(),
            size_bytes,
            sha256: sha256.to_string(),
            data: Vec::with_capacity(size_bytes.min(8 * 1024 * 1024) as usize),
            record: record.clone(),
        };
        self.incoming_lock()
            .insert(transfer_id.to_string(), incoming);
        self.track(record.clone());
        record
    }

    /// Accept a chunk.  On `eof` the SHA-256 and length are verified and the
    /// file is written to disk.
    pub fn receive_chunk(
        &self,
        transfer_id: &str,
        offset: u64,
        data_base64: &str,
        eof: bool,
    ) -> ChunkOutcome {
        let decoded = base64::engine::general_purpose::STANDARD.decode(data_base64);
        let chunk = match decoded {
            Ok(chunk) => chunk,
            Err(error) => {
                return ChunkOutcome {
                    transfer_id: transfer_id.to_string(),
                    accepted: false,
                    received_bytes: 0,
                    saved_path: None,
                    error: Some(format!("invalid base64 chunk: {error}")),
                    record: None,
                };
            }
        };

        let mut incoming_guard = self.incoming_lock();
        let Some(incoming) = incoming_guard.get_mut(transfer_id) else {
            return ChunkOutcome {
                transfer_id: transfer_id.to_string(),
                accepted: false,
                received_bytes: 0,
                saved_path: None,
                error: Some("unknown transfer id".into()),
                record: None,
            };
        };

        if offset != incoming.data.len() as u64 {
            let received_bytes = incoming.data.len() as u64;
            let error = format!("chunk offset {offset} does not match expected {received_bytes}");
            incoming.record.status = TransferStatus::Failed;
            incoming.record.error = Some(error.clone());
            let record = incoming.record.clone();
            drop(incoming_guard);
            self.track(record.clone());
            return ChunkOutcome {
                transfer_id: transfer_id.to_string(),
                accepted: false,
                received_bytes,
                saved_path: None,
                error: Some(error),
                record: Some(record),
            };
        }

        incoming.data.extend_from_slice(&chunk);
        incoming.record.transferred_bytes = incoming.data.len() as u64;

        if !eof {
            incoming.record.status = TransferStatus::InProgress;
            let record = incoming.record.clone();
            drop(incoming_guard);
            self.track(record.clone());
            return ChunkOutcome {
                transfer_id: transfer_id.to_string(),
                accepted: true,
                received_bytes: record.transferred_bytes,
                saved_path: None,
                error: None,
                record: Some(record),
            };
        }

        let received_bytes = incoming.data.len() as u64;
        if received_bytes != incoming.size_bytes {
            let error = format!(
                "size mismatch: expected {} bytes, received {received_bytes}",
                incoming.size_bytes
            );
            incoming.record.status = TransferStatus::Failed;
            incoming.record.error = Some(error.clone());
            let record = incoming.record.clone();
            drop(incoming_guard);
            self.track(record.clone());
            return ChunkOutcome {
                transfer_id: transfer_id.to_string(),
                accepted: false,
                received_bytes,
                saved_path: None,
                error: Some(error),
                record: Some(record),
            };
        }

        let actual_sha = sha256_hex(&incoming.data);
        if actual_sha != incoming.sha256 {
            let error = format!(
                "SHA-256 mismatch: expected {}, got {actual_sha}",
                incoming.sha256
            );
            incoming.record.status = TransferStatus::Failed;
            incoming.record.error = Some(error.clone());
            let record = incoming.record.clone();
            drop(incoming_guard);
            self.track(record.clone());
            return ChunkOutcome {
                transfer_id: transfer_id.to_string(),
                accepted: false,
                received_bytes,
                saved_path: None,
                error: Some(error),
                record: Some(record),
            };
        }

        let save_result = self.save_file(&incoming.filename, &incoming.data);
        match save_result {
            Ok(path) => {
                incoming.record.status = TransferStatus::Completed;
                incoming.record.saved_path = Some(path.to_string_lossy().to_string());
                incoming.record.error = None;
                let record = incoming.record.clone();
                drop(incoming_guard);
                self.track(record.clone());
                ChunkOutcome {
                    transfer_id: transfer_id.to_string(),
                    accepted: true,
                    received_bytes,
                    saved_path: Some(path.to_string_lossy().to_string()),
                    error: None,
                    record: Some(record),
                }
            }
            Err(error) => {
                incoming.record.status = TransferStatus::Failed;
                incoming.record.error = Some(error.to_string());
                let record = incoming.record.clone();
                drop(incoming_guard);
                self.track(record.clone());
                ChunkOutcome {
                    transfer_id: transfer_id.to_string(),
                    accepted: false,
                    received_bytes,
                    saved_path: None,
                    error: Some(error.to_string()),
                    record: Some(record),
                }
            }
        }
    }

    fn save_file(&self, filename: &str, data: &[u8]) -> Result<PathBuf> {
        fs::create_dir_all(&self.receive_dir)
            .with_context(|| format!("create receive directory {}", self.receive_dir.display()))?;
        let base_name = Path::new(filename)
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty() && *name != "." && *name != "..")
            .unwrap_or("meshdesk-received.bin");
        let mut path = self.receive_dir.join(base_name);
        if path.exists() {
            let stem = Path::new(base_name)
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("file");
            let extension = Path::new(base_name)
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| format!(".{ext}"))
                .unwrap_or_default();
            path = self
                .receive_dir
                .join(format!("{stem}-{}{extension}", Uuid::new_v4().simple()));
        }
        fs::write(&path, data)
            .with_context(|| format!("write received file {}", path.display()))?;
        Ok(path)
    }

    /// Build a sender-side record for a file that is about to be sent.
    pub fn sender_record(
        filename: &str,
        size_bytes: u64,
        source_node: &str,
        target_nodes: Vec<NodeId>,
        sha256: &str,
    ) -> FileTransferRecord {
        FileTransferRecord {
            id: Uuid::new_v4().to_string(),
            filename: filename.to_string(),
            size_bytes,
            source_node: source_node.to_string(),
            target_nodes,
            transferred_bytes: 0,
            status: TransferStatus::Pending,
            sha256: sha256.to_string(),
            saved_path: None,
            error: None,
        }
    }

    /// Read a local file into memory and compute its digest.
    pub fn read_file(path: &str) -> Result<(String, Vec<u8>, String)> {
        let bytes = fs::read(path).with_context(|| format!("read file {path}"))?;
        let filename = Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .ok_or_else(|| anyhow!("invalid file name: {path}"))?
            .to_string();
        let sha = sha256_hex(&bytes);
        Ok((filename, bytes, sha))
    }

    /// Default receive directory: `Downloads/MeshDesk`, falling back to the
    /// data directory when no user download directory is available.
    pub fn default_receive_dir(data_dir: &Path) -> PathBuf {
        directories::UserDirs::new()
            .and_then(|dirs| dirs.download_dir().map(Path::to_path_buf))
            .map(|downloads| downloads.join("MeshDesk"))
            .unwrap_or_else(|| data_dir.join("received"))
    }

    /// Timestamp helper shared by transfer records.
    pub fn now() -> String {
        Utc::now().to_rfc3339()
    }
}

/// Verify a file on disk against an expected digest (used by tests and audit).
pub fn verify_file_sha256(path: &Path, expected: &str) -> Result<()> {
    let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let actual = sha256_hex(&bytes);
    if actual != expected {
        bail!(
            "SHA-256 mismatch for {}: expected {expected}, got {actual}",
            path.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receives_chunks_verifies_and_saves() {
        let dir = std::env::temp_dir().join(format!("meshdesk-transfer-{}", Uuid::new_v4()));
        let manager = TransferManager::new(dir.clone());
        let payload = b"meshdesk transfer payload";
        let sha = sha256_hex(payload);
        manager.begin_offer(
            "t1",
            "demo.txt",
            payload.len() as u64,
            &sha,
            "a",
            &["b".into()],
        );
        let first = manager.receive_chunk(
            "t1",
            0,
            &base64::engine::general_purpose::STANDARD.encode(&payload[..8]),
            false,
        );
        assert!(first.accepted);
        let second = manager.receive_chunk(
            "t1",
            8,
            &base64::engine::general_purpose::STANDARD.encode(&payload[8..]),
            true,
        );
        assert!(second.accepted, "{:?}", second.error);
        let saved = second.saved_path.expect("saved path");
        verify_file_sha256(Path::new(&saved), &sha).expect("digest");
        assert_eq!(fs::read(&saved).expect("read"), payload);
        assert_eq!(manager.records().len(), 1);
        assert_eq!(manager.records()[0].status, TransferStatus::Completed);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_bad_digest() {
        let dir = std::env::temp_dir().join(format!("meshdesk-transfer-bad-{}", Uuid::new_v4()));
        let manager = TransferManager::new(dir.clone());
        manager.begin_offer("t2", "demo.txt", 3, &"0".repeat(64), "a", &["b".into()]);
        let outcome = manager.receive_chunk(
            "t2",
            0,
            &base64::engine::general_purpose::STANDARD.encode(b"abc"),
            true,
        );
        assert!(!outcome.accepted);
        assert!(outcome.error.expect("error").contains("SHA-256"));
        assert_eq!(manager.records()[0].status, TransferStatus::Failed);
        let _ = fs::remove_dir_all(dir);
    }
}
