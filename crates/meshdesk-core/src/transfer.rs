//! Streaming chunked file transfer with SHA-256 verification.
//!
//! Wire messages are defined by `meshdesk-proto` (`FileOffer` → `FileChunk` →
//! `FileAck`).  Received chunks are streamed directly to a temporary file on
//! disk and hashed incrementally so even multi-gigabyte transfers use constant
//! memory and never leak buffers after completion, error, or disconnect.

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use chrono::Utc;
use meshdesk_proto::{FileTransferRecord, NodeId, TransferStatus};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use uuid::Uuid;

use crate::clipboard::sha256_hex;

const RECORD_LIMIT: usize = 200;
const MAX_TRANSFER_BYTES: u64 = 4 * 1024 * 1024 * 1024; // 4 GiB safety cap

struct IncomingTransfer {
    filename: String,
    source_node: NodeId,
    size_bytes: u64,
    sha256: String,
    received_bytes: u64,
    hasher: Sha256,
    temp_path: PathBuf,
    file: Option<File>,
    record: FileTransferRecord,
}

impl std::fmt::Debug for IncomingTransfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IncomingTransfer")
            .field("filename", &self.filename)
            .field("source_node", &self.source_node)
            .field("size_bytes", &self.size_bytes)
            .field("received_bytes", &self.received_bytes)
            .finish()
    }
}

impl Drop for IncomingTransfer {
    fn drop(&mut self) {
        self.file.take();
        if self.temp_path.exists() {
            let _ = fs::remove_file(&self.temp_path);
        }
    }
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

/// Tracks inbound streaming transfers and recent transfer records.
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

    /// Register an offered transfer, opening a temporary staging file on disk.
    pub fn begin_offer(
        &self,
        transfer_id: &str,
        filename: &str,
        size_bytes: u64,
        sha256: &str,
        source_node: &str,
        target_nodes: &[NodeId],
    ) -> FileTransferRecord {
        let mut record = FileTransferRecord {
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
        if size_bytes > MAX_TRANSFER_BYTES {
            record.status = TransferStatus::Failed;
            record.error = Some(format!(
                "file size {size_bytes} exceeds safety cap ({MAX_TRANSFER_BYTES} bytes)"
            ));
            self.track(record.clone());
            return record;
        }
        if let Err(error) = fs::create_dir_all(&self.receive_dir) {
            record.status = TransferStatus::Failed;
            record.error = Some(format!(
                "create receive directory {}: {error}",
                self.receive_dir.display()
            ));
            self.track(record.clone());
            return record;
        }
        let temp_path = self
            .receive_dir
            .join(format!(".meshdesk-part-{}.tmp", Uuid::new_v4().simple()));
        match File::create(&temp_path) {
            Ok(file) => {
                let incoming = IncomingTransfer {
                    filename: filename.to_string(),
                    source_node: source_node.to_string(),
                    size_bytes,
                    sha256: sha256.to_string(),
                    received_bytes: 0,
                    hasher: Sha256::new(),
                    temp_path,
                    file: Some(file),
                    record: record.clone(),
                };
                self.incoming_lock()
                    .insert(transfer_id.to_string(), incoming);
            }
            Err(error) => {
                record.status = TransferStatus::Failed;
                record.error = Some(format!("create staging file: {error}"));
            }
        }
        self.track(record.clone());
        record
    }

    /// Cancel and clean up all in-flight inbound transfers from a disconnected peer.
    pub fn cancel_from_peer(&self, peer_node_id: &str) -> Vec<FileTransferRecord> {
        let mut removed_records = Vec::new();
        {
            let mut incoming = self.incoming_lock();
            let ids: Vec<String> = incoming
                .iter()
                .filter(|(_, entry)| entry.source_node == peer_node_id)
                .map(|(id, _)| id.clone())
                .collect();
            for id in ids {
                if let Some(mut entry) = incoming.remove(&id) {
                    entry.record.status = TransferStatus::Failed;
                    entry.record.error = Some("sender disconnected during transfer".into());
                    removed_records.push(entry.record.clone());
                    // Dropping `entry` automatically closes & deletes `temp_path`.
                }
            }
        }
        for rec in &removed_records {
            self.track(rec.clone());
        }
        removed_records
    }

    /// Accept a chunk, writing directly to the staging file.  On `eof` (or any
    /// failure), the entry is removed from `incoming` so memory/FDs never leak.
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
                let mut incoming_guard = self.incoming_lock();
                if let Some(mut failed) = incoming_guard.remove(transfer_id) {
                    failed.record.status = TransferStatus::Failed;
                    failed.record.error = Some(format!("invalid base64 chunk: {error}"));
                    let rec = failed.record.clone();
                    drop(incoming_guard);
                    self.track(rec.clone());
                    return ChunkOutcome {
                        transfer_id: transfer_id.to_string(),
                        accepted: false,
                        received_bytes: failed.received_bytes,
                        saved_path: None,
                        error: rec.error.clone(),
                        record: Some(rec),
                    };
                }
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

        if offset != incoming.received_bytes {
            let received_bytes = incoming.received_bytes;
            let error = format!("chunk offset {offset} does not match expected {received_bytes}");
            let mut failed = incoming_guard.remove(transfer_id).expect("present");
            failed.record.status = TransferStatus::Failed;
            failed.record.error = Some(error.clone());
            let record = failed.record.clone();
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

        let new_total = incoming.received_bytes.saturating_add(chunk.len() as u64);
        if new_total > incoming.size_bytes || new_total > MAX_TRANSFER_BYTES {
            let error = format!(
                "transfer exceeded offered size {} bytes",
                incoming.size_bytes
            );
            let mut failed = incoming_guard.remove(transfer_id).expect("present");
            failed.record.status = TransferStatus::Failed;
            failed.record.error = Some(error.clone());
            let record = failed.record.clone();
            drop(incoming_guard);
            self.track(record.clone());
            return ChunkOutcome {
                transfer_id: transfer_id.to_string(),
                accepted: false,
                received_bytes: failed.received_bytes,
                saved_path: None,
                error: Some(error),
                record: Some(record),
            };
        }

        if let Some(file) = incoming.file.as_mut() {
            if let Err(io_err) = file.write_all(&chunk) {
                let error = format!("write staging file failed: {io_err}");
                let mut failed = incoming_guard.remove(transfer_id).expect("present");
                failed.record.status = TransferStatus::Failed;
                failed.record.error = Some(error.clone());
                let record = failed.record.clone();
                drop(incoming_guard);
                self.track(record.clone());
                return ChunkOutcome {
                    transfer_id: transfer_id.to_string(),
                    accepted: false,
                    received_bytes: failed.received_bytes,
                    saved_path: None,
                    error: Some(error),
                    record: Some(record),
                };
            }
        }
        incoming.hasher.update(&chunk);
        incoming.received_bytes = new_total;
        incoming.record.transferred_bytes = new_total;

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

        // EOF reached: remove from `incoming` immediately so the staging entry is
        // guaranteed to be released on every path (success or failure).
        let mut finished = incoming_guard.remove(transfer_id).expect("present");
        drop(incoming_guard);

        if let Some(mut file) = finished.file.take() {
            let _ = file.flush();
        }

        let received_bytes = finished.received_bytes;
        if received_bytes != finished.size_bytes {
            let error = format!(
                "size mismatch: expected {} bytes, received {received_bytes}",
                finished.size_bytes
            );
            finished.record.status = TransferStatus::Failed;
            finished.record.error = Some(error.clone());
            let record = finished.record.clone();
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

        let actual_sha = hex::encode(finished.hasher.clone().finalize());
        if actual_sha != finished.sha256 {
            let error = format!(
                "SHA-256 mismatch: expected {}, got {actual_sha}",
                finished.sha256
            );
            finished.record.status = TransferStatus::Failed;
            finished.record.error = Some(error.clone());
            let record = finished.record.clone();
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

        match self.commit_staged_file(&finished.filename, &finished.temp_path) {
            Ok(path) => {
                finished.record.status = TransferStatus::Completed;
                finished.record.saved_path = Some(path.to_string_lossy().to_string());
                finished.record.error = None;
                let record = finished.record.clone();
                self.track(record.clone());
                crate::telemetry::release_process_memory();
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
                finished.record.status = TransferStatus::Failed;
                finished.record.error = Some(error.to_string());
                let record = finished.record.clone();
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

    fn commit_staged_file(&self, filename: &str, temp_path: &Path) -> Result<PathBuf> {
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
        if fs::rename(temp_path, &path).is_err() {
            fs::copy(temp_path, &path)
                .with_context(|| format!("write received file {}", path.display()))?;
            let _ = fs::remove_file(temp_path);
        }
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

    /// Inspect a local file's name, byte length, and SHA-256 in streaming 64 KB
    /// chunks without loading the whole file into memory.
    pub fn inspect_file_streaming(path: &str) -> Result<(String, u64, String)> {
        let filename = Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .ok_or_else(|| anyhow!("invalid file name: {path}"))?
            .to_string();
        let mut file = File::open(path).with_context(|| format!("open file {path}"))?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        let mut total: u64 = 0;
        loop {
            let n = file.read(&mut buf).with_context(|| format!("read file {path}"))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            total = total.saturating_add(n as u64);
        }
        if total > MAX_TRANSFER_BYTES {
            bail!("file {filename} ({total} bytes) exceeds 4 GiB transfer cap");
        }
        Ok((filename, total, hex::encode(hasher.finalize())))
    }

    /// Read a local file into memory and compute its digest (kept for small helper/test callers).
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
    let (_, _, actual) = TransferManager::inspect_file_streaming(&path.to_string_lossy())?;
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
        assert!(
            manager.incoming_lock().is_empty(),
            "completed transfer must be removed from incoming map to prevent leaks"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_bad_digest_and_cleans_up_staging() {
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
        assert!(manager.incoming_lock().is_empty());

        // Partial transfer from a disconnected peer must also be cleaned up.
        manager.begin_offer("t3", "partial.bin", 100, &"0".repeat(64), "peer-x", &["b".into()]);
        let cancelled = manager.cancel_from_peer("peer-x");
        assert_eq!(cancelled.len(), 1);
        assert_eq!(cancelled[0].status, TransferStatus::Failed);
        assert!(manager.incoming_lock().is_empty());
        let _ = fs::remove_dir_all(dir);
    }
}
