//! Anti-loop multi-node clipboard synchronization.
//!
//! A background thread polls the OS clipboard when a display/clipboard is
//! available.  Every change becomes a `ClipboardItem` with a Lamport timestamp
//! and SHA-256 digest.  Remote items are deduplicated by id and are *never*
//! re-broadcast, which prevents mesh-wide echo loops.  Applying a remote item
//! temporarily suppresses the local poller so it cannot observe its own write.

use anyhow::Result;
use base64::Engine;
use chrono::Utc;
use meshdesk_proto::{ClipboardContent, ClipboardItem, NodeId};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

const HISTORY_LIMIT: usize = 50;
const MAX_IMAGE_HISTORY: usize = 4;
const MAX_IMAGE_HISTORY_LIGHTWEIGHT: usize = 0;
const MAX_PNG_BASE64_BYTES: usize = 12 * 1024 * 1024;
const SEEN_LIMIT: usize = 512;

/// SHA-256 of arbitrary bytes as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// SHA-256 of a clipboard payload (text bytes, or decoded PNG bytes).
pub fn content_sha256(content: &ClipboardContent) -> String {
    match content {
        ClipboardContent::Text { text } => sha256_hex(text.as_bytes()),
        ClipboardContent::ImagePng { png_base64, .. } => {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(png_base64)
                .unwrap_or_default();
            sha256_hex(&bytes)
        }
    }
}

fn encode_rgba_png(width: usize, height: usize, rgba: &[u8]) -> Result<(u32, u32, String)> {
    let image = image::RgbaImage::from_raw(width as u32, height as u32, rgba.to_vec())
        .ok_or_else(|| anyhow::anyhow!("invalid RGBA clipboard image dimensions"))?;
    let mut cursor = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image).write_to(&mut cursor, image::ImageFormat::Png)?;
    Ok((
        width as u32,
        height as u32,
        base64::engine::general_purpose::STANDARD.encode(cursor.into_inner()),
    ))
}

#[derive(Debug)]
struct ClipInner {
    local_node_id: NodeId,
    local_name: String,
    lamport: u64,
    history: VecDeque<ClipboardItem>,
    seen: HashSet<String>,
    last_hash: Option<String>,
    suppress: u8,
    lightweight: bool,
}

impl ClipInner {
    fn push_item(&mut self, item: ClipboardItem) {
        if let ClipboardContent::ImagePng { ref png_base64, .. } = item.content {
            if png_base64.len() > MAX_PNG_BASE64_BYTES {
                return;
            }
        }
        self.seen.insert(item.id.clone());
        self.history.push_back(item);
        let cap = if self.lightweight {
            MAX_IMAGE_HISTORY_LIGHTWEIGHT
        } else {
            MAX_IMAGE_HISTORY
        };
        self.enforce_image_cap(cap);
        while self.history.len() > HISTORY_LIMIT {
            if let Some(removed) = self.history.pop_front() {
                self.seen.remove(&removed.id);
            }
        }
        if self.seen.len() > SEEN_LIMIT {
            let keep: HashSet<String> = self.history.iter().map(|item| item.id.clone()).collect();
            self.seen = keep;
        }
    }

    fn enforce_image_cap(&mut self, max_images: usize) {
        let mut image_count = self
            .history
            .iter()
            .filter(|item| matches!(item.content, ClipboardContent::ImagePng { .. }))
            .count();
        if image_count <= max_images {
            return;
        }
        let mut retained = VecDeque::with_capacity(self.history.len());
        while let Some(item) = self.history.pop_front() {
            if image_count > max_images && matches!(item.content, ClipboardContent::ImagePng { .. })
            {
                image_count -= 1;
                self.seen.remove(&item.id);
                continue;
            }
            retained.push_back(item);
        }
        self.history = retained;
    }
}

enum ClipboardCommand {
    Apply(ClipboardItem),
    Shutdown,
}

/// Clipboard monitor and history.
pub struct ClipboardManager {
    inner: Arc<Mutex<ClipInner>>,
    out_tx: UnboundedSender<ClipboardItem>,
    command_tx: Option<mpsc::Sender<ClipboardCommand>>,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<thread::JoinHandle<()>>>,
}

impl std::fmt::Debug for ClipboardManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipboardManager")
            .field("system_polling", &self.command_tx.is_some())
            .field("history_len", &self.history().len())
            .finish()
    }
}

impl ClipboardManager {
    /// Create a manager.  Returns the manager plus the stream of *local*
    /// clipboard items that should be broadcast to peers.
    pub fn new(
        local_node_id: NodeId,
        local_name: String,
        enable_system_clipboard: bool,
    ) -> (Self, tokio::sync::mpsc::UnboundedReceiver<ClipboardItem>) {
        let (out_tx, out_rx) = tokio::sync::mpsc::unbounded_channel();
        let inner = Arc::new(Mutex::new(ClipInner {
            local_node_id,
            local_name,
            lamport: 0,
            history: VecDeque::new(),
            seen: HashSet::new(),
            last_hash: None,
            suppress: 0,
            lightweight: false,
        }));
        let stop = Arc::new(AtomicBool::new(false));

        let (command_tx, thread) = if enable_system_clipboard {
            let (command_tx, command_rx) = mpsc::channel();
            let thread_inner = inner.clone();
            let thread_out = out_tx.clone();
            let thread_stop = stop.clone();
            let handle = thread::Builder::new()
                .name("meshdesk-clipboard".into())
                .spawn(move || {
                    poll_system_clipboard(thread_inner, thread_out, command_rx, thread_stop);
                })
                .ok();
            (Some(command_tx), Mutex::new(handle))
        } else {
            (None, Mutex::new(None))
        };

        (
            Self {
                inner,
                out_tx,
                command_tx,
                stop,
                thread,
            },
            out_rx,
        )
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ClipInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn make_item(&self, content: ClipboardContent) -> ClipboardItem {
        let sha256 = content_sha256(&content);
        let mut inner = self.lock();
        inner.lamport = inner.lamport.saturating_add(1);
        let item = ClipboardItem {
            id: Uuid::new_v4().to_string(),
            origin_node: inner.local_node_id.clone(),
            origin_name: inner.local_name.clone(),
            lamport_ts: inner.lamport,
            sha256,
            created_at: Utc::now().to_rfc3339(),
            content,
        };
        inner.push_item(item.clone());
        inner.last_hash = Some(item.sha256.clone());
        // Suppress the next poll(s) so an explicit push cannot race the OS
        // clipboard and emit the previous contents as a local change.
        inner.suppress = 2;
        item
    }

    /// Record and broadcast a text item originating on this node.
    pub fn push_local_text(&self, text: String) -> ClipboardItem {
        let item = self.make_item(ClipboardContent::Text { text });
        self.send_apply(item.clone());
        let _ = self.out_tx.send(item.clone());
        item
    }

    /// Record and broadcast an image item originating on this node.
    pub fn push_local_image(&self, width: u32, height: u32, png_base64: String) -> ClipboardItem {
        let item = self.make_item(ClipboardContent::ImagePng {
            width,
            height,
            png_base64,
        });
        self.send_apply(item.clone());
        let _ = self.out_tx.send(item.clone());
        item
    }

    fn send_apply(&self, item: ClipboardItem) {
        if let Some(tx) = &self.command_tx {
            let _ = tx.send(ClipboardCommand::Apply(item));
        }
    }

    /// Apply a remote item locally.  Returns `false` when the item was already
    /// seen (duplicate delivery) or originated on this node.
    pub fn apply_remote(&self, item: ClipboardItem) -> bool {
        {
            let mut inner = self.lock();
            if item.origin_node == inner.local_node_id || inner.seen.contains(&item.id) {
                return false;
            }
            inner.lamport = inner.lamport.max(item.lamport_ts).saturating_add(1);
            inner.push_item(item.clone());
            inner.last_hash = Some(item.sha256.clone());
            inner.suppress = 2;
        }
        self.send_apply(item);
        true
    }

    /// Most recent items, newest first, capped at 50.
    pub fn history(&self) -> Vec<ClipboardItem> {
        self.lock().history.iter().rev().cloned().collect()
    }

    pub fn lamport(&self) -> u64 {
        self.lock().lamport
    }

    /// Update lightweight mode state; when enabled, trim cached PNG buffers immediately.
    pub fn set_lightweight_mode(&self, enabled: bool) {
        let mut inner = self.lock();
        inner.lightweight = enabled;
        if enabled {
            inner.enforce_image_cap(MAX_IMAGE_HISTORY_LIGHTWEIGHT);
            inner.history.shrink_to_fit();
            inner.seen.shrink_to_fit();
        }
    }

    /// Release heavyweight cached PNG buffers while keeping recent text history intact.
    pub fn trim_for_lightweight(&self) {
        let mut inner = self.lock();
        inner.enforce_image_cap(MAX_IMAGE_HISTORY_LIGHTWEIGHT);
        inner.history.shrink_to_fit();
        inner.seen.shrink_to_fit();
    }

    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(tx) = &self.command_tx {
            let _ = tx.send(ClipboardCommand::Shutdown);
        }
        if let Some(handle) = self
            .thread
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for ClipboardManager {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(tx) = &self.command_tx {
            let _ = tx.send(ClipboardCommand::Shutdown);
        }
    }
}

#[cfg(target_os = "macos")]
fn with_os_autorelease_pool<T>(f: impl FnOnce() -> T) -> T {
    use std::ffi::c_void;
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }
    struct PoolGuard(*mut c_void);
    impl Drop for PoolGuard {
        fn drop(&mut self) {
            unsafe { objc_autoreleasePoolPop(self.0) };
        }
    }
    let _guard = PoolGuard(unsafe { objc_autoreleasePoolPush() });
    f()
}

#[cfg(not(target_os = "macos"))]
fn with_os_autorelease_pool<T>(f: impl FnOnce() -> T) -> T {
    f()
}

/// Fast O(1) OS clipboard sequence/change counter so polling allocates zero bytes
/// when the system clipboard has not changed (avoids decoding screenshots 3x/sec).
fn os_clipboard_change_count() -> Option<i64> {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::{c_char, c_void};
        #[link(name = "objc")]
        unsafe extern "C" {
            fn objc_getClass(name: *const c_char) -> *mut c_void;
            fn sel_registerName(name: *const c_char) -> *mut c_void;
            fn objc_msgSend();
        }
        return with_os_autorelease_pool(|| unsafe {
            let cls = objc_getClass(b"NSPasteboard\0".as_ptr().cast::<c_char>());
            if cls.is_null() {
                return None;
            }
            let sel_general = sel_registerName(b"generalPasteboard\0".as_ptr().cast::<c_char>());
            let sel_count = sel_registerName(b"changeCount\0".as_ptr().cast::<c_char>());
            let msg_obj: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let pb = msg_obj(cls, sel_general);
            if pb.is_null() {
                return None;
            }
            let msg_isize: unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize =
                std::mem::transmute(objc_msgSend as *const ());
            Some(msg_isize(pb, sel_count) as i64)
        });
    }
    #[cfg(target_os = "windows")]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetClipboardSequenceNumber() -> u32;
        }
        let seq = unsafe { GetClipboardSequenceNumber() };
        return if seq != 0 { Some(seq as i64) } else { None };
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

fn apply_to_system(clipboard: &mut arboard::Clipboard, item: &ClipboardItem) {
    let is_image = matches!(item.content, ClipboardContent::ImagePng { .. });
    let result = with_os_autorelease_pool(|| match &item.content {
        ClipboardContent::Text { text } => clipboard.set_text(text.clone()),
        ClipboardContent::ImagePng { png_base64, .. } => {
            let decoded = base64::engine::general_purpose::STANDARD.decode(png_base64);
            match decoded {
                Ok(bytes) => {
                    match image::load_from_memory_with_format(&bytes, image::ImageFormat::Png) {
                        Ok(image) => {
                            let rgba = image.to_rgba8();
                            let (width, height) = rgba.dimensions();
                            clipboard.set_image(arboard::ImageData {
                                width: width as usize,
                                height: height as usize,
                                bytes: Cow::Owned(rgba.into_raw()),
                            })
                        }
                        Err(error) => Err(arboard::Error::Unknown {
                            description: format!("decode clipboard PNG: {error}"),
                        }),
                    }
                }
                Err(error) => Err(arboard::Error::Unknown {
                    description: format!("decode clipboard base64: {error}"),
                }),
            }
        }
    });
    if is_image {
        crate::telemetry::release_process_memory();
    }
    if let Err(error) = result {
        tracing::debug!("clipboard apply skipped: {error}");
    }
}

fn poll_system_clipboard(
    inner: Arc<Mutex<ClipInner>>,
    out_tx: UnboundedSender<ClipboardItem>,
    command_rx: mpsc::Receiver<ClipboardCommand>,
    stop: Arc<AtomicBool>,
) {
    let mut clipboard: Option<arboard::Clipboard> = None;
    let mut warned = false;
    let mut last_raw_image_hash: Option<String> = None;
    let mut last_change_count: Option<i64> = None;
    while !stop.load(Ordering::Relaxed) {
        // Drain commands first so remote applies suppress the very next poll.
        loop {
            match command_rx.try_recv() {
                Ok(ClipboardCommand::Apply(item)) => {
                    if let Some(clipboard) = clipboard.as_mut() {
                        apply_to_system(clipboard, &item);
                        last_change_count = os_clipboard_change_count();
                    }
                    let mut guard = inner.lock().unwrap_or_else(|p| p.into_inner());
                    guard.last_hash = Some(item.sha256.clone());
                    guard.suppress = 2;
                }
                Ok(ClipboardCommand::Shutdown) => return,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }

        if clipboard.is_none() {
            match with_os_autorelease_pool(arboard::Clipboard::new) {
                Ok(mut new_clipboard) => {
                    // Record OS change counter first so startup does not decode a
                    // multi-megabyte screenshot sitting on the clipboard unless it changes.
                    last_change_count = os_clipboard_change_count();
                    if last_change_count.is_none() {
                        if let Some(hash) =
                            current_clipboard_hash(&mut new_clipboard, &mut last_raw_image_hash)
                        {
                            inner.lock().unwrap_or_else(|p| p.into_inner()).last_hash = Some(hash);
                        }
                    }
                    clipboard = Some(new_clipboard);
                }
                Err(error) => {
                    if !warned {
                        tracing::debug!(
                            "system clipboard unavailable ({error}); running headless clipboard history"
                        );
                        warned = true;
                    }
                    match command_rx.recv_timeout(Duration::from_millis(500)) {
                        Ok(ClipboardCommand::Shutdown)
                        | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Ok(ClipboardCommand::Apply(item)) => {
                            let mut guard = inner.lock().unwrap_or_else(|p| p.into_inner());
                            guard.last_hash = Some(item.sha256.clone());
                            guard.suppress = 2;
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    continue;
                }
            }
        }

        if let Some(clipboard) = clipboard.as_mut() {
            let current_count = os_clipboard_change_count();
            let unchanged = current_count.is_some() && current_count == last_change_count;
            if !unchanged {
                last_change_count = current_count;
                let polled = with_os_autorelease_pool(|| {
                    read_clipboard_content(clipboard, &mut last_raw_image_hash)
                });
                if let Some((content, hash)) = polled {
                    let was_image = matches!(content, ClipboardContent::ImagePng { .. });
                    let mut guard = inner.lock().unwrap_or_else(|p| p.into_inner());
                    if guard.suppress > 0 {
                        guard.suppress -= 1;
                        guard.last_hash = Some(hash);
                    } else if guard.last_hash.as_deref() != Some(hash.as_str()) {
                        guard.last_hash = Some(hash);
                        guard.lamport = guard.lamport.saturating_add(1);
                        let item = ClipboardItem {
                            id: Uuid::new_v4().to_string(),
                            origin_node: guard.local_node_id.clone(),
                            origin_name: guard.local_name.clone(),
                            lamport_ts: guard.lamport,
                            sha256: content_sha256(&content),
                            created_at: Utc::now().to_rfc3339(),
                            content,
                        };
                        guard.push_item(item.clone());
                        drop(guard);
                        let _ = out_tx.send(item);
                    }
                    if was_image {
                        crate::telemetry::release_process_memory();
                    }
                }
            }
        }

        let poll_ms = if inner.lock().unwrap_or_else(|p| p.into_inner()).lightweight {
            500
        } else {
            350
        };
        match command_rx.recv_timeout(Duration::from_millis(poll_ms)) {
            Ok(ClipboardCommand::Apply(item)) => {
                if let Some(clipboard) = clipboard.as_mut() {
                    apply_to_system(clipboard, &item);
                    last_change_count = os_clipboard_change_count();
                }
                let mut guard = inner.lock().unwrap_or_else(|p| p.into_inner());
                guard.last_hash = Some(item.sha256.clone());
                guard.suppress = 2;
            }
            Ok(ClipboardCommand::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

fn current_clipboard_hash(
    clipboard: &mut arboard::Clipboard,
    last_raw_image_hash: &mut Option<String>,
) -> Option<String> {
    read_clipboard_content(clipboard, last_raw_image_hash).map(|(_, hash)| hash)
}

fn raw_image_digest(width: usize, height: usize, bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update((width as u64).to_le_bytes());
    hasher.update((height as u64).to_le_bytes());
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn read_clipboard_content(
    clipboard: &mut arboard::Clipboard,
    last_raw_image_hash: &mut Option<String>,
) -> Option<(ClipboardContent, String)> {
    match clipboard.get_text() {
        Ok(text) if !text.is_empty() => {
            *last_raw_image_hash = None;
            let hash = sha256_hex(text.as_bytes());
            Some((ClipboardContent::Text { text }, hash))
        }
        _ => match clipboard.get_image() {
            Ok(image) if image.width > 0 && image.height > 0 => {
                let raw_hash = raw_image_digest(image.width, image.height, &image.bytes);
                if last_raw_image_hash.as_deref() == Some(raw_hash.as_str()) {
                    return None;
                }
                *last_raw_image_hash = Some(raw_hash);
                match encode_rgba_png(image.width, image.height, &image.bytes) {
                    Ok((width, height, png_base64)) => {
                        let hash = content_sha256(&ClipboardContent::ImagePng {
                            width,
                            height,
                            png_base64: png_base64.clone(),
                        });
                        Some((
                            ClipboardContent::ImagePng {
                                width,
                                height,
                                png_base64,
                            },
                            hash,
                        ))
                    }
                    Err(error) => {
                        tracing::debug!("clipboard image encode failed: {error}");
                        None
                    }
                }
            }
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_push_is_emitted_once_and_remote_echo_is_suppressed() {
        let (manager, mut out_rx) = ClipboardManager::new("node-a".into(), "A".into(), false);
        let item = manager.push_local_text("hello meshdesk".into());
        assert_eq!(item.origin_node, "node-a");
        assert_eq!(item.lamport_ts, 1);
        assert_eq!(item.sha256, sha256_hex(b"hello meshdesk"));
        let emitted = out_rx.recv().await.expect("local event");
        assert_eq!(emitted.id, item.id);

        // Feeding the same item back is ignored.
        assert!(!manager.apply_remote(item.clone()));
        assert_eq!(manager.history().len(), 1);

        // A genuine remote item advances the Lamport clock.
        let remote = ClipboardItem {
            id: "remote-1".into(),
            origin_node: "node-b".into(),
            origin_name: "B".into(),
            lamport_ts: 9,
            sha256: sha256_hex(b"from b"),
            created_at: Utc::now().to_rfc3339(),
            content: ClipboardContent::Text {
                text: "from b".into(),
            },
        };
        assert!(manager.apply_remote(remote));
        assert_eq!(manager.lamport(), 10);
        let hist = manager.history();
        assert_eq!(hist.len(), 2);
        // Newest item must be first so Mini/UI previews always display the latest clipboard entry.
        assert_eq!(hist[0].id, "remote-1");
        manager.shutdown();
    }

    #[tokio::test]
    async fn image_history_cap_and_lightweight_trim() {
        let (manager, _rx) = ClipboardManager::new("node-a".into(), "A".into(), false);
        for idx in 0..8 {
            manager.push_local_image(1, 1, format!("img-{idx}"));
        }
        assert_eq!(manager.history().len(), MAX_IMAGE_HISTORY);
        manager.push_local_text("keep-me".into());
        manager.trim_for_lightweight();
        let items = manager.history();
        let img_count = items
            .iter()
            .filter(|i| matches!(i.content, ClipboardContent::ImagePng { .. }))
            .count();
        assert_eq!(img_count, 0);
        assert!(items.iter().any(|i| matches!(&i.content, ClipboardContent::Text { text } if text == "keep-me")));
        manager.shutdown();
    }

    #[test]
    fn os_clipboard_change_count_is_safe() {
        let count = os_clipboard_change_count();
        #[cfg(target_os = "macos")]
        assert!(count.is_some(), "macOS NSPasteboard.changeCount must return a value");
        let _ = count;
    }
}
