//! MeshDesk runtime: TLS control plane, UDP input plane, clipboard, transfers,
//! remote PTYs, custom tasks, audit, telemetry, and pairing.

use crate::audit::{self, AuditStore, PlatformAuditState};
use crate::clipboard::ClipboardManager;
use crate::config::{ConfigStore, DesktopPreferences, MeshConfigOptions, TrustedPeer};
use crate::discovery::{DiscoveryEvent, DiscoveryManager};
use crate::pty::{self, PtyEvent, PtyManager, TaskManager};
use crate::telemetry::TelemetryCollector;
use crate::tls::{self, TlsIdentity};
use crate::transfer::TransferManager;
use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use chrono::{Duration, Utc};
use meshdesk_proto::*;
use rand::Rng;
use rustls::pki_types::ServerName;
use rustls::ServerConfig;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration as StdDuration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_rustls::{TlsAcceptor, TlsConnector};
use uuid::Uuid;

const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;
const CHUNK_BYTES: usize = 64 * 1024;
const TRANSFER_ACK_TIMEOUT: StdDuration = StdDuration::from_secs(30);
const TASK_REPLY_TIMEOUT: StdDuration = StdDuration::from_secs(15);

/// Options accepted by `MeshRuntime::start`.
#[derive(Debug, Clone)]
pub struct MeshStartOptions {
    pub node_name: Option<String>,
    pub data_dir: Option<PathBuf>,
    pub control_port: Option<u16>,
    pub input_port: Option<u16>,
    /// Bind address for TCP/UDP listeners.  Defaults to `0.0.0.0`.
    pub bind_addr: Option<String>,
    /// Address advertised to peers.  Defaults to a LAN IP, or the bind address
    /// when the bind address is a concrete interface.
    pub advertise_addr: Option<String>,
    /// Directory for received files.  Defaults to `Downloads/MeshDesk`.
    pub receive_dir: Option<PathBuf>,
    /// Disable the OS clipboard poller (useful in headless tests).
    pub disable_clipboard: bool,
    /// Disable mDNS advertisement/browsing.
    pub disable_mdns: bool,
}

impl Default for MeshStartOptions {
    fn default() -> Self {
        Self {
            node_name: None,
            data_dir: None,
            control_port: Some(DEFAULT_CONTROL_PORT),
            input_port: Some(DEFAULT_INPUT_PORT),
            bind_addr: None,
            advertise_addr: None,
            receive_dir: None,
            disable_clipboard: false,
            disable_mdns: false,
        }
    }
}

/// Events emitted to UI subscribers and the headless agent.
#[derive(Debug, Clone)]
pub enum MeshRuntimeEvent {
    State(MeshStateSnapshot),
    Telemetry(HostTelemetry),
    Clipboard(ClipboardItem),
    Transfer(FileTransferRecord),
    PtyOutput {
        session_id: String,
        data_base64: String,
    },
    PtyExit {
        session_id: String,
        exit_code: Option<i32>,
    },
    Audit(AuditEvent),
    Focus {
        focused_node_id: String,
        kvm_enabled: bool,
    },
    RemoteInput(InputDatagram),
}

struct ActivePairing {
    info: PairingSessionInfo,
    expires_at: chrono::DateTime<Utc>,
    failed_attempts: u8,
}

struct PeerConn {
    info: NodeInfo,
    addr: String,
    peer_ip: Option<IpAddr>,
    fingerprint: String,
    tx: Option<mpsc::UnboundedSender<MeshWireMessage>>,
    high_tx: Option<mpsc::UnboundedSender<MeshWireMessage>>,
    conn_id: Option<String>,
}

#[derive(Debug)]
struct TaskReply {
    statuses: Vec<CustomTaskStatus>,
    error: Option<String>,
}

struct RuntimeInner {
    config: Arc<ConfigStore>,
    identity: TlsIdentity,
    server_config: Arc<ServerConfig>,
    node_id: NodeId,
    node_name: String,
    os: OsKind,
    role: Mutex<NodeRole>,
    advertise_addr: Mutex<String>,
    advertise_addr_pinned: bool,
    control_port: AtomicU16,
    input_port: AtomicU16,
    event_tx: broadcast::Sender<MeshRuntimeEvent>,
    peers: Mutex<HashMap<NodeId, PeerConn>>,
    dialing: Mutex<HashSet<NodeId>>,
    discovered: Mutex<Vec<DiscoveredPeer>>,
    isolated: Mutex<HashSet<NodeId>>,
    focused: Mutex<String>,
    kvm_enabled: AtomicBool,
    pairing: Mutex<Option<ActivePairing>>,
    telemetry: Mutex<BTreeMap<NodeId, HostTelemetry>>,
    clipboard: Arc<ClipboardManager>,
    transfers: Arc<TransferManager>,
    pty: Arc<PtyManager>,
    tasks: Arc<TaskManager>,
    audit: Arc<AuditStore>,
    local_displays: Mutex<Vec<DisplayRect>>,
    local_flags: Mutex<(bool, bool)>,
    local_scroll_invert: AtomicBool,
    local_clipboard_mode: Mutex<ClipboardSyncMode>,
    local_ssh: AtomicBool,
    lightweight_mode: Arc<AtomicBool>,
    pending_acks: Mutex<HashMap<String, mpsc::UnboundedSender<MeshWireMessage>>>,
    pending_tasks: Mutex<HashMap<String, oneshot::Sender<TaskReply>>>,
    seq: AtomicU64,
    udp: Arc<UdpSocket>,
    shutdown_tx: watch::Sender<bool>,
    shutdown_flag: Arc<AtomicBool>,
    join_handles: Mutex<Vec<JoinHandle<()>>>,
    discovery: Mutex<Option<DiscoveryManager>>,
}

/// Public runtime handle.  Cheap to clone via `Arc`.
pub struct MeshRuntime {
    inner: Arc<RuntimeInner>,
}

impl std::fmt::Debug for MeshRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MeshRuntime")
            .field("node_id", &self.inner.node_id)
            .field("node_name", &self.inner.node_name)
            .field("control_port", &self.control_port())
            .field("input_port", &self.input_port())
            .finish()
    }
}

impl MeshRuntime {
    /// Bind listeners, load identity/config, and start every background task.
    pub async fn start(options: MeshStartOptions) -> Result<Arc<Self>> {
        tls::init_crypto_provider();
        let config = Arc::new(ConfigStore::load(&MeshConfigOptions {
            data_dir: options.data_dir.clone(),
            node_name: options.node_name.clone(),
        })?);
        let identity = TlsIdentity::load_or_generate(config.data_dir())?;
        let server_config = identity.server_config()?;

        let bind_addr = options
            .bind_addr
            .clone()
            .unwrap_or_else(|| "0.0.0.0".to_string());
        let control_requested = options.control_port.unwrap_or(DEFAULT_CONTROL_PORT);
        let input_requested = options.input_port.unwrap_or(DEFAULT_INPUT_PORT);
        let control_listener = TcpListener::bind((bind_addr.as_str(), control_requested))
            .await
            .with_context(|| format!("bind control listener on {bind_addr}:{control_requested}"))?;
        let control_port = control_listener
            .local_addr()
            .context("read control listener address")?
            .port();
        let udp = UdpSocket::bind((bind_addr.as_str(), input_requested))
            .await
            .with_context(|| format!("bind input UDP socket on {bind_addr}:{input_requested}"))?;
        let input_port = udp.local_addr().context("read UDP address")?.port();

        let advertise_addr_pinned = options.advertise_addr.is_some()
            || !matches!(bind_addr.as_str(), "0.0.0.0" | "::" | "[::]");
        let advertise_addr =
            options
                .advertise_addr
                .clone()
                .unwrap_or_else(|| match bind_addr.as_str() {
                    "0.0.0.0" | "::" | "[::]" => local_ip().to_string(),
                    other => other.to_string(),
                });

        let node_id = config.node_id();
        let node_name = config.node_name();
        let os = crate::config::current_os();
        let role = Mutex::new(NodeRole::Headless);

        let (event_tx, _) = broadcast::channel(2048);
        let (clipboard, clipboard_rx) = ClipboardManager::new(
            node_id.clone(),
            node_name.clone(),
            !options.disable_clipboard,
        );
        let clipboard = Arc::new(clipboard);
        let receive_dir = options
            .receive_dir
            .clone()
            .unwrap_or_else(|| TransferManager::default_receive_dir(config.data_dir()));
        let transfers = Arc::new(TransferManager::new(receive_dir));
        let (pty_event_tx, pty_event_rx) = mpsc::unbounded_channel();
        let pty = Arc::new(PtyManager::new(node_id.clone(), pty_event_tx));
        let tasks = Arc::new(TaskManager::new(config.clone()));
        let audit = Arc::new(AuditStore::default());
        let (shutdown_tx, _) = watch::channel(false);

        let mut peers = HashMap::new();
        for peer in config.trusted_peers() {
            let clipboard_mode = config.clipboard_mode(&peer.node_id);
            let scroll_invert = config.scroll_invert(&peer.node_id);
            peers.insert(
                peer.node_id.clone(),
                PeerConn {
                    info: NodeInfo {
                        node_id: peer.node_id,
                        name: peer.name,
                        os: peer.os,
                        role: peer.role,
                        addr: peer.addr.clone(),
                        control_port: peer.control_port,
                        input_port: peer.input_port,
                        displays: peer.displays,
                        status: PeerStatus::Offline,
                        rtt_ms: None,
                        clipboard_mode,
                        scroll_invert,
                        ssh_enabled: false,
                        is_local: false,
                        is_elevated: false,
                        has_accessibility: false,
                        supports_mac_raw_events: false,
                    },
                    addr: peer.addr.clone(),
                    peer_ip: peer.addr.parse::<IpAddr>().ok(),
                    fingerprint: peer.cert_fingerprint,
                    tx: None,
                    high_tx: None,
                    conn_id: None,
                },
            );
        }

        let initial_local_clip_mode = config.clipboard_mode(&node_id);
        let inner = Arc::new(RuntimeInner {
            config,
            identity,
            server_config,
            node_id: node_id.clone(),
            node_name,
            os,
            role,
            advertise_addr: Mutex::new(advertise_addr),
            advertise_addr_pinned,
            control_port: AtomicU16::new(control_port),
            input_port: AtomicU16::new(input_port),
            event_tx,
            peers: Mutex::new(peers),
            dialing: Mutex::new(HashSet::new()),
            discovered: Mutex::new(Vec::new()),
            isolated: Mutex::new(HashSet::new()),
            focused: Mutex::new(node_id.clone()),
            kvm_enabled: AtomicBool::new(true),
            pairing: Mutex::new(None),
            telemetry: Mutex::new(BTreeMap::new()),
            clipboard,
            transfers,
            pty,
            tasks,
            audit,
            local_displays: Mutex::new(Vec::new()),
            local_flags: Mutex::new((false, false)),
            local_scroll_invert: AtomicBool::new(false),
            local_clipboard_mode: Mutex::new(initial_local_clip_mode),
            local_ssh: AtomicBool::new(false),
            lightweight_mode: Arc::new(AtomicBool::new(false)),
            pending_acks: Mutex::new(HashMap::new()),
            pending_tasks: Mutex::new(HashMap::new()),
            seq: AtomicU64::new(1),
            udp: Arc::new(udp),
            shutdown_tx,
            shutdown_flag: Arc::new(AtomicBool::new(false)),
            join_handles: Mutex::new(Vec::new()),
            discovery: Mutex::new(None),
        });

        spawn_control_listener(inner.clone(), control_listener);
        spawn_udp_listener(inner.clone());
        spawn_clipboard_forwarder(inner.clone(), clipboard_rx);
        spawn_pty_forwarder(inner.clone(), pty_event_rx);
        spawn_telemetry_loop(inner.clone());
        spawn_heartbeat_loop(inner.clone());
        spawn_reconnect_loop(inner.clone());
        spawn_audit_watcher(inner.clone());

        if !options.disable_mdns {
            let local = DiscoveredPeer {
                node_id: inner.node_id.clone(),
                name: inner.node_name.clone(),
                os: inner.os,
                role: inner.local_role(),
                addr: inner
                    .advertise_addr
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .clone(),
                control_port: inner.control_port(),
                input_port: inner.input_port(),
                fingerprint: inner.identity.fingerprint.clone(),
            };
            let (tx, rx) = mpsc::unbounded_channel();
            let manager = DiscoveryManager::start(local, tx);
            *inner
                .discovery
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = Some(manager);
            spawn_discovery_loop(inner.clone(), rx);
        }

        tracing::info!(
            node_id = %inner.node_id,
            name = %inner.node_name,
            control_port = inner.control_port(),
            input_port = inner.input_port(),
            "MeshDesk runtime started"
        );
        inner.emit_state();
        Ok(Arc::new(Self { inner }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<MeshRuntimeEvent> {
        self.inner.event_tx.subscribe()
    }

    pub fn local_node_id(&self) -> NodeId {
        self.inner.node_id.clone()
    }

    pub fn local_node_name(&self) -> String {
        self.inner.node_name.clone()
    }

    pub fn control_port(&self) -> u16 {
        self.inner.control_port.load(Ordering::Relaxed)
    }

    pub fn input_port(&self) -> u16 {
        self.inner.input_port.load(Ordering::Relaxed)
    }

    pub fn advertise_addr(&self) -> String {
        self.inner
            .advertise_addr
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    /// Re-detect the best physical LAN IPv4 address and restart discovery if it changed.
    pub fn refresh_local_ip(&self) -> bool {
        if self.inner.advertise_addr_pinned {
            return false;
        }
        let next = local_ip().to_string();
        let changed = {
            let mut addr = self
                .inner
                .advertise_addr
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if *addr == next {
                false
            } else {
                *addr = next.clone();
                true
            }
        };
        if !changed {
            return false;
        }
        let old_mgr = self
            .inner
            .discovery
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        if let Some(old) = old_mgr {
            old.shutdown();
            let local = DiscoveredPeer {
                node_id: self.inner.node_id.clone(),
                name: self.inner.node_name.clone(),
                os: self.inner.os,
                role: self.inner.local_role(),
                addr: next,
                control_port: self.inner.control_port(),
                input_port: self.inner.input_port(),
                fingerprint: self.inner.identity.fingerprint.clone(),
            };
            let (tx, rx) = mpsc::unbounded_channel();
            let manager = DiscoveryManager::start(local, tx);
            *self
                .inner
                .discovery
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = Some(manager);
            spawn_discovery_loop(self.inner.clone(), rx);
        }
        self.inner.emit_state();
        true
    }

    pub fn receive_dir(&self) -> PathBuf {
        self.inner.transfers.receive_dir().to_path_buf()
    }

    pub fn desktop_preferences(&self) -> DesktopPreferences {
        self.inner.config.desktop_preferences()
    }

    pub fn set_desktop_preferences(&self, prefs: DesktopPreferences) -> Result<DesktopPreferences> {
        self.inner.config.set_desktop_preferences(prefs)
    }

    pub fn state_snapshot(&self) -> MeshStateSnapshot {
        self.inner.state_snapshot()
    }

    pub fn start_pairing(&self) -> PairingSessionInfo {
        let code = format!("{:06}", rand::thread_rng().gen_range(0..1_000_000u32));
        let expires_at = Utc::now() + Duration::minutes(5);
        let info = PairingSessionInfo {
            code,
            fingerprint: self.inner.identity.fingerprint.clone(),
            expires_at: expires_at.to_rfc3339(),
        };
        *self
            .inner
            .pairing
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(ActivePairing {
            info: info.clone(),
            expires_at,
            failed_attempts: 0,
        });
        self.inner.emit_state();
        info
    }

    pub async fn join_peer(
        &self,
        addr: String,
        control_port: u16,
        pairing_code: String,
    ) -> Result<NodeInfo> {
        let allowed: Vec<String> = self
            .inner
            .config
            .trusted_peers()
            .into_iter()
            .map(|peer| peer.cert_fingerprint)
            .collect();
        // Pairing accepts an unknown server certificate while presenting our own
        // mTLS client certificate; the accepting node validates the 6-digit code
        // and cryptographically verifies our client certificate before pinning.
        let client_config = self.inner.identity.client_config(allowed, true)?;
        let tcp = tokio::time::timeout(
            StdDuration::from_secs(10),
            TcpStream::connect((addr.as_str(), control_port)),
        )
        .await
        .context("connect to peer timed out")?
        .map_err(|err| format_peer_connect_error(&addr, control_port, err))?;
        tcp.set_nodelay(true).ok();
        let peer_ip = tcp.peer_addr().ok().map(|a| a.ip());

        let server_name = ServerName::try_from(addr.clone())
            .map_err(|_| anyhow!("invalid peer address {addr}"))?;
        let connector = TlsConnector::from(client_config);
        let tls = tokio::time::timeout(
            StdDuration::from_secs(10),
            connector.connect(server_name, tcp),
        )
        .await
        .context("TLS handshake timed out")?
        .context("TLS handshake with peer failed")?;
        let fingerprint: String =
            tls::peer_certificate_fingerprint(tls.get_ref().1.peer_certificates())
                .ok_or_else(|| anyhow!("peer did not present a certificate"))?;

        let local_info = self.inner.local_node_info();
        let request = MeshWireMessage::PairRequest {
            node: local_info,
            pairing_code,
            cert_fingerprint: self.inner.identity.fingerprint.clone(),
        };
        let (mut reader, mut writer) = tokio::io::split(tls);
        write_frame(&mut writer, &request).await?;
        let response = tokio::time::timeout(StdDuration::from_secs(10), read_frame(&mut reader))
            .await
            .context("pairing response timed out")?
            .context("read pairing response")?
            .ok_or_else(|| anyhow!("peer closed during pairing"))?;

        let (accepted, mut peer_info, reason) = match response {
            MeshWireMessage::PairAccept {
                accepted,
                node,
                reason,
            } => (accepted, node, reason),
            _ => bail!("unexpected pairing response from peer"),
        };
        if !accepted {
            bail!(
                "peer rejected pairing: {}",
                reason.unwrap_or_else(|| "no reason supplied".into())
            );
        }
        peer_info.addr = addr.clone();
        if peer_info.control_port == 0 {
            peer_info.control_port = control_port;
        }
        if peer_info.input_port == 0 {
            peer_info.input_port = DEFAULT_INPUT_PORT;
        }
        peer_info.status = PeerStatus::Online;
        peer_info.is_local = false;

        let trusted = TrustedPeer {
            node_id: peer_info.node_id.clone(),
            name: peer_info.name.clone(),
            os: peer_info.os,
            role: peer_info.role,
            addr: addr.clone(),
            control_port: peer_info.control_port,
            input_port: peer_info.input_port,
            cert_fingerprint: fingerprint.clone(),
            displays: peer_info.displays.clone(),
        };
        self.inner.config.upsert_peer(trusted)?;

        let (tx, rx) = mpsc::unbounded_channel();
        let (high_tx, high_rx) = mpsc::unbounded_channel();
        let conn_id = Uuid::new_v4().to_string();
        self.inner.upsert_peer_conn(
            peer_info.clone(),
            tx.clone(),
            high_tx,
            conn_id.clone(),
            fingerprint,
            addr.clone(),
            peer_ip,
        );
        self.inner.send_topology_sync(&tx);
        let inner_writer = self.inner.clone();
        let handle = tokio::spawn(peer_write_loop(writer, high_rx, rx));
        push_handle(&inner_writer, handle);
        let inner_reader = self.inner.clone();
        let peer_id = peer_info.node_id.clone();
        let handle = tokio::spawn(async move {
            peer_read_loop(inner_reader, reader, peer_id, conn_id).await;
        });
        push_handle(&self.inner, handle);
        tracing::info!(peer = %peer_info.node_id, %addr, "paired with peer");
        Ok(peer_info)
    }

    pub fn remove_peer(&self, node_id: &str) -> Result<()> {
        let existed = {
            let mut peers = self
                .inner
                .peers
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            peers.remove(node_id).is_some()
        };
        if !existed {
            bail!("peer {node_id} is not known");
        }
        self.inner
            .config
            .remove_peer(node_id)
            .context("persist peer removal")?;
        self.inner
            .isolated
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(node_id);
        self.inner
            .telemetry
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(node_id);
        if self
            .inner
            .focused
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .as_str()
            == node_id
        {
            *self
                .inner
                .focused
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = self.inner.node_id.clone();
        }
        self.inner.emit_state();
        Ok(())
    }

    pub fn set_node_isolation(&self, node_id: &str, isolated: bool) -> Result<()> {
        self.inner.set_isolated_node(node_id, isolated)
    }

    pub fn set_lightweight_mode(&self, enabled: bool) {
        self.inner.lightweight_mode.store(enabled, Ordering::Relaxed);
        self.inner.clipboard.set_lightweight_mode(enabled);
    }

    pub fn is_lightweight_mode(&self) -> bool {
        self.inner.lightweight_mode.load(Ordering::Relaxed)
    }

    pub fn update_topology(&self, mut topology: TopologyConfig) -> Result<TopologyConfig> {
        let current = self.inner.config.topology();
        topology.updated_at_ms = now_ms().max(current.updated_at_ms.saturating_add(1));
        self.inner
            .config
            .set_topology(topology.clone())
            .context("persist topology")?;
        self.inner.broadcast(MeshWireMessage::TopologySync {
            topology: topology.clone(),
        });
        self.inner.emit_state();
        Ok(topology)
    }

    pub fn focus_node(&self, node_id: &str) -> Result<()> {
        if node_id != self.inner.node_id {
            if !self.inner.peer_exists(node_id) {
                bail!("cannot focus unknown node {node_id}");
            }
            if self.inner.is_isolated(node_id) {
                bail!("cannot focus isolated node {node_id}");
            }
            if !self.inner.peer_online(node_id) {
                bail!("cannot focus offline node {node_id}");
            }
        }
        *self
            .inner
            .focused
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = node_id.to_string();
        self.inner.emit(MeshRuntimeEvent::Focus {
            focused_node_id: node_id.to_string(),
            kvm_enabled: self.inner.kvm_enabled.load(Ordering::Relaxed),
        });
        self.inner.emit_state();
        Ok(())
    }

    pub fn toggle_kvm_enabled(&self, enabled: bool) -> bool {
        self.inner.kvm_enabled.store(enabled, Ordering::Relaxed);
        if !enabled {
            self.inner.send_release_all();
        }
        let focused = self
            .inner
            .focused
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        self.inner.emit(MeshRuntimeEvent::Focus {
            focused_node_id: focused,
            kvm_enabled: enabled,
        });
        self.inner.emit_state();
        enabled
    }

    pub fn trigger_panic_release(&self) {
        self.inner.kvm_enabled.store(false, Ordering::Relaxed);
        self.inner.send_release_all();
        let focused = self
            .inner
            .focused
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        self.inner.emit(MeshRuntimeEvent::Focus {
            focused_node_id: focused,
            kvm_enabled: false,
        });
        self.record_audit_local(
            AuditSource::System,
            AuditSeverity::Alert,
            "user".into(),
            "panic release: all input released".into(),
            None,
            None,
        );
        self.inner.emit_state();
    }

    pub fn set_node_scroll_invert(&self, node_id: &str, invert: bool) -> Result<()> {
        self.inner
            .config
            .set_scroll_invert(node_id, invert)
            .context("persist scroll setting")?;
        if node_id == self.inner.node_id {
            self.inner
                .local_scroll_invert
                .store(invert, Ordering::Relaxed);
        } else {
            let mut peers = self
                .inner
                .peers
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let peer = peers
                .get_mut(node_id)
                .ok_or_else(|| anyhow!("peer {node_id} is not known"))?;
            peer.info.scroll_invert = invert;
        }
        self.inner.emit_state();
        Ok(())
    }

    pub fn get_keymap_config(&self) -> RemapMatrixConfig {
        self.inner.config.keymap()
    }

    pub fn save_keymap_config(&self, config: RemapMatrixConfig) -> Result<RemapMatrixConfig> {
        self.inner
            .config
            .set_keymap(config.clone())
            .context("persist keymap")?;
        self.inner.emit_state();
        Ok(config)
    }

    pub fn set_clipboard_mode(&self, node_id: &str, mode: ClipboardSyncMode) -> Result<()> {
        self.inner
            .config
            .set_clipboard_mode(node_id, mode)
            .context("persist clipboard mode")?;
        if node_id == self.inner.node_id {
            *self
                .inner
                .local_clipboard_mode
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = mode;
        } else {
            let mut peers = self
                .inner
                .peers
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if let Some(peer) = peers.get_mut(node_id) {
                peer.info.clipboard_mode = mode;
            }
        }
        self.inner.emit_state();
        Ok(())
    }

    pub fn push_clipboard_text(&self, text: String) -> Result<ClipboardItem> {
        Ok(self.inner.clipboard.push_local_text(text))
    }

    pub async fn send_files(
        &self,
        target_nodes: Vec<NodeId>,
        file_paths: Vec<String>,
    ) -> Result<Vec<FileTransferRecord>> {
        if target_nodes.is_empty() {
            bail!("send_files requires at least one target node");
        }
        if file_paths.is_empty() {
            return Ok(Vec::new());
        }
        let mut results = Vec::new();
        for path in file_paths {
            let path_for_hash = path.clone();
            let (filename, total_bytes, sha) = tokio::task::spawn_blocking(move || {
                TransferManager::inspect_file_streaming(&path_for_hash)
            })
            .await
            .context("file hash task cancelled")??;
            for target in &target_nodes {
                let mut record = TransferManager::sender_record(
                    &filename,
                    total_bytes,
                    &self.inner.node_id,
                    vec![target.clone()],
                    &sha,
                );
                if self.inner.is_isolated(target) {
                    record.status = TransferStatus::Failed;
                    record.error = Some("target node is isolated".into());
                    self.inner.transfers.track(record.clone());
                    self.inner.emit(MeshRuntimeEvent::Transfer(record.clone()));
                    results.push(record);
                    continue;
                }
                if !self.inner.peer_online(target) {
                    record.status = TransferStatus::Failed;
                    record.error = Some(format!("target node {target} is offline"));
                    self.inner.transfers.track(record.clone());
                    self.inner.emit(MeshRuntimeEvent::Transfer(record.clone()));
                    results.push(record);
                    continue;
                }

                let (ack_tx, mut ack_rx) = mpsc::unbounded_channel();
                self.inner
                    .pending_acks
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .insert(record.id.clone(), ack_tx);
                let offer = MeshWireMessage::FileOffer {
                    transfer_id: record.id.clone(),
                    filename: filename.clone(),
                    size_bytes: total_bytes,
                    sha256: sha.clone(),
                    source_node: self.inner.node_id.clone(),
                    target_nodes: vec![target.clone()],
                };
                if let Err(error) = self.inner.send_to(target, offer) {
                    self.inner
                        .pending_acks
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .remove(&record.id);
                    record.status = TransferStatus::Failed;
                    record.error = Some(error.to_string());
                    self.inner.transfers.track(record.clone());
                    self.inner.emit(MeshRuntimeEvent::Transfer(record.clone()));
                    results.push(record);
                    continue;
                }

                record.status = TransferStatus::InProgress;
                self.inner.transfers.track(record.clone());
                self.inner.emit(MeshRuntimeEvent::Transfer(record.clone()));

                let mut send_error: Option<String> = None;
                if total_bytes == 0 {
                    let chunk = MeshWireMessage::FileChunk {
                        transfer_id: record.id.clone(),
                        offset: 0,
                        data_base64: String::new(),
                        eof: true,
                    };
                    if let Err(error) = self.inner.send_to(target, chunk) {
                        send_error = Some(error.to_string());
                    }
                } else {
                    match tokio::fs::File::open(&path).await {
                        Ok(mut file) => {
                            let mut buf = vec![0u8; CHUNK_BYTES];
                            let mut offset: u64 = 0;
                            let mut chunks_sent: u64 = 0;
                            loop {
                                match file.read(&mut buf).await {
                                    Ok(0) => {
                                        if offset < total_bytes {
                                            send_error = Some(format!(
                                                "file truncated while sending ({offset}/{total_bytes} bytes)"
                                            ));
                                        }
                                        break;
                                    }
                                    Ok(n) => {
                                        let next_offset = offset.saturating_add(n as u64);
                                        let eof = next_offset >= total_bytes;
                                        let message = MeshWireMessage::FileChunk {
                                            transfer_id: record.id.clone(),
                                            offset,
                                            data_base64: base64::engine::general_purpose::STANDARD
                                                .encode(&buf[..n]),
                                            eof,
                                        };
                                        if let Err(error) = self.inner.send_to(target, message) {
                                            send_error = Some(error.to_string());
                                            break;
                                        }
                                        offset = next_offset;
                                        chunks_sent += 1;
                                        record.transferred_bytes = offset;
                                        // Throttle UI progress updates (~every 256 KB) to avoid event flooding.
                                        if !eof && chunks_sent % 4 == 0 {
                                            self.inner.transfers.track(record.clone());
                                            self.inner
                                                .emit(MeshRuntimeEvent::Transfer(record.clone()));
                                        }
                                        if eof {
                                            break;
                                        }
                                    }
                                    Err(err) => {
                                        send_error = Some(format!("read file {path}: {err}"));
                                        break;
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            send_error = Some(format!("open file {path}: {err}"));
                        }
                    }
                }

                if let Some(error) = send_error {
                    record.status = TransferStatus::Failed;
                    record.error = Some(error);
                    self.inner
                        .pending_acks
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .remove(&record.id);
                } else {
                    match tokio::time::timeout(TRANSFER_ACK_TIMEOUT, ack_rx.recv()).await {
                        Ok(Some(MeshWireMessage::FileAck {
                            accepted,
                            received_bytes,
                            saved_path,
                            error,
                            ..
                        })) => {
                            record.transferred_bytes = received_bytes;
                            if accepted {
                                record.status = TransferStatus::Completed;
                                record.saved_path = saved_path;
                            } else {
                                record.status = TransferStatus::Failed;
                                record.error = error.or_else(|| Some("peer rejected file".into()));
                            }
                        }
                        Ok(Some(_)) => {
                            record.status = TransferStatus::Failed;
                            record.error = Some("unexpected transfer acknowledgement".into());
                        }
                        Ok(None) => {
                            record.status = TransferStatus::Failed;
                            record.error = Some("peer disconnected during transfer".into());
                        }
                        Err(_) => {
                            record.status = TransferStatus::Failed;
                            record.error =
                                Some("timed out waiting for file acknowledgement".into());
                        }
                    }
                    self.inner
                        .pending_acks
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .remove(&record.id);
                }

                self.inner.transfers.track(record.clone());
                self.inner.emit(MeshRuntimeEvent::Transfer(record.clone()));
                self.record_audit_local(
                    AuditSource::FileTransfer,
                    if record.status == TransferStatus::Completed {
                        AuditSeverity::Info
                    } else {
                        AuditSeverity::Warn
                    },
                    self.inner.node_id.clone(),
                    format!("file transfer {} -> {}", filename, target),
                    record.error.clone(),
                    None,
                );
                results.push(record);
            }
        }
        self.inner.emit_state();
        Ok(results)
    }

    pub async fn pty_open(
        &self,
        node_id: String,
        title: Option<String>,
        cols: u16,
        rows: u16,
    ) -> Result<PtySessionInfo> {
        let session_id = pty::new_session_id();
        if node_id.is_empty() || node_id == self.inner.node_id {
            let info = self
                .inner
                .pty
                .spawn_local(&session_id, title, cols, rows, None)?;
            self.inner.emit_state();
            return Ok(info);
        }
        if !self.inner.peer_online(&node_id) {
            bail!("peer {node_id} is not online");
        }
        let title = title.unwrap_or_else(|| "Terminal".to_string());
        let info = PtySessionInfo {
            session_id: session_id.clone(),
            node_id: node_id.clone(),
            title: title.clone(),
            shell: "remote".to_string(),
            cols: cols.max(2),
            rows: rows.max(1),
            created_at: Utc::now().to_rfc3339(),
            alive: true,
        };
        self.inner
            .pty
            .register_remote(info.clone(), node_id.clone());
        self.inner
            .send_to(
                &node_id,
                MeshWireMessage::PtyOpen {
                    session_id,
                    title,
                    cols,
                    rows,
                },
            )
            .map_err(|error| {
                self.inner.pty.close(&info.session_id);
                error
            })?;
        self.inner.emit_state();
        Ok(info)
    }

    pub fn pty_write(&self, session_id: String, data_base64: String) -> Result<()> {
        let data = pty::decode_input(&data_base64)?;
        if let Some(peer) = self.inner.pty.remote_peer(&session_id) {
            return self.inner.send_to(
                &peer,
                MeshWireMessage::PtyInput {
                    session_id,
                    data_base64,
                },
            );
        }
        self.inner.pty.write_local(&session_id, &data)
    }

    pub fn pty_resize(&self, session_id: String, cols: u16, rows: u16) -> Result<()> {
        if let Some(peer) = self.inner.pty.remote_peer(&session_id) {
            return self.inner.send_to(
                &peer,
                MeshWireMessage::PtyResize {
                    session_id,
                    cols,
                    rows,
                },
            );
        }
        self.inner.pty.resize_local(&session_id, cols, rows)
    }

    pub fn pty_close(&self, session_id: String) -> Result<()> {
        if let Some(peer) = self.inner.pty.remote_peer(&session_id) {
            self.inner.send_to(
                &peer,
                MeshWireMessage::PtyClose {
                    session_id: session_id.clone(),
                    exit_code: None,
                },
            )?;
        }
        self.inner.pty.close(&session_id);
        self.inner.emit(MeshRuntimeEvent::PtyExit {
            session_id,
            exit_code: None,
        });
        self.inner.emit_state();
        Ok(())
    }

    pub fn save_custom_task(&self, mut spec: CustomTaskSpec) -> Result<CustomTaskSpec> {
        if spec.id.trim().is_empty() {
            spec.id = Uuid::new_v4().to_string();
        }
        if spec.node_id.trim().is_empty() {
            spec.node_id = self.inner.node_id.clone();
        }
        let saved = self
            .inner
            .config
            .upsert_custom_task(spec)
            .context("persist custom task")?;
        self.inner.emit_state();
        Ok(saved)
    }

    pub fn delete_custom_task(&self, task_id: String) -> Result<()> {
        self.inner.tasks.remove(&task_id);
        self.inner
            .config
            .remove_custom_task(&task_id)
            .context("persist custom task removal")?;
        self.inner.emit_state();
        Ok(())
    }

    pub async fn run_custom_task(&self, task_id: String) -> Result<CustomTaskStatus> {
        let spec = self
            .inner
            .config
            .custom_task(&task_id)
            .ok_or_else(|| anyhow!("custom task {task_id} not found"))?;
        if spec.node_id.is_empty() || spec.node_id == self.inner.node_id {
            let status = self.inner.tasks.run(&task_id)?;
            self.inner.emit_state();
            return Ok(status);
        }
        let peer = spec.node_id.clone();
        self.inner
            .request_task(&peer, TaskAction::Upsert { spec: spec.clone() })
            .await?;
        let reply = self
            .inner
            .request_task(
                &peer,
                TaskAction::Run {
                    task_id: task_id.clone(),
                },
            )
            .await?;
        if let Some(error) = reply.error {
            bail!("remote task failed: {error}");
        }
        reply
            .statuses
            .into_iter()
            .find(|status| status.task_id == task_id)
            .ok_or_else(|| anyhow!("remote peer returned no task status"))
    }

    pub async fn stop_custom_task(&self, task_id: String) -> Result<CustomTaskStatus> {
        let spec = self
            .inner
            .config
            .custom_task(&task_id)
            .ok_or_else(|| anyhow!("custom task {task_id} not found"))?;
        if spec.node_id.is_empty() || spec.node_id == self.inner.node_id {
            let status = self.inner.tasks.stop(&task_id).await?;
            self.inner.emit_state();
            return Ok(status);
        }
        let reply = self
            .inner
            .request_task(
                &spec.node_id,
                TaskAction::Stop {
                    task_id: task_id.clone(),
                },
            )
            .await?;
        if let Some(error) = reply.error {
            bail!("remote task stop failed: {error}");
        }
        reply
            .statuses
            .into_iter()
            .find(|status| status.task_id == task_id)
            .ok_or_else(|| anyhow!("remote peer returned no task status"))
    }

    pub fn get_audit_events(
        &self,
        node_id: Option<NodeId>,
        source: Option<AuditSource>,
        limit: Option<usize>,
    ) -> Vec<AuditEvent> {
        self.inner.audit.query(node_id.as_deref(), source, limit)
    }

    pub fn clear_audit_events(&self) {
        self.inner.audit.clear();
        self.inner.emit_state();
    }

    pub async fn toggle_node_sshd(&self, node_id: NodeId, enable: bool) -> Result<()> {
        if node_id == self.inner.node_id {
            audit::toggle_local_sshd(enable).await?;
            self.inner.local_ssh.store(enable, Ordering::Relaxed);
            self.record_audit_local(
                AuditSource::OpenSsh,
                AuditSeverity::Info,
                "user".into(),
                format!("sshd {}", if enable { "enabled" } else { "disabled" }),
                None,
                None,
            );
            self.inner.emit_state();
            return Ok(());
        }
        if !self.inner.peer_online(&node_id) {
            bail!("peer {node_id} is not online");
        }
        self.inner.send_to(
            &node_id,
            MeshWireMessage::NodeControl {
                action: NodeControlAction::ToggleSshd { enable },
            },
        )?;
        Ok(())
    }

    pub async fn send_input_datagram(&self, target_node: &str, event: InputEvent) -> Result<()> {
        if target_node == self.inner.node_id {
            return Ok(());
        }
        if self.inner.is_isolated(target_node) {
            bail!("node {target_node} is isolated");
        }
        if !self.inner.kvm_enabled.load(Ordering::Relaxed) {
            bail!("KVM input is disabled");
        }
        self.inner.ensure_peer_online(target_node)?;
        let datagram = InputDatagram {
            seq: self.inner.next_seq(),
            source_node: self.inner.node_id.clone(),
            target_node: target_node.to_string(),
            event,
        };
        // Send over the pinned mTLS TCP_NODELAY priority lane so Windows Firewall
        // or virtual NICs cannot black-hole KVM input while control status shows Online.
        self.inner
            .send_priority_to(target_node, MeshWireMessage::Input { datagram })
            .context("send input datagram over priority TLS lane")
    }

    pub fn set_local_role(&self, role: NodeRole) {
        *self
            .inner
            .role
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = role;
        let info = self.inner.local_node_info();
        self.inner
            .broadcast(MeshWireMessage::NodeInfoUpdate { node: info });
        self.inner.emit_state();
    }

    pub fn update_local_displays(
        &self,
        displays: Vec<DisplayRect>,
        is_elevated: bool,
        has_accessibility: bool,
    ) {
        *self
            .inner
            .local_displays
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = displays;
        *self
            .inner
            .local_flags
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = (is_elevated, has_accessibility);
        let info = self.inner.local_node_info();
        self.inner
            .broadcast(MeshWireMessage::NodeInfoUpdate { node: info });
        self.inner.emit_state();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_audit_local(
        &self,
        source: AuditSource,
        severity: AuditSeverity,
        actor: String,
        summary: String,
        detail: Option<String>,
        exit_code: Option<i32>,
    ) {
        let event = audit::make_event(
            self.inner.node_id.clone(),
            self.inner.node_name.clone(),
            source,
            severity,
            actor,
            summary,
            detail,
            exit_code,
            None,
        );
        self.inner.audit.add(event.clone());
        self.inner.emit(MeshRuntimeEvent::Audit(event.clone()));
        self.inner.broadcast(MeshWireMessage::AuditPush { event });
        self.inner.emit_state();
    }

    pub fn shutdown(&self) {
        if self.inner.shutdown_flag.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.inner.shutdown_tx.send(true);
        self.inner.pty.shutdown();
        self.inner.tasks.shutdown();
        self.inner.clipboard.shutdown();
        if let Some(manager) = self
            .inner
            .discovery
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
        {
            manager.shutdown();
        }
        self.inner
            .peers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
        let handles: Vec<JoinHandle<()>> = {
            let mut guard = self
                .inner
                .join_handles
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            guard.drain(..).collect()
        };
        for handle in handles {
            handle.abort();
        }
        tracing::info!(node_id = %self.inner.node_id, "MeshDesk runtime stopped");
    }
}

impl Drop for MeshRuntime {
    fn drop(&mut self) {
        // Ensure listeners, connection readers, PTYs, tasks, and the clipboard
        // poller are all torn down even when the caller forgets shutdown().
        self.shutdown();
    }
}

impl RuntimeInner {
    fn control_port(&self) -> u16 {
        self.control_port.load(Ordering::Relaxed)
    }

    fn input_port(&self) -> u16 {
        self.input_port.load(Ordering::Relaxed)
    }

    fn next_seq(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::Relaxed)
    }

    fn emit(&self, event: MeshRuntimeEvent) {
        let _ = self.event_tx.send(event);
    }

    fn emit_state(&self) {
        let snapshot = self.state_snapshot();
        self.emit(MeshRuntimeEvent::State(snapshot));
    }

    fn local_role(&self) -> NodeRole {
        *self
            .role
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn local_node_info(&self) -> NodeInfo {
        let (is_elevated, has_accessibility) = *self
            .local_flags
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        NodeInfo {
            node_id: self.node_id.clone(),
            name: self.node_name.clone(),
            os: self.os,
            role: self.local_role(),
            addr: self
                .advertise_addr
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .clone(),
            control_port: self.control_port(),
            input_port: self.input_port(),
            displays: self
                .local_displays
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .clone(),
            status: PeerStatus::Online,
            rtt_ms: None,
            clipboard_mode: *self
                .local_clipboard_mode
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()),
            scroll_invert: self.local_scroll_invert.load(Ordering::Relaxed),
            ssh_enabled: self.local_ssh.load(Ordering::Relaxed),
            is_local: true,
            is_elevated,
            has_accessibility,
            supports_mac_raw_events: self.os == OsKind::MacOs,
        }
    }

    fn state_snapshot(&self) -> MeshStateSnapshot {
        let mut nodes = vec![self.local_node_info()];
        let peer_snapshot: Vec<NodeInfo> = {
            let peers = self
                .peers
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            peers.values().map(|peer| peer.info.clone()).collect()
        };
        let telemetry = self
            .telemetry
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        for mut peer in peer_snapshot {
            if let Some(host) = telemetry.get(&peer.node_id) {
                peer.ssh_enabled = host.sshd_running.unwrap_or(false);
            }
            nodes.push(peer);
        }
        nodes.sort_by(|left, right| {
            right
                .is_local
                .cmp(&left.is_local)
                .then_with(|| left.node_id.cmp(&right.node_id))
        });

        let focused = self
            .focused
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let focused = if focused == self.node_id || self.peer_exists(&focused) {
            focused
        } else {
            self.node_id.clone()
        };
        let active_pairing = {
            let guard = self
                .pairing
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            guard.as_ref().and_then(|pairing| {
                if pairing.expires_at > Utc::now() {
                    Some(pairing.info.clone())
                } else {
                    None
                }
            })
        };

        MeshStateSnapshot {
            local_node_id: self.node_id.clone(),
            nodes,
            discovered: self
                .discovered
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .clone(),
            topology: self.config.topology(),
            focused_node_id: focused,
            kvm_enabled: self.kvm_enabled.load(Ordering::Relaxed),
            active_pairing,
            telemetry,
            clipboard_history: self.clipboard.history(),
            transfers: self.transfers.records(),
            pty_sessions: self.pty.session_infos(),
            custom_tasks: self.config.custom_tasks(),
            task_statuses: self.tasks.statuses(),
            audit_events: self.audit.query(None, None, Some(200)),
        }
    }

    fn peer_exists(&self, node_id: &str) -> bool {
        self.peers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .contains_key(node_id)
    }

    fn peer_online(&self, node_id: &str) -> bool {
        self.peers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(node_id)
            .and_then(|peer| peer.tx.as_ref())
            .is_some()
    }

    fn ensure_peer_online(&self, node_id: &str) -> Result<()> {
        let peers = self
            .peers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let peer = peers
            .get(node_id)
            .ok_or_else(|| anyhow!("peer {node_id} is not known"))?;
        if peer.tx.is_none() {
            bail!("peer {node_id} is offline");
        }
        Ok(())
    }

    fn is_isolated(&self, node_id: &str) -> bool {
        self.isolated
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .contains(node_id)
    }

    fn clipboard_mode_for(&self, node_id: &str) -> ClipboardSyncMode {
        self.config.clipboard_mode(node_id)
    }

    fn local_clipboard_mode(&self) -> ClipboardSyncMode {
        *self
            .local_clipboard_mode
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn is_authorized_udp_peer(&self, source_node: &str, src_ip: IpAddr) -> bool {
        if self.is_isolated(source_node) {
            return false;
        }
        let peers = self
            .peers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(peer) = peers.get(source_node) else {
            return false;
        };
        if peer.tx.is_none() {
            return false;
        }
        match peer.peer_ip.or_else(|| peer.addr.parse::<IpAddr>().ok()) {
            Some(expected_ip) => expected_ip == src_ip || (expected_ip.is_loopback() && src_ip.is_loopback()),
            None => false,
        }
    }

    fn set_isolated_node(&self, node_id: &str, isolated: bool) -> Result<()> {
        let mut peers = self
            .peers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let peer = peers
            .get_mut(node_id)
            .ok_or_else(|| anyhow!("peer {node_id} is not known"))?;
        let connected = peer.tx.is_some();
        if isolated {
            peer.info.status = PeerStatus::Isolated;
        } else {
            peer.info.status = if connected {
                PeerStatus::Online
            } else {
                PeerStatus::Offline
            };
        }
        drop(peers);
        if isolated {
            self.isolated
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(node_id.to_string());
        } else {
            self.isolated
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(node_id);
        }
        let reset_focus = {
            let mut focused = self
                .focused
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if isolated && *focused == node_id {
                *focused = self.node_id.clone();
                true
            } else {
                false
            }
        };
        if reset_focus {
            self.emit(MeshRuntimeEvent::Focus {
                focused_node_id: self.node_id.clone(),
                kvm_enabled: self.kvm_enabled.load(Ordering::Relaxed),
            });
        }
        self.emit_state();
        Ok(())
    }

    fn send_to(&self, node_id: &str, message: MeshWireMessage) -> Result<()> {
        let tx = {
            let peers = self
                .peers
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let peer = peers
                .get(node_id)
                .ok_or_else(|| anyhow!("peer {node_id} is not known"))?;
            peer.tx
                .clone()
                .ok_or_else(|| anyhow!("peer {node_id} is offline"))?
        };
        tx.send(message)
            .map_err(|_| anyhow!("peer {node_id} disconnected"))
    }

    fn send_priority_to(&self, node_id: &str, message: MeshWireMessage) -> Result<()> {
        let tx = {
            let peers = self
                .peers
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let peer = peers
                .get(node_id)
                .ok_or_else(|| anyhow!("peer {node_id} is not known"))?;
            peer.high_tx
                .clone()
                .or_else(|| peer.tx.clone())
                .ok_or_else(|| anyhow!("peer {node_id} is offline"))?
        };
        tx.send(message)
            .map_err(|_| anyhow!("peer {node_id} disconnected"))
    }

    fn broadcast(&self, message: MeshWireMessage) -> usize {
        let senders: Vec<mpsc::UnboundedSender<MeshWireMessage>> = {
            let peers = self
                .peers
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            peers.values().filter_map(|peer| peer.tx.clone()).collect()
        };
        let mut sent = 0;
        for sender in senders {
            if sender.send(message.clone()).is_ok() {
                sent += 1;
            }
        }
        sent
    }

    fn send_topology_sync(&self, tx: &mpsc::UnboundedSender<MeshWireMessage>) {
        let topology_to_sync = self.config.topology();
        if !topology_to_sync.placements.is_empty() {
            let _ = tx.send(MeshWireMessage::TopologySync {
                topology: topology_to_sync,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn upsert_peer_conn(
        &self,
        mut info: NodeInfo,
        tx: mpsc::UnboundedSender<MeshWireMessage>,
        high_tx: mpsc::UnboundedSender<MeshWireMessage>,
        conn_id: String,
        fingerprint: String,
        addr: String,
        peer_ip: Option<IpAddr>,
    ) {
        info.status = PeerStatus::Online;
        info.is_local = false;
        let _ = self.config.update_peer_metadata(&info, Some(&addr));
        let resolved_ip = peer_ip.or_else(|| addr.parse::<IpAddr>().ok());
        {
            let mut peers = self
                .peers
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let entry = peers
                .entry(info.node_id.clone())
                .or_insert_with(|| PeerConn {
                    info: info.clone(),
                    addr: addr.clone(),
                    peer_ip: resolved_ip,
                    fingerprint: fingerprint.clone(),
                    tx: None,
                    high_tx: None,
                    conn_id: None,
                });
            if info.displays.is_empty() && !entry.info.displays.is_empty() {
                info.displays = entry.info.displays.clone();
            }
            entry.info = info;
            entry.addr = addr;
            entry.peer_ip = resolved_ip;
            entry.fingerprint = fingerprint;
            entry.tx = Some(tx);
            entry.high_tx = Some(high_tx);
            entry.conn_id = Some(conn_id);
        }
        self.emit_state();
    }

    fn mark_offline(&self, node_id: &str, conn_id: &str) {
        let changed = {
            let mut peers = self
                .peers
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if let Some(peer) = peers.get_mut(node_id) {
                if peer.conn_id.as_deref() == Some(conn_id) {
                    peer.tx = None;
                    peer.high_tx = None;
                    peer.conn_id = None;
                    peer.info.status = if self.is_isolated(node_id) {
                        PeerStatus::Isolated
                    } else {
                        PeerStatus::Offline
                    };
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if changed {
            // Terminate orphan local PTYs opened by this peer and notify UI for dead remote tabs.
            let dead_remote_ptys = self.pty.close_all_for_peer(node_id);
            for session_id in dead_remote_ptys {
                self.emit(MeshRuntimeEvent::PtyExit {
                    session_id,
                    exit_code: None,
                });
            }
            // Cancel and clean up any partial inbound file transfers from this peer.
            for cancelled in self.transfers.cancel_from_peer(node_id) {
                self.emit(MeshRuntimeEvent::Transfer(cancelled));
            }
            let reset_focus = {
                let mut focused = self
                    .focused
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                if *focused == node_id {
                    *focused = self.node_id.clone();
                    true
                } else {
                    false
                }
            };
            if reset_focus {
                self.emit(MeshRuntimeEvent::Focus {
                    focused_node_id: self.node_id.clone(),
                    kvm_enabled: self.kvm_enabled.load(Ordering::Relaxed),
                });
            }
            self.emit_state();
        }
    }

    fn update_rtt(&self, node_id: &str, rtt_ms: f32) {
        let mut peers = self
            .peers
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(peer) = peers.get_mut(node_id) {
            peer.info.rtt_ms = Some(rtt_ms);
        }
    }

    fn send_release_all(&self) {
        let peers: Vec<(String, String, u16)> = {
            let peers = self
                .peers
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            peers
                .values()
                .filter(|peer| peer.tx.is_some())
                .map(|peer| {
                    (
                        peer.info.node_id.clone(),
                        peer.addr.clone(),
                        peer.info.input_port,
                    )
                })
                .collect()
        };
        for (node_id, addr, input_port) in peers {
            if self.is_isolated(&node_id) {
                continue;
            }
            let datagram = InputDatagram {
                seq: self.next_seq(),
                source_node: self.node_id.clone(),
                target_node: node_id.clone(),
                event: InputEvent::ReleaseAll,
            };
            let _ = self.send_priority_to(
                &node_id,
                MeshWireMessage::Input {
                    datagram: datagram.clone(),
                },
            );
            if let Ok(bytes) = encode_input_datagram(&datagram) {
                if let Ok(ip) = addr.parse::<IpAddr>() {
                    let address = SocketAddr::new(ip, input_port);
                    let _ = self.udp.try_send_to(&bytes, address);
                }
            }
        }
    }

    fn panic_release_local(&self) {
        self.kvm_enabled.store(false, Ordering::Relaxed);
        let focused = self
            .focused
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        self.emit(MeshRuntimeEvent::Focus {
            focused_node_id: focused,
            kvm_enabled: false,
        });
        self.emit_state();
    }

    /// Validate the active 6-digit pairing code.  Consumes the code on success
    /// (one-time use) and invalidates it after 5 failed attempts to block brute force.
    fn verify_pairing_code(&self, code: &str) -> bool {
        const MAX_FAILED_ATTEMPTS: u8 = 5;
        let (accepted, state_changed) = {
            let mut guard = self
                .pairing
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            match guard.as_mut() {
                Some(pairing) => {
                    if pairing.expires_at <= Utc::now() {
                        *guard = None;
                        (false, true)
                    } else if pairing.info.code == code {
                        *guard = None;
                        (true, true)
                    } else {
                        pairing.failed_attempts = pairing.failed_attempts.saturating_add(1);
                        if pairing.failed_attempts >= MAX_FAILED_ATTEMPTS {
                            tracing::warn!(
                                "pairing code invalidated after {MAX_FAILED_ATTEMPTS} failed attempts"
                            );
                            *guard = None;
                            (false, true)
                        } else {
                            (false, false)
                        }
                    }
                }
                None => (false, false),
            }
        };
        if state_changed {
            self.emit_state();
        }
        accepted
    }

    fn trusts(&self, node_id: &str, fingerprint: &str) -> bool {
        self.config
            .trusted_peer(node_id)
            .map(|peer| peer.cert_fingerprint == fingerprint)
            .unwrap_or(false)
    }

    async fn handle_task_action(
        &self,
        action: TaskAction,
    ) -> (Vec<CustomTaskStatus>, Option<String>) {
        match action {
            TaskAction::Upsert { spec } => {
                if let Err(error) = self.config.upsert_custom_task(spec) {
                    return (Vec::new(), Some(error.to_string()));
                }
                (self.tasks.statuses().into_values().collect(), None)
            }
            TaskAction::Delete { task_id } => {
                self.tasks.remove(&task_id);
                if let Err(error) = self.config.remove_custom_task(&task_id) {
                    return (Vec::new(), Some(error.to_string()));
                }
                (self.tasks.statuses().into_values().collect(), None)
            }
            TaskAction::Run { task_id } => match self.tasks.run(&task_id) {
                Ok(status) => (vec![status], None),
                Err(error) => (Vec::new(), Some(error.to_string())),
            },
            TaskAction::Stop { task_id } => match self.tasks.stop(&task_id).await {
                Ok(status) => (vec![status], None),
                Err(error) => (Vec::new(), Some(error.to_string())),
            },
            TaskAction::List => (self.tasks.statuses().into_values().collect(), None),
        }
    }

    async fn request_task(&self, peer: &str, action: TaskAction) -> Result<TaskReply> {
        if !self.peer_online(peer) {
            bail!("peer {peer} is not online");
        }
        let request_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending_tasks
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(request_id.clone(), tx);
        if let Err(error) = self.send_to(
            peer,
            MeshWireMessage::TaskCommand {
                request_id: request_id.clone(),
                action,
            },
        ) {
            self.pending_tasks
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&request_id);
            return Err(error);
        }
        let reply = tokio::time::timeout(TASK_REPLY_TIMEOUT, rx)
            .await
            .context("timed out waiting for remote task result")
            .map_err(|error| {
                self.pending_tasks
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .remove(&request_id);
                error
            })?;
        self.pending_tasks
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&request_id);
        reply.map_err(|_| anyhow!("remote task responder dropped"))
    }
}

impl Drop for RuntimeInner {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
        self.pty.shutdown();
        self.tasks.shutdown();
        self.clipboard.shutdown();
        if let Some(manager) = self
            .discovery
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
        {
            manager.shutdown();
        }
    }
}

fn format_peer_connect_error(addr: &str, control_port: u16, err: std::io::Error) -> anyhow::Error {
    #[cfg(target_os = "macos")]
    {
        if err.raw_os_error() == Some(65) || err.kind() == std::io::ErrorKind::PermissionDenied {
            return anyhow!(
                "connect to {addr}:{control_port} failed ({err}) — macOS 本地网络权限拦截了出站连接，请在「系统设置 → 隐私与安全性 → 本地网络」中重新开关 MeshDesk 后重试"
            );
        }
    }
    anyhow!("connect to {addr}:{control_port} failed: {err}")
}

fn push_handle(inner: &Arc<RuntimeInner>, handle: JoinHandle<()>) {
    let mut handles = inner
        .join_handles
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    handles.retain(|existing| !existing.is_finished());
    handles.push(handle);
}

fn local_ip() -> IpAddr {
    if let Some(ip) = crate::discovery::best_lan_ipv4() {
        return IpAddr::V4(ip);
    }
    if let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("8.8.8.8:80").is_ok() {
            if let Ok(SocketAddr::V4(v4)) = socket.local_addr() {
                if !crate::discovery::is_disallowed_lan_ipv4(*v4.ip()) {
                    return IpAddr::V4(*v4.ip());
                }
            }
        }
    }
    IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
}

/// Bincode-friendly mirror of `InputDatagram`.
///
/// `InputEvent` uses serde's internally-tagged representation, which bincode
/// cannot deserialize (it requires `deserialize_any`).  This mirror uses an
/// externally tagged enum so the UDP plane can still be encoded with bincode.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct InputDatagramWire {
    seq: u64,
    source_node: String,
    target_node: String,
    event: InputEventWire,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum InputEventWire {
    MouseMoveRel {
        dx: i32,
        dy: i32,
    },
    MouseMoveAbs {
        nx: f32,
        ny: f32,
    },
    MouseButton {
        button: MouseButton,
        down: bool,
    },
    MouseScroll {
        dx: i32,
        dy: i32,
    },
    Key {
        key: LogicalKey,
        down: bool,
        mods: ModifierMask,
    },
    ReleaseAll,
    EnterEdge {
        edge: EdgeSide,
        norm_pos: f32,
    },
    LeaveFocus,
    MouseScrollPixel {
        dx: i32,
        dy: i32,
    },
    MacRawEvent {
        event_type: u32,
        data_base64: String,
    },
}

impl From<&InputEvent> for InputEventWire {
    fn from(event: &InputEvent) -> Self {
        match event {
            InputEvent::MouseMoveRel { dx, dy } => Self::MouseMoveRel { dx: *dx, dy: *dy },
            InputEvent::MouseMoveAbs { nx, ny } => Self::MouseMoveAbs { nx: *nx, ny: *ny },
            InputEvent::MouseButton { button, down } => Self::MouseButton {
                button: *button,
                down: *down,
            },
            InputEvent::MouseScroll {
                dx,
                dy,
                pixel: false,
            } => Self::MouseScroll { dx: *dx, dy: *dy },
            InputEvent::MouseScroll {
                dx,
                dy,
                pixel: true,
            } => Self::MouseScrollPixel { dx: *dx, dy: *dy },
            InputEvent::MacRawEvent {
                event_type,
                data_base64,
            } => Self::MacRawEvent {
                event_type: *event_type,
                data_base64: data_base64.clone(),
            },
            InputEvent::Key { key, down, mods } => Self::Key {
                key: *key,
                down: *down,
                mods: *mods,
            },
            InputEvent::ReleaseAll => Self::ReleaseAll,
            InputEvent::EnterEdge { edge, norm_pos } => Self::EnterEdge {
                edge: *edge,
                norm_pos: *norm_pos,
            },
            InputEvent::LeaveFocus => Self::LeaveFocus,
        }
    }
}

impl From<InputEventWire> for InputEvent {
    fn from(event: InputEventWire) -> Self {
        match event {
            InputEventWire::MouseMoveRel { dx, dy } => Self::MouseMoveRel { dx, dy },
            InputEventWire::MouseMoveAbs { nx, ny } => Self::MouseMoveAbs { nx, ny },
            InputEventWire::MouseButton { button, down } => Self::MouseButton { button, down },
            InputEventWire::MouseScroll { dx, dy } => Self::MouseScroll {
                dx,
                dy,
                pixel: false,
            },
            InputEventWire::MouseScrollPixel { dx, dy } => Self::MouseScroll {
                dx,
                dy,
                pixel: true,
            },
            InputEventWire::MacRawEvent {
                event_type,
                data_base64,
            } => Self::MacRawEvent {
                event_type,
                data_base64,
            },
            InputEventWire::Key { key, down, mods } => Self::Key { key, down, mods },
            InputEventWire::ReleaseAll => Self::ReleaseAll,
            InputEventWire::EnterEdge { edge, norm_pos } => Self::EnterEdge { edge, norm_pos },
            InputEventWire::LeaveFocus => Self::LeaveFocus,
        }
    }
}

fn encode_input_datagram(datagram: &InputDatagram) -> Result<Vec<u8>> {
    let wire = InputDatagramWire {
        seq: datagram.seq,
        source_node: datagram.source_node.clone(),
        target_node: datagram.target_node.clone(),
        event: InputEventWire::from(&datagram.event),
    };
    bincode::serialize(&wire).context("serialize input datagram")
}

fn decode_input_datagram(bytes: &[u8]) -> Result<InputDatagram> {
    let wire: InputDatagramWire =
        bincode::deserialize(bytes).context("deserialize input datagram")?;
    Ok(InputDatagram {
        seq: wire.seq,
        source_node: wire.source_node,
        target_node: wire.target_node,
        event: wire.event.into(),
    })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

async fn write_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    message: &MeshWireMessage,
) -> Result<()> {
    let payload = serde_json::to_vec(message).context("serialize wire message")?;
    if payload.len() > MAX_FRAME_BYTES {
        bail!("wire frame too large ({} bytes)", payload.len());
    }
    writer
        .write_all(&(payload.len() as u32).to_be_bytes())
        .await
        .context("write frame length")?;
    writer
        .write_all(&payload)
        .await
        .context("write frame payload")?;
    writer.flush().await.context("flush frame")?;
    Ok(())
}

async fn read_frame<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Option<MeshWireMessage>> {
    let mut length = [0u8; 4];
    match reader.read_exact(&mut length).await {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error).context("read frame length"),
    }
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > MAX_FRAME_BYTES {
        bail!("invalid wire frame length {length}");
    }
    let mut payload = vec![0u8; length];
    reader
        .read_exact(&mut payload)
        .await
        .context("read frame payload")?;
    let message = serde_json::from_slice(&payload).context("parse wire message")?;
    Ok(Some(message))
}

async fn peer_write_loop<W: AsyncWrite + Unpin>(
    mut writer: W,
    mut high_rx: mpsc::UnboundedReceiver<MeshWireMessage>,
    mut normal_rx: mpsc::UnboundedReceiver<MeshWireMessage>,
) {
    let mut high_open = true;
    let mut normal_open = true;
    while high_open || normal_open {
        let message = tokio::select! {
            biased;
            res = high_rx.recv(), if high_open => {
                match res {
                    Some(msg) => msg,
                    None => {
                        high_open = false;
                        continue;
                    }
                }
            }
            res = normal_rx.recv(), if normal_open => {
                match res {
                    Some(msg) => msg,
                    None => {
                        normal_open = false;
                        continue;
                    }
                }
            }
        };
        if let Err(error) = write_frame(&mut writer, &message).await {
            tracing::debug!("peer write loop ended: {error}");
            break;
        }
    }
}

async fn peer_read_loop<R: AsyncRead + Unpin>(
    inner: Arc<RuntimeInner>,
    mut reader: R,
    node_id: NodeId,
    conn_id: String,
) {
    loop {
        match tokio::time::timeout(StdDuration::from_secs(20), read_frame(&mut reader)).await {
            Ok(Ok(Some(message))) => {
                handle_wire(inner.clone(), Some(&node_id), &conn_id, message).await;
            }
            Ok(Ok(None)) => break,
            Ok(Err(error)) => {
                tracing::debug!(peer = %node_id, "peer read loop ended: {error}");
                break;
            }
            Err(_) => {
                tracing::debug!(peer = %node_id, "peer read timed out waiting for heartbeat/traffic; marking offline");
                break;
            }
        }
    }
    inner.mark_offline(&node_id, &conn_id);
}

struct DialGuard {
    inner: Arc<RuntimeInner>,
    node_id: NodeId,
}

impl Drop for DialGuard {
    fn drop(&mut self) {
        self.inner
            .dialing
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&self.node_id);
    }
}

async fn dial_trusted_peer(inner: Arc<RuntimeInner>, peer: TrustedPeer) {
    if inner.shutdown_flag.load(Ordering::Relaxed)
        || inner.is_isolated(&peer.node_id)
        || inner.peer_online(&peer.node_id)
    {
        return;
    }
    {
        let mut dialing = inner
            .dialing
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if !dialing.insert(peer.node_id.clone()) {
            return;
        }
    }
    let _guard = DialGuard {
        inner: inner.clone(),
        node_id: peer.node_id.clone(),
    };

    let Ok(client_config) = inner
        .identity
        .client_config(vec![peer.cert_fingerprint.clone()], false)
    else {
        return;
    };
    let tcp = match tokio::time::timeout(
        StdDuration::from_secs(5),
        TcpStream::connect((peer.addr.as_str(), peer.control_port)),
    )
    .await
    {
        Ok(Ok(stream)) => stream,
        _ => return,
    };
    tcp.set_nodelay(true).ok();
    let peer_ip = tcp.peer_addr().ok().map(|a| a.ip());
    let Ok(server_name) = ServerName::try_from(peer.addr.clone()) else {
        return;
    };
    let connector = TlsConnector::from(client_config);
    let tls = match tokio::time::timeout(
        StdDuration::from_secs(5),
        connector.connect(server_name, tcp),
    )
    .await
    {
        Ok(Ok(tls)) => tls,
        _ => return,
    };

    let (mut reader, mut writer) = tokio::io::split(tls);
    let hello = MeshWireMessage::Hello {
        protocol_version: PROTOCOL_VERSION,
        node: inner.local_node_info(),
        cert_fingerprint: inner.identity.fingerprint.clone(),
    };
    if write_frame(&mut writer, &hello).await.is_err() {
        return;
    }
    let reply = match tokio::time::timeout(StdDuration::from_secs(5), read_frame(&mut reader)).await
    {
        Ok(Ok(Some(msg))) => msg,
        _ => return,
    };
    let MeshWireMessage::Hello {
        protocol_version,
        mut node,
        cert_fingerprint,
    } = reply
    else {
        return;
    };
    if protocol_version != PROTOCOL_VERSION
        || node.node_id != peer.node_id
        || !inner.trusts(&node.node_id, &cert_fingerprint)
        || inner.peer_online(&peer.node_id)
    {
        return;
    }
    if node.addr.trim().is_empty() || node.addr == "0.0.0.0" || node.addr == "::" {
        node.addr = peer.addr.clone();
    }
    if node.control_port == 0 {
        node.control_port = peer.control_port;
    }
    if node.input_port == 0 {
        node.input_port = peer.input_port.max(DEFAULT_INPUT_PORT);
    }
    node.status = PeerStatus::Online;
    node.is_local = false;

    let (tx, rx) = mpsc::unbounded_channel();
    let (high_tx, high_rx) = mpsc::unbounded_channel();
    let conn_id = Uuid::new_v4().to_string();
    inner.upsert_peer_conn(
        node,
        tx.clone(),
        high_tx,
        conn_id.clone(),
        cert_fingerprint,
        peer.addr.clone(),
        peer_ip,
    );
    inner.send_topology_sync(&tx);
    let write_handle = tokio::spawn(peer_write_loop(writer, high_rx, rx));
    push_handle(&inner, write_handle);
    let read_inner = inner.clone();
    let read_id = peer.node_id.clone();
    let read_handle = tokio::spawn(async move {
        peer_read_loop(read_inner, reader, read_id, conn_id).await;
    });
    push_handle(&inner, read_handle);
    tracing::info!(peer = %peer.node_id, addr = %peer.addr, "auto-connected trusted peer");
}

fn spawn_reconnect_loop(inner: Arc<RuntimeInner>) {
    let mut shutdown = inner.shutdown_tx.subscribe();
    let inner_for_task = inner.clone();
    let handle = tokio::spawn(async move {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() { return; }
            }
            _ = tokio::time::sleep(StdDuration::from_millis(400)) => {}
        }
        let mut interval = tokio::time::interval(StdDuration::from_secs(4));
        let mut tick: u64 = 0;
        let mut active_cycle: u64 = 0;
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() { break; }
                }
                _ = interval.tick() => {
                    let lightweight = inner_for_task.lightweight_mode.load(Ordering::Relaxed);
                    let run_now = !lightweight || tick % 2 == 0;
                    tick = tick.wrapping_add(1);
                    if !run_now {
                        continue;
                    }
                    let even_cycle = active_cycle % 2 == 0;
                    active_cycle = active_cycle.wrapping_add(1);
                    let candidates: Vec<TrustedPeer> = {
                        let peers = inner_for_task
                            .peers
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner());
                        inner_for_task
                            .config
                            .trusted_peers()
                            .into_iter()
                            .filter(|tp| {
                                !inner_for_task.is_isolated(&tp.node_id)
                                    && peers
                                        .get(&tp.node_id)
                                        .map(|p| p.tx.is_none())
                                        .unwrap_or(true)
                                    && (!even_cycle || inner_for_task.node_id < tp.node_id)
                            })
                            .collect()
                    };
                    for peer in candidates {
                        let inner_dial = inner_for_task.clone();
                        tokio::spawn(async move {
                            dial_trusted_peer(inner_dial, peer).await;
                        });
                    }
                }
            }
        }
    });
    push_handle(&inner, handle);
}

fn spawn_control_listener(inner: Arc<RuntimeInner>, listener: TcpListener) {
    let acceptor = TlsAcceptor::from(inner.server_config.clone());
    let mut shutdown = inner.shutdown_tx.subscribe();
    let inner_for_task = inner.clone();
    let handle = tokio::spawn(async move {
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() { break; }
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, peer_addr)) => {
                            let connection_inner = inner_for_task.clone();
                            let acceptor = acceptor.clone();
                            let handle = tokio::spawn(async move {
                                if let Err(error) = handle_inbound(connection_inner.clone(), acceptor, stream, peer_addr).await {
                                    tracing::debug!("inbound control connection ended: {error}");
                                }
                            });
                            push_handle(&inner_for_task, handle);
                        }
                        Err(error) => {
                            tracing::warn!("control accept failed: {error}");
                            tokio::time::sleep(StdDuration::from_millis(100)).await;
                        }
                    }
                }
            }
        }
    });
    push_handle(&inner, handle);
}

async fn handle_inbound(
    inner: Arc<RuntimeInner>,
    acceptor: TlsAcceptor,
    stream: TcpStream,
    peer_addr: SocketAddr,
) -> Result<()> {
    stream.set_nodelay(true).ok();
    let tls = tokio::time::timeout(StdDuration::from_secs(10), acceptor.accept(stream))
        .await
        .context("TLS accept timed out")?
        .context("TLS accept failed")?;
    // Strictly extract the client certificate fingerprint verified by the mTLS handshake.
    let verified_client_fp =
        tls::peer_certificate_fingerprint(tls.get_ref().1.peer_certificates())
            .ok_or_else(|| anyhow!("peer did not present a verified mTLS client certificate"))?;
    let (mut reader, writer) = tokio::io::split(tls);
    let (tx, rx) = mpsc::unbounded_channel();
    let (high_tx, high_rx) = mpsc::unbounded_channel();
    let conn_id = Uuid::new_v4().to_string();
    let writer_inner = inner.clone();
    let handle = tokio::spawn(peer_write_loop(writer, high_rx, rx));
    push_handle(&writer_inner, handle);

    let mut registered: Option<NodeId> = None;
    while registered.is_none() {
        let frame = tokio::time::timeout(StdDuration::from_secs(10), read_frame(&mut reader))
            .await
            .context("inbound handshake timed out")?
            .context("read inbound handshake")?;
        let Some(message) = frame else {
            return Ok(());
        };
        match message {
            MeshWireMessage::PairRequest {
                node,
                pairing_code,
                cert_fingerprint,
            } => {
                if !cert_fingerprint.is_empty() && cert_fingerprint != verified_client_fp {
                    let _ = tx.send(MeshWireMessage::PairAccept {
                        accepted: false,
                        node: inner.local_node_info(),
                        reason: Some("mTLS client certificate fingerprint mismatch".into()),
                    });
                    return Ok(());
                }
                let accepted = inner.verify_pairing_code(&pairing_code);
                if !accepted {
                    let _ = tx.send(MeshWireMessage::PairAccept {
                        accepted: false,
                        node: inner.local_node_info(),
                        reason: Some("invalid or expired pairing code".into()),
                    });
                    return Ok(());
                }
                let mut info = node;
                if !peer_addr.ip().is_unspecified() {
                    info.addr = peer_addr.ip().to_string();
                } else if info.addr.trim().is_empty() || info.addr == "0.0.0.0" || info.addr == "::" {
                    info.addr = peer_addr.ip().to_string();
                }
                if info.input_port == 0 {
                    info.input_port = DEFAULT_INPUT_PORT;
                }
                if info.node_id.trim().is_empty() {
                    bail!("pairing request has an empty node id");
                }
                let trusted = TrustedPeer {
                    node_id: info.node_id.clone(),
                    name: info.name.clone(),
                    os: info.os,
                    role: info.role,
                    addr: info.addr.clone(),
                    control_port: info.control_port,
                    input_port: info.input_port,
                    cert_fingerprint: verified_client_fp.clone(),
                    displays: info.displays.clone(),
                };
                if let Err(error) = inner.config.upsert_peer(trusted) {
                    tracing::warn!("failed to persist paired peer: {error}");
                }
                inner.upsert_peer_conn(
                    info.clone(),
                    tx.clone(),
                    high_tx.clone(),
                    conn_id.clone(),
                    verified_client_fp.clone(),
                    info.addr.clone(),
                    Some(peer_addr.ip()),
                );
                let _ = tx.send(MeshWireMessage::PairAccept {
                    accepted: true,
                    node: inner.local_node_info(),
                    reason: None,
                });
                inner.send_topology_sync(&tx);
                tracing::info!(peer = %info.node_id, addr = %peer_addr, "accepted pairing request");
                registered = Some(info.node_id);
            }
            MeshWireMessage::Hello {
                protocol_version,
                node,
                cert_fingerprint,
            } => {
                if protocol_version != PROTOCOL_VERSION {
                    bail!("unsupported protocol version {protocol_version}");
                }
                if cert_fingerprint != verified_client_fp {
                    bail!(
                        "peer {} claimed fingerprint does not match mTLS client certificate",
                        node.node_id
                    );
                }
                if !inner.trusts(&node.node_id, &verified_client_fp) {
                    bail!("untrusted peer {} mTLS certificate fingerprint", node.node_id);
                }
                let mut info = node;
                if !peer_addr.ip().is_unspecified() {
                    info.addr = peer_addr.ip().to_string();
                } else if info.addr.trim().is_empty() || info.addr == "0.0.0.0" || info.addr == "::" {
                    info.addr = peer_addr.ip().to_string();
                }
                if info.input_port == 0 {
                    info.input_port = DEFAULT_INPUT_PORT;
                }
                inner.upsert_peer_conn(
                    info.clone(),
                    tx.clone(),
                    high_tx.clone(),
                    conn_id.clone(),
                    verified_client_fp.clone(),
                    info.addr.clone(),
                    Some(peer_addr.ip()),
                );
                let _ = tx.send(MeshWireMessage::Hello {
                    protocol_version: PROTOCOL_VERSION,
                    node: inner.local_node_info(),
                    cert_fingerprint: inner.identity.fingerprint.clone(),
                });
                inner.send_topology_sync(&tx);
                registered = Some(info.node_id);
            }
            _ => bail!("first control frame was not a Hello or PairRequest"),
        }
    }

    let node_id = registered.expect("registered peer");
    drop(tx);
    drop(high_tx);
    peer_read_loop(inner, reader, node_id, conn_id).await;
    Ok(())
}

fn spawn_udp_listener(inner: Arc<RuntimeInner>) {
    let shutdown = inner.shutdown_tx.subscribe();
    let udp = inner.udp.clone();
    let inner_for_task = inner.clone();
    let handle = tokio::spawn(async move {
        let mut buffer = [0u8; 65536];
        loop {
            if *shutdown.borrow() {
                break;
            }
            match tokio::time::timeout(StdDuration::from_millis(500), udp.recv_from(&mut buffer))
                .await
            {
                Ok(Ok((length, src_addr))) => match decode_input_datagram(&buffer[..length]) {
                    Ok(datagram) => {
                        if datagram.target_node != inner_for_task.node_id {
                            continue;
                        }
                        if !inner_for_task.kvm_enabled.load(Ordering::Relaxed) {
                            continue;
                        }
                        if !inner_for_task.is_authorized_udp_peer(&datagram.source_node, src_addr.ip()) {
                            tracing::debug!(
                                source = %datagram.source_node,
                                addr = %src_addr,
                                "dropped unauthorized UDP input datagram"
                            );
                            continue;
                        }
                        inner_for_task.emit(MeshRuntimeEvent::RemoteInput(datagram));
                    }
                    Err(error) => {
                        tracing::debug!("invalid input datagram: {error}");
                    }
                },
                Ok(Err(error)) => {
                    tracing::debug!("input UDP receive failed: {error}");
                }
                Err(_) => {
                    if *shutdown.borrow() {
                        break;
                    }
                }
            }
        }
    });
    push_handle(&inner, handle);
}

fn spawn_clipboard_forwarder(
    inner: Arc<RuntimeInner>,
    mut receiver: mpsc::UnboundedReceiver<ClipboardItem>,
) {
    let mut shutdown = inner.shutdown_tx.subscribe();
    let inner_for_task = inner.clone();
    let handle = tokio::spawn(async move {
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() { break; }
                }
                event = receiver.recv() => {
                    let Some(item) = event else { break; };
                    inner_for_task.emit(MeshRuntimeEvent::Clipboard(item.clone()));
                    if inner_for_task.local_clipboard_mode() == ClipboardSyncMode::Paused {
                        continue;
                    }
                    let targets: Vec<NodeId> = {
                        let peers = inner_for_task
                            .peers
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner());
                        peers
                            .values()
                            .filter(|peer| peer.tx.is_some())
                            .map(|peer| peer.info.node_id.clone())
                            .collect()
                    };
                    for target in targets {
                        if inner_for_task.is_isolated(&target) {
                            continue;
                        }
                        if inner_for_task.clipboard_mode_for(&target) != ClipboardSyncMode::Bidirectional {
                            continue;
                        }
                        let _ = inner_for_task.send_to(
                            &target,
                            MeshWireMessage::ClipboardPush { item: item.clone() },
                        );
                    }
                }
            }
        }
    });
    push_handle(&inner, handle);
}

fn spawn_pty_forwarder(inner: Arc<RuntimeInner>, mut receiver: mpsc::UnboundedReceiver<PtyEvent>) {
    let mut shutdown = inner.shutdown_tx.subscribe();
    let inner_for_task = inner.clone();
    let handle = tokio::spawn(async move {
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() { break; }
                }
                event = receiver.recv() => {
                    let Some(event) = event else { break; };
                    match event {
                        PtyEvent::Output { session_id, data, owner } => {
                            let data_base64 = pty::encode_output(&data);
                            match owner {
                                None => {
                                    inner_for_task.emit(MeshRuntimeEvent::PtyOutput {
                                        session_id,
                                        data_base64,
                                    });
                                }
                                Some(peer) => {
                                    let _ = inner_for_task.send_to(
                                        &peer,
                                        MeshWireMessage::PtyOutput { session_id, data_base64 },
                                    );
                                }
                            }
                        }
                        PtyEvent::Exit { session_id, exit_code, owner } => {
                            inner_for_task.pty.close(&session_id);
                            match owner {
                                None => {
                                    inner_for_task.emit(MeshRuntimeEvent::PtyExit {
                                        session_id,
                                        exit_code,
                                    });
                                }
                                Some(peer) => {
                                    let _ = inner_for_task.send_to(
                                        &peer,
                                        MeshWireMessage::PtyClose { session_id, exit_code },
                                    );
                                }
                            }
                            inner_for_task.emit_state();
                        }
                    }
                }
            }
        }
    });
    push_handle(&inner, handle);
}

fn spawn_telemetry_loop(inner: Arc<RuntimeInner>) {
    let mut shutdown = inner.shutdown_tx.subscribe();
    let inner_for_task = inner.clone();
    let handle = tokio::spawn(async move {
        let mut collector = TelemetryCollector::new();
        let mut platform = PlatformAuditState::default();
        let mut interval = tokio::time::interval(StdDuration::from_secs(2));
        let mut tick: u64 = 0;
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() { break; }
                }
                _ = interval.tick() => {
                    let lightweight = inner_for_task.lightweight_mode.load(Ordering::Relaxed);
                    // In lightweight background mode, sample telemetry every 30s without GPU subshells.
                    if lightweight && tick % 15 != 0 {
                        tick = tick.wrapping_add(1);
                        continue;
                    }
                    if !lightweight && tick % 5 == 0 {
                        platform = audit::detect_platform_state().await;
                    }
                    tick = tick.wrapping_add(1);
                    let telemetry = collector.collect_with_options(
                        &inner_for_task.node_id,
                        platform,
                        !lightweight,
                    );
                    let ssh_now = platform.sshd_running.unwrap_or(false);
                    let ssh_prev = inner_for_task.local_ssh.swap(ssh_now, Ordering::Relaxed);
                    inner_for_task
                        .telemetry
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .insert(inner_for_task.node_id.clone(), telemetry.clone());
                    inner_for_task.emit(MeshRuntimeEvent::Telemetry(telemetry.clone()));
                    inner_for_task.broadcast(MeshWireMessage::Telemetry { telemetry });
                    if ssh_now != ssh_prev {
                        inner_for_task.emit_state();
                    }
                }
            }
        }
    });
    push_handle(&inner, handle);
}

fn spawn_heartbeat_loop(inner: Arc<RuntimeInner>) {
    let mut shutdown = inner.shutdown_tx.subscribe();
    let inner_for_task = inner.clone();
    let handle = tokio::spawn(async move {
        let mut interval = tokio::time::interval(StdDuration::from_secs(2));
        let mut tick: u64 = 0;
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() { break; }
                }
                _ = interval.tick() => {
                    let lightweight = inner_for_task.lightweight_mode.load(Ordering::Relaxed);
                    let run_now = !lightweight || tick % 3 == 0;
                    tick = tick.wrapping_add(1);
                    if !run_now {
                        continue;
                    }
                    let peers: Vec<NodeId> = {
                        let peers = inner_for_task
                            .peers
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner());
                        peers
                            .values()
                            .filter(|peer| peer.tx.is_some())
                            .map(|peer| peer.info.node_id.clone())
                            .collect()
                    };
                    for peer in peers {
                        let _ = inner_for_task.send_priority_to(
                            &peer,
                            MeshWireMessage::Heartbeat {
                                node_id: inner_for_task.node_id.clone(),
                                sent_at_ms: now_ms(),
                                ack_at_ms: None,
                            },
                        );
                    }
                }
            }
        }
    });
    push_handle(&inner, handle);
}

fn spawn_audit_watcher(inner: Arc<RuntimeInner>) {
    let store = inner.audit.clone();
    let node_id = inner.node_id.clone();
    let node_name = inner.node_name.clone();
    let lightweight = inner.lightweight_mode.clone();
    let shutdown = inner.shutdown_tx.subscribe();
    let inner_for_callback = inner.clone();
    let handle = audit::spawn_watcher(
        store,
        node_id,
        node_name,
        lightweight,
        shutdown,
        move |event| {
            inner_for_callback.emit(MeshRuntimeEvent::Audit(event.clone()));
            inner_for_callback.broadcast(MeshWireMessage::AuditPush { event });
        },
    );
    push_handle(&inner, handle);
}

fn spawn_discovery_loop(
    inner: Arc<RuntimeInner>,
    mut receiver: mpsc::UnboundedReceiver<DiscoveryEvent>,
) {
    let mut shutdown = inner.shutdown_tx.subscribe();
    let inner_for_task = inner.clone();
    let handle = tokio::spawn(async move {
        let mut last_dial: HashMap<NodeId, tokio::time::Instant> = HashMap::new();
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() { break; }
                }
                event = receiver.recv() => {
                    let Some(event) = event else { break; };
                    match event {
                        DiscoveryEvent::Found(peer) => {
                            let trusted_match = inner_for_task.config.trusted_peer(&peer.node_id);
                            let mut discovered = inner_for_task
                                .discovered
                                .lock()
                                .unwrap_or_else(|poison| poison.into_inner());
                            let disc_changed = if let Some(existing) = discovered
                                .iter_mut()
                                .find(|existing| existing.node_id == peer.node_id)
                            {
                                if existing == &peer {
                                    false
                                } else {
                                    *existing = peer.clone();
                                    true
                                }
                            } else {
                                discovered.push(peer.clone());
                                true
                            };
                            drop(discovered);

                            if disc_changed {
                                tracing::info!(peer = %peer.node_id, name = %peer.name, addr = %peer.addr, "discovered peer");
                            }

                            let mut trusted_changed = false;
                            if let Some(mut tp) = trusted_match {
                                let changed = tp.addr != peer.addr
                                    || tp.control_port != peer.control_port
                                    || tp.input_port != peer.input_port;
                                if changed {
                                    trusted_changed = true;
                                    tp.addr = peer.addr.clone();
                                    tp.control_port = peer.control_port;
                                    tp.input_port = peer.input_port;
                                    let _ = inner_for_task.config.upsert_peer(tp.clone());
                                    if let Some(entry) = inner_for_task
                                        .peers
                                        .lock()
                                        .unwrap_or_else(|poison| poison.into_inner())
                                        .get_mut(&peer.node_id)
                                    {
                                        entry.addr = peer.addr.clone();
                                        entry.info.addr = peer.addr.clone();
                                        entry.info.control_port = peer.control_port;
                                        entry.info.input_port = peer.input_port;
                                    }
                                }
                                if !inner_for_task.peer_online(&peer.node_id)
                                    && !inner_for_task.is_isolated(&peer.node_id)
                                {
                                    let now = tokio::time::Instant::now();
                                    let due = last_dial
                                        .get(&peer.node_id)
                                        .map(|prev| now.duration_since(*prev) >= StdDuration::from_secs(12))
                                        .unwrap_or(true);
                                    if trusted_changed || due {
                                        last_dial.insert(peer.node_id.clone(), now);
                                        let inner_dial = inner_for_task.clone();
                                        tokio::spawn(async move {
                                            dial_trusted_peer(inner_dial, tp).await;
                                        });
                                    }
                                }
                            }
                            if disc_changed || trusted_changed {
                                inner_for_task.emit_state();
                            }
                        }
                        DiscoveryEvent::Lost(node_id) => {
                            let lost_changed = {
                                let mut discovered = inner_for_task
                                    .discovered
                                    .lock()
                                    .unwrap_or_else(|poison| poison.into_inner());
                                let before = discovered.len();
                                discovered.retain(|peer| peer.node_id != node_id);
                                discovered.len() != before
                            };
                            if lost_changed {
                                inner_for_task.emit_state();
                            }
                        }
                    }
                }
            }
        }
    });
    push_handle(&inner, handle);
}

async fn handle_wire(
    inner: Arc<RuntimeInner>,
    source: Option<&str>,
    conn_id: &str,
    message: MeshWireMessage,
) {
    match message {
        MeshWireMessage::Heartbeat {
            node_id,
            sent_at_ms,
            ack_at_ms,
        } => {
            if ack_at_ms.is_none() {
                let _ = inner.send_priority_to(
                    &node_id,
                    MeshWireMessage::Heartbeat {
                        node_id: inner.node_id.clone(),
                        sent_at_ms,
                        ack_at_ms: Some(now_ms()),
                    },
                );
            } else {
                let rtt = now_ms().saturating_sub(sent_at_ms) as f32;
                inner.update_rtt(&node_id, rtt);
            }
        }
        MeshWireMessage::Telemetry { telemetry } => {
            let mut ssh_changed = false;
            if let Some(peer) = source {
                let mut peers = inner
                    .peers
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                if let Some(entry) = peers.get_mut(peer) {
                    let next_ssh = telemetry.sshd_running.unwrap_or(false);
                    if entry.info.ssh_enabled != next_ssh {
                        entry.info.ssh_enabled = next_ssh;
                        ssh_changed = true;
                    }
                }
            }
            inner
                .telemetry
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(telemetry.node_id.clone(), telemetry.clone());
            inner.emit(MeshRuntimeEvent::Telemetry(telemetry));
            if ssh_changed {
                inner.emit_state();
            }
        }
        MeshWireMessage::Input { datagram } => {
            let origin = source.unwrap_or(datagram.source_node.as_str());
            if datagram.target_node == inner.node_id
                && !inner.is_isolated(origin)
                && inner.kvm_enabled.load(Ordering::Relaxed)
            {
                inner.emit(MeshRuntimeEvent::RemoteInput(datagram));
            }
        }
        MeshWireMessage::NodeInfoUpdate { node } => {
            if source == Some(node.node_id.as_str()) {
                let mut updated_info = None;
                {
                    let mut peers = inner
                        .peers
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    if let Some(entry) = peers.get_mut(&node.node_id) {
                        entry.info.name = node.name;
                        entry.info.role = node.role;
                        if !node.displays.is_empty() {
                            entry.info.displays = node.displays;
                        }
                        entry.info.is_elevated = node.is_elevated;
                        entry.info.has_accessibility = node.has_accessibility;
                        entry.info.supports_mac_raw_events = node.supports_mac_raw_events;
                        updated_info = Some(entry.info.clone());
                    }
                }
                if let Some(info) = updated_info {
                    let _ = inner.config.update_peer_metadata(&info, None);
                    inner.emit_state();
                }
            }
        }
        MeshWireMessage::TopologySync { topology } => {
            let current = inner.config.topology();
            let should_apply = if topology == current {
                false
            } else if current.placements.is_empty() {
                !topology.placements.is_empty()
            } else if topology.updated_at_ms > 0 && current.updated_at_ms > 0 {
                topology.updated_at_ms > current.updated_at_ms
            } else if topology.updated_at_ms > 0 && current.updated_at_ms == 0 {
                true
            } else if topology.updated_at_ms == 0 && current.updated_at_ms > 0 {
                false
            } else {
                true
            };
            if should_apply {
                if let Err(error) = inner.config.set_topology(topology) {
                    tracing::warn!("failed to persist synced topology: {error}");
                }
                inner.emit_state();
            }
        }
        MeshWireMessage::ClipboardPush { item } => {
            let origin = source.unwrap_or(&item.origin_node);
            if inner.is_isolated(origin) {
                return;
            }
            if inner.local_clipboard_mode() != ClipboardSyncMode::Bidirectional {
                return;
            }
            if inner.clipboard_mode_for(origin) == ClipboardSyncMode::Paused {
                return;
            }
            if inner.clipboard.apply_remote(item.clone()) {
                inner.emit(MeshRuntimeEvent::Clipboard(item));
            }
        }
        MeshWireMessage::FileOffer {
            transfer_id,
            filename,
            size_bytes,
            sha256,
            source_node,
            target_nodes,
        } => {
            if let Some(peer) = source {
                if inner.is_isolated(peer) {
                    return;
                }
            }
            if !target_nodes.is_empty() && !target_nodes.iter().any(|node| node == &inner.node_id) {
                return;
            }
            let record = inner.transfers.begin_offer(
                &transfer_id,
                &filename,
                size_bytes,
                &sha256,
                &source_node,
                &target_nodes,
            );
            inner.emit(MeshRuntimeEvent::Transfer(record));
            inner.emit_state();
        }
        MeshWireMessage::FileChunk {
            transfer_id,
            offset,
            data_base64,
            eof,
        } => {
            let Some(peer) = source else {
                return;
            };
            if inner.is_isolated(peer) {
                return;
            }
            let outcome = inner
                .transfers
                .receive_chunk(&transfer_id, offset, &data_base64, eof);
            if let Some(record) = outcome.record.clone() {
                inner.emit(MeshRuntimeEvent::Transfer(record));
            }
            // Acknowledge once the stream is complete (or immediately on a
            // protocol/verification failure).  Intermediate chunk acks would
            // make the sender finish before the final chunk arrives.
            if eof || !outcome.accepted {
                let _ = inner.send_to(
                    peer,
                    MeshWireMessage::FileAck {
                        transfer_id: outcome.transfer_id,
                        node_id: inner.node_id.clone(),
                        accepted: outcome.accepted,
                        received_bytes: outcome.received_bytes,
                        saved_path: outcome.saved_path,
                        error: outcome.error,
                    },
                );
                inner.emit_state();
            }
        }
        MeshWireMessage::FileAck {
            transfer_id,
            node_id,
            accepted,
            received_bytes,
            saved_path,
            error,
        } => {
            let sender = inner
                .pending_acks
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&transfer_id);
            if let Some(sender) = sender {
                let _ = sender.send(MeshWireMessage::FileAck {
                    transfer_id,
                    node_id,
                    accepted,
                    received_bytes,
                    saved_path,
                    error,
                });
            }
        }
        MeshWireMessage::PtyOpen {
            session_id,
            title,
            cols,
            rows,
        } => {
            let owner = source.map(ToString::to_string);
            if let Err(error) =
                inner
                    .pty
                    .spawn_local(&session_id, Some(title), cols, rows, owner.clone())
            {
                tracing::warn!("remote PTY open failed: {error}");
                if let Some(peer) = owner {
                    let _ = inner.send_to(
                        &peer,
                        MeshWireMessage::PtyClose {
                            session_id,
                            exit_code: None,
                        },
                    );
                }
            }
            inner.emit_state();
        }
        MeshWireMessage::PtyInput {
            session_id,
            data_base64,
        } => {
            if let Ok(data) = pty::decode_input(&data_base64) {
                if let Err(error) = inner.pty.write_local(&session_id, &data) {
                    tracing::debug!("remote PTY input failed: {error}");
                }
            }
        }
        MeshWireMessage::PtyResize {
            session_id,
            cols,
            rows,
        } => {
            if let Err(error) = inner.pty.resize_local(&session_id, cols, rows) {
                tracing::debug!("remote PTY resize failed: {error}");
            }
        }
        MeshWireMessage::PtyOutput {
            session_id,
            data_base64,
        } => {
            inner.emit(MeshRuntimeEvent::PtyOutput {
                session_id,
                data_base64,
            });
        }
        MeshWireMessage::PtyClose {
            session_id,
            exit_code,
        } => {
            let closed = if let Some(peer) = source {
                let a = inner.pty.close_owned_by(&session_id, peer);
                let b = inner.pty.close_remote_session(&session_id, peer);
                a || b
            } else {
                false
            };
            if closed {
                inner.emit(MeshRuntimeEvent::PtyExit {
                    session_id,
                    exit_code,
                });
                inner.emit_state();
            }
        }
        MeshWireMessage::AuditPush { event } => {
            inner.audit.add(event.clone());
            inner.emit(MeshRuntimeEvent::Audit(event));
        }
        MeshWireMessage::NodeControl { action } => {
            let Some(peer) = source else {
                return;
            };
            match action {
                NodeControlAction::SetIsolated { isolated } => {
                    let _ = inner.set_isolated_node(peer, isolated);
                }
                NodeControlAction::ToggleSshd { enable } => {
                    match audit::toggle_local_sshd(enable).await {
                        Ok(()) => {
                            inner.local_ssh.store(enable, Ordering::Relaxed);
                            let event = audit::make_event(
                                inner.node_id.clone(),
                                inner.node_name.clone(),
                                AuditSource::OpenSsh,
                                AuditSeverity::Info,
                                peer.to_string(),
                                format!(
                                    "sshd {} via mesh control",
                                    if enable { "enabled" } else { "disabled" }
                                ),
                                None,
                                None,
                                None,
                            );
                            inner.audit.add(event.clone());
                            inner.emit(MeshRuntimeEvent::Audit(event.clone()));
                            inner.broadcast(MeshWireMessage::AuditPush { event });
                        }
                        Err(error) => {
                            tracing::warn!("remote sshd toggle failed: {error}");
                        }
                    }
                }
                NodeControlAction::SetClipboardMode { mode } => {
                    let _ = inner.config.set_clipboard_mode(peer, mode);
                    inner.emit_state();
                }
                NodeControlAction::PanicRelease => {
                    inner.panic_release_local();
                }
            }
        }
        MeshWireMessage::TaskCommand { request_id, action } => {
            let Some(peer) = source else {
                return;
            };
            let (statuses, error) = inner.handle_task_action(action).await;
            let _ = inner.send_to(
                peer,
                MeshWireMessage::TaskResult {
                    request_id,
                    statuses,
                    error,
                },
            );
        }
        MeshWireMessage::TaskResult {
            request_id,
            statuses,
            error,
        } => {
            let sender = inner
                .pending_tasks
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&request_id);
            if let Some(sender) = sender {
                let _ = sender.send(TaskReply { statuses, error });
            }
        }
        MeshWireMessage::Hello { .. }
        | MeshWireMessage::PairRequest { .. }
        | MeshWireMessage::PairAccept { .. } => {
            tracing::debug!("ignoring handshake message on established connection {conn_id}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn runtime_starts_headless_and_shuts_down() {
        let dir = std::env::temp_dir().join(format!("meshdesk-runtime-{}", Uuid::new_v4()));
        let runtime = MeshRuntime::start(MeshStartOptions {
            node_name: Some("headless-test".into()),
            data_dir: Some(dir.clone()),
            control_port: Some(0),
            input_port: Some(0),
            bind_addr: Some("127.0.0.1".into()),
            disable_clipboard: true,
            disable_mdns: true,
            ..Default::default()
        })
        .await
        .expect("start runtime");
        assert!(runtime.control_port() > 0);
        assert!(runtime.input_port() > 0);
        let snapshot = runtime.state_snapshot();
        assert_eq!(snapshot.local_node_id, runtime.local_node_id());
        assert_eq!(snapshot.nodes.len(), 1);
        assert!(snapshot.active_pairing.is_none());
        let pairing = runtime.start_pairing();
        assert_eq!(pairing.code.len(), 6);
        assert!(runtime.state_snapshot().active_pairing.is_some());
        runtime.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn frame_length_roundtrip() {
        // Pure serialization sanity check for the JSON framing format.
        let message = MeshWireMessage::Heartbeat {
            node_id: "n".into(),
            sent_at_ms: 1,
            ack_at_ms: Some(2),
        };
        let payload = serde_json::to_vec(&message).expect("serialize");
        let decoded: MeshWireMessage = serde_json::from_slice(&payload).expect("deserialize");
        assert_eq!(decoded, message);
        assert!(payload.len() < MAX_FRAME_BYTES);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn trusted_peer_auto_reconnects_after_drop() {
        let dir_a = std::env::temp_dir().join(format!("meshdesk-reconn-a-{}", Uuid::new_v4()));
        let dir_b = std::env::temp_dir().join(format!("meshdesk-reconn-b-{}", Uuid::new_v4()));

        let a = MeshRuntime::start(MeshStartOptions {
            node_name: Some("reconn-a".into()),
            data_dir: Some(dir_a.clone()),
            control_port: Some(0),
            input_port: Some(0),
            bind_addr: Some("127.0.0.1".into()),
            advertise_addr: Some("127.0.0.1".into()),
            disable_clipboard: true,
            disable_mdns: true,
            ..Default::default()
        })
        .await
        .expect("start a");

        let b = MeshRuntime::start(MeshStartOptions {
            node_name: Some("reconn-b".into()),
            data_dir: Some(dir_b.clone()),
            control_port: Some(0),
            input_port: Some(0),
            bind_addr: Some("127.0.0.1".into()),
            advertise_addr: Some("127.0.0.1".into()),
            disable_clipboard: true,
            disable_mdns: true,
            ..Default::default()
        })
        .await
        .expect("start b");

        let pairing = b.start_pairing();
        a.join_peer("127.0.0.1".into(), b.control_port(), pairing.code)
            .await
            .expect("pair");
        let b_id = b.local_node_id();
        let b_port = b.control_port();

        // Shut down B, wait for A to mark B offline, then restart B on its same dir & port.
        b.shutdown();
        let deadline = tokio::time::Instant::now() + StdDuration::from_secs(4);
        while tokio::time::Instant::now() < deadline {
            let online = a
                .state_snapshot()
                .nodes
                .iter()
                .find(|n| n.node_id == b_id)
                .map(|n| n.status == PeerStatus::Online)
                .unwrap_or(false);
            if !online {
                break;
            }
            tokio::time::sleep(StdDuration::from_millis(80)).await;
        }

        let b2 = MeshRuntime::start(MeshStartOptions {
            node_name: Some("reconn-b".into()),
            data_dir: Some(dir_b.clone()),
            control_port: Some(b_port),
            input_port: Some(0),
            bind_addr: Some("127.0.0.1".into()),
            advertise_addr: Some("127.0.0.1".into()),
            disable_clipboard: true,
            disable_mdns: true,
            ..Default::default()
        })
        .await
        .expect("restart b");

        // Trigger/wait for reconnect loop to restore online status without re-pairing.
        let mut reconnected = false;
        let deadline = tokio::time::Instant::now() + StdDuration::from_secs(10);
        while tokio::time::Instant::now() < deadline {
            if a.state_snapshot()
                .nodes
                .iter()
                .find(|n| n.node_id == b_id)
                .map(|n| n.status == PeerStatus::Online)
                .unwrap_or(false)
            {
                reconnected = true;
                break;
            }
            tokio::time::sleep(StdDuration::from_millis(120)).await;
        }
        assert!(reconnected, "A did not auto-reconnect to restarted trusted peer B");

        a.shutdown();
        b2.shutdown();
        let _ = std::fs::remove_dir_all(dir_a);
        let _ = std::fs::remove_dir_all(dir_b);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tcp_priority_input_and_node_info_sync_and_offline_focus_reset() {
        let dir_a = std::env::temp_dir().join(format!("meshdesk-kvm-tcp-a-{}", Uuid::new_v4()));
        let dir_b = std::env::temp_dir().join(format!("meshdesk-kvm-tcp-b-{}", Uuid::new_v4()));

        let a = MeshRuntime::start(MeshStartOptions {
            node_name: Some("tcp-a".into()),
            data_dir: Some(dir_a.clone()),
            control_port: Some(0),
            input_port: Some(0),
            bind_addr: Some("127.0.0.1".into()),
            advertise_addr: Some("127.0.0.1".into()),
            disable_clipboard: true,
            disable_mdns: true,
            ..Default::default()
        })
        .await
        .expect("start a");
        let b = MeshRuntime::start(MeshStartOptions {
            node_name: Some("tcp-b".into()),
            data_dir: Some(dir_b.clone()),
            control_port: Some(0),
            input_port: Some(0),
            bind_addr: Some("127.0.0.1".into()),
            advertise_addr: Some("127.0.0.1".into()),
            disable_clipboard: true,
            disable_mdns: true,
            ..Default::default()
        })
        .await
        .expect("start b");

        let pairing = b.start_pairing();
        a.join_peer("127.0.0.1".into(), b.control_port(), pairing.code)
            .await
            .expect("pair");
        let b_id = b.local_node_id();
        let a_id = a.local_node_id();

        // Update B as a Desktop with custom display and verify A receives NodeInfoUpdate.
        let mut a_events = a.subscribe();
        b.set_local_role(NodeRole::Desktop);
        b.update_local_displays(
            vec![DisplayRect {
                id: "b-disp".into(),
                x: 0,
                y: 0,
                width: 2560,
                height: 1440,
                scale: 1.0,
                primary: true,
            }],
            true,
            true,
        );
        let deadline = tokio::time::Instant::now() + StdDuration::from_secs(3);
        let mut synced = false;
        while tokio::time::Instant::now() < deadline {
            if let Some(peer_b) = a.state_snapshot().nodes.into_iter().find(|n| n.node_id == b_id) {
                if peer_b.role == NodeRole::Desktop
                    && peer_b.displays.len() == 1
                    && peer_b.is_elevated
                {
                    synced = true;
                    break;
                }
            }
            tokio::time::sleep(StdDuration::from_millis(40)).await;
        }
        assert!(synced, "NodeInfoUpdate must propagate role & displays to peers");

        // KVM input events flow over the pinned TLS stream without relying on UDP.
        let mut b_events = b.subscribe();
        a.send_input_datagram(
            &b_id,
            InputEvent::EnterEdge {
                edge: EdgeSide::Left,
                norm_pos: 0.5,
            },
        )
        .await
        .expect("send EnterEdge");
        a.send_input_datagram(&b_id, InputEvent::MouseMoveRel { dx: 24, dy: -12 })
            .await
            .expect("send MouseMoveRel");
        a.send_input_datagram(
            &b_id,
            InputEvent::Key {
                key: LogicalKey::H,
                down: true,
                mods: ModifierMask::EMPTY,
            },
        )
        .await
        .expect("send Key");

        let mut received = Vec::new();
        let input_deadline = tokio::time::Instant::now() + StdDuration::from_secs(3);
        while received.len() < 3 && tokio::time::Instant::now() < input_deadline {
            match tokio::time::timeout(StdDuration::from_millis(250), b_events.recv()).await {
                Ok(Ok(MeshRuntimeEvent::RemoteInput(d))) => received.push(d.event),
                Ok(Ok(_)) | Ok(Err(broadcast::error::RecvError::Lagged(_))) => {}
                _ => break,
            }
        }
        assert_eq!(received.len(), 3, "expected 3 KVM events over TLS TCP");
        assert!(matches!(received[0], InputEvent::EnterEdge { .. }));
        assert_eq!(received[1], InputEvent::MouseMoveRel { dx: 24, dy: -12 });

        // Focusing B works while B is online; disconnecting B resets A's focus to A.
        a.focus_node(&b_id).expect("focus online peer B");
        assert_eq!(a.state_snapshot().focused_node_id, b_id);
        b.shutdown();

        let mut focus_reset = false;
        let reset_deadline = tokio::time::Instant::now() + StdDuration::from_secs(4);
        while tokio::time::Instant::now() < reset_deadline {
            if a.state_snapshot().focused_node_id == a_id {
                focus_reset = true;
                break;
            }
            match tokio::time::timeout(StdDuration::from_millis(100), a_events.recv()).await {
                Ok(Ok(MeshRuntimeEvent::Focus {
                    focused_node_id, ..
                })) if focused_node_id == a_id => {
                    focus_reset = true;
                    break;
                }
                _ => {}
            }
        }
        assert!(focus_reset, "offline peer must reset runtime focus to local");

        a.shutdown();
        let _ = std::fs::remove_dir_all(dir_a);
        let _ = std::fs::remove_dir_all(dir_b);
    }

    #[test]
    fn duplicate_discovery_event_does_not_mark_changed() {
        let mut list: Vec<DiscoveredPeer> = Vec::new();
        let peer = DiscoveredPeer {
            node_id: "p1".into(),
            name: "WinPC".into(),
            os: OsKind::Windows,
            role: NodeRole::Desktop,
            addr: "192.168.31.101".into(),
            control_port: DEFAULT_CONTROL_PORT,
            input_port: DEFAULT_INPUT_PORT,
            fingerprint: "fp".into(),
        };
        let insert = |items: &mut Vec<DiscoveredPeer>, p: &DiscoveredPeer| -> bool {
            if let Some(ex) = items.iter_mut().find(|e| e.node_id == p.node_id) {
                if ex == p {
                    false
                } else {
                    *ex = p.clone();
                    true
                }
            } else {
                items.push(p.clone());
                true
            }
        };
        assert!(insert(&mut list, &peer));
        assert!(!insert(&mut list, &peer));
        let mut changed_peer = peer.clone();
        changed_peer.addr = "192.168.31.102".into();
        assert!(insert(&mut list, &changed_peer));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reconnect_succeeds_with_saved_topology_in_lightweight_mode() {
        let dir_a = std::env::temp_dir().join(format!("meshdesk-reconn-topo-a-{}", Uuid::new_v4()));
        let dir_b = std::env::temp_dir().join(format!("meshdesk-reconn-topo-b-{}", Uuid::new_v4()));

        let opts = |name: &str, dir: &std::path::Path, ctrl_port: u16| MeshStartOptions {
            node_name: Some(name.into()),
            data_dir: Some(dir.to_path_buf()),
            control_port: Some(ctrl_port),
            input_port: Some(0),
            bind_addr: Some("127.0.0.1".into()),
            advertise_addr: Some("127.0.0.1".into()),
            disable_clipboard: true,
            disable_mdns: true,
            ..Default::default()
        };

        let a = MeshRuntime::start(opts("node-a", &dir_a, 0)).await.expect("start a");
        let b = MeshRuntime::start(opts("node-b", &dir_b, 0)).await.expect("start b");
        let a_id = a.local_node_id();
        let b_id = b.local_node_id();
        let b_port = b.control_port();

        // Save non-empty topology BEFORE pairing (regression test: PairAccept must precede TopologySync).
        a.update_topology(TopologyConfig {
            placements: vec![NodePlacement {
                node_id: a_id.clone(),
                x: 0,
                y: 0,
            }],
            edge_hysteresis_px: 12,
            hotkey_slots: BTreeMap::new(),
            updated_at_ms: 0,
        })
        .expect("save topo a");
        b.update_topology(TopologyConfig {
            placements: vec![NodePlacement {
                node_id: b_id.clone(),
                x: 1920,
                y: 0,
            }],
            edge_hysteresis_px: 12,
            hotkey_slots: BTreeMap::new(),
            updated_at_ms: 0,
        })
        .expect("save topo b");

        let pairing = b.start_pairing();
        a.join_peer("127.0.0.1".into(), b_port, pairing.code)
            .await
            .expect("pairing must succeed even when host has saved topology");

        // Enable lightweight mode on A, shut down B, and restart B on same port.
        // Reconnect must succeed even when both sides have saved topologies (Hello must precede TopologySync).
        a.set_lightweight_mode(true);
        b.shutdown();
        tokio::time::sleep(StdDuration::from_millis(200)).await;

        let b2 = MeshRuntime::start(opts("node-b", &dir_b, b_port))
            .await
            .expect("restart b");
        b2.set_lightweight_mode(true);

        let deadline = tokio::time::Instant::now() + StdDuration::from_secs(12);
        let mut reconnected = false;
        while tokio::time::Instant::now() < deadline {
            let a_sees_b = a
                .state_snapshot()
                .nodes
                .iter()
                .any(|n| n.node_id == b_id && n.status == PeerStatus::Online);
            let b_sees_a = b2
                .state_snapshot()
                .nodes
                .iter()
                .any(|n| n.node_id == a_id && n.status == PeerStatus::Online);
            if a_sees_b && b_sees_a {
                reconnected = true;
                break;
            }
            tokio::time::sleep(StdDuration::from_millis(120)).await;
        }
        assert!(
            reconnected,
            "peers with saved topologies must auto-reconnect in lightweight mode"
        );

        a.shutdown();
        b2.shutdown();
        let _ = std::fs::remove_dir_all(dir_a);
        let _ = std::fs::remove_dir_all(dir_b);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn mtls_rejects_spoofed_hello_fingerprint_and_pairing_is_single_use_rate_limited() {
        let dir_host = std::env::temp_dir().join(format!("meshdesk-sec-host-{}", Uuid::new_v4()));
        let dir_good = std::env::temp_dir().join(format!("meshdesk-sec-good-{}", Uuid::new_v4()));
        let dir_evil = std::env::temp_dir().join(format!("meshdesk-sec-evil-{}", Uuid::new_v4()));

        let opts = |name: &str, dir: &std::path::Path| MeshStartOptions {
            node_name: Some(name.into()),
            data_dir: Some(dir.to_path_buf()),
            control_port: Some(0),
            input_port: Some(0),
            bind_addr: Some("127.0.0.1".into()),
            advertise_addr: Some("127.0.0.1".into()),
            disable_clipboard: true,
            disable_mdns: true,
            ..Default::default()
        };

        let host = MeshRuntime::start(opts("host", &dir_host)).await.expect("host");
        let good = MeshRuntime::start(opts("good", &dir_good)).await.expect("good");
        let evil = MeshRuntime::start(opts("evil", &dir_evil)).await.expect("evil");
        let host_port = host.control_port();

        // 1. Pairing code locks out after 5 wrong attempts.
        let p1 = host.start_pairing();
        let wrong = if p1.code == "000000" { "111111" } else { "000000" };
        for _ in 0..5 {
            assert!(
                evil.join_peer("127.0.0.1".into(), host_port, wrong.into())
                    .await
                    .is_err()
            );
        }
        // Even the real code is now invalidated!
        assert!(
            good.join_peer("127.0.0.1".into(), host_port, p1.code.clone())
                .await
                .is_err(),
            "pairing code must be invalidated after 5 failed attempts"
        );

        // 2. Fresh code works once and is immediately consumed (cannot be reused by evil).
        let p2 = host.start_pairing();
        good.join_peer("127.0.0.1".into(), host_port, p2.code.clone())
            .await
            .expect("good peer pairs");
        assert!(
            evil.join_peer("127.0.0.1".into(), host_port, p2.code.clone())
                .await
                .is_err(),
            "pairing code must be single-use"
        );

        // 3. Attacker presenting its own mTLS cert cannot spoof good's node_id + fingerprint in Hello.
        let good_id = good.local_node_id();
        let good_fp = good.inner.identity.fingerprint.clone();
        let evil_tls_cfg = evil
            .inner
            .identity
            .client_config(vec![host.inner.identity.fingerprint.clone()], false)
            .expect("evil client cfg");
        let tcp = TcpStream::connect(("127.0.0.1", host_port)).await.expect("tcp");
        let tls = TlsConnector::from(evil_tls_cfg)
            .connect(ServerName::try_from("127.0.0.1".to_string()).unwrap(), tcp)
            .await
            .expect("evil mTLS connect");
        let (mut reader, mut writer) = tokio::io::split(tls);
        let spoofed_hello = MeshWireMessage::Hello {
            protocol_version: PROTOCOL_VERSION,
            node: NodeInfo {
                node_id: good_id,
                name: "spoofed".into(),
                os: OsKind::MacOs,
                role: NodeRole::Desktop,
                addr: "127.0.0.1".into(),
                control_port: 29710,
                input_port: 29711,
                displays: Vec::new(),
                status: PeerStatus::Online,
                rtt_ms: None,
                clipboard_mode: ClipboardSyncMode::Bidirectional,
                scroll_invert: false,
                ssh_enabled: false,
                is_local: false,
                is_elevated: false,
                has_accessibility: false,
                supports_mac_raw_events: false,
            },
            cert_fingerprint: good_fp,
        };
        write_frame(&mut writer, &spoofed_hello).await.expect("write");
        let reply = tokio::time::timeout(StdDuration::from_secs(2), read_frame(&mut reader)).await;
        assert!(
            matches!(reply, Ok(Ok(None)) | Ok(Err(_))),
            "host must reject spoofed Hello fingerprint over mTLS, got {reply:?}"
        );

        host.shutdown();
        good.shutdown();
        evil.shutdown();
        let _ = std::fs::remove_dir_all(dir_host);
        let _ = std::fs::remove_dir_all(dir_good);
        let _ = std::fs::remove_dir_all(dir_evil);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn clipboard_local_send_only_and_paused_modes_are_enforced() {
        let dir_a = std::env::temp_dir().join(format!("meshdesk-clip-a-{}", Uuid::new_v4()));
        let dir_b = std::env::temp_dir().join(format!("meshdesk-clip-b-{}", Uuid::new_v4()));

        let opts = |name: &str, dir: &std::path::Path| MeshStartOptions {
            node_name: Some(name.into()),
            data_dir: Some(dir.to_path_buf()),
            control_port: Some(0),
            input_port: Some(0),
            bind_addr: Some("127.0.0.1".into()),
            advertise_addr: Some("127.0.0.1".into()),
            disable_clipboard: true,
            disable_mdns: true,
            ..Default::default()
        };

        let a = MeshRuntime::start(opts("a", &dir_a)).await.expect("a");
        let b = MeshRuntime::start(opts("b", &dir_b)).await.expect("b");
        let a_id = a.local_node_id();
        let pairing = b.start_pairing();
        a.join_peer("127.0.0.1".into(), b.control_port(), pairing.code)
            .await
            .expect("pair");

        // Set A to Paused -> A must NOT send to B, and must NOT accept from B.
        a.set_clipboard_mode(&a_id, ClipboardSyncMode::Paused).expect("pause a");
        tokio::time::sleep(StdDuration::from_millis(120)).await;
        let _ = a.push_clipboard_text("from-paused-a".into());
        let _ = b.push_clipboard_text("to-paused-a".into());
        tokio::time::sleep(StdDuration::from_millis(250)).await;
        assert!(
            !b.state_snapshot()
                .clipboard_history
                .iter()
                .any(|c| matches!(&c.content, ClipboardContent::Text { text } if text == "from-paused-a")),
            "paused node A must not broadcast local clipboard"
        );
        assert!(
            !a.state_snapshot()
                .clipboard_history
                .iter()
                .any(|c| matches!(&c.content, ClipboardContent::Text { text } if text == "to-paused-a")),
            "paused node A must not accept remote clipboard"
        );

        // Set A to SendOnly -> A sends to B, but still rejects incoming from B.
        a.set_clipboard_mode(&a_id, ClipboardSyncMode::SendOnly).expect("send-only a");
        tokio::time::sleep(StdDuration::from_millis(120)).await;
        let _ = a.push_clipboard_text("from-send-only-a".into());
        let _ = b.push_clipboard_text("to-send-only-a".into());
        tokio::time::sleep(StdDuration::from_millis(300)).await;
        assert!(
            b.state_snapshot()
                .clipboard_history
                .iter()
                .any(|c| matches!(&c.content, ClipboardContent::Text { text } if text == "from-send-only-a")),
            "send-only node A must still broadcast to bidirectional peer B"
        );
        assert!(
            !a.state_snapshot()
                .clipboard_history
                .iter()
                .any(|c| matches!(&c.content, ClipboardContent::Text { text } if text == "to-send-only-a")),
            "send-only node A must reject incoming remote clipboard from B"
        );

        a.shutdown();
        b.shutdown();
        let _ = std::fs::remove_dir_all(dir_a);
        let _ = std::fs::remove_dir_all(dir_b);
    }
}

#[cfg(test)]
mod runtime_udp_probe {
    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn runtime_receives_input_datagram() {
        let dir_a = std::env::temp_dir().join(format!("meshdesk-udp-a-{}", Uuid::new_v4()));
        let dir_b = std::env::temp_dir().join(format!("meshdesk-udp-b-{}", Uuid::new_v4()));
        let opts = |name: &str, dir: &std::path::Path| MeshStartOptions {
            node_name: Some(name.into()),
            data_dir: Some(dir.to_path_buf()),
            control_port: Some(0),
            input_port: Some(0),
            bind_addr: Some("127.0.0.1".into()),
            advertise_addr: Some("127.0.0.1".into()),
            disable_clipboard: true,
            disable_mdns: true,
            ..Default::default()
        };
        let runtime = MeshRuntime::start(opts("udp-host", &dir_a)).await.expect("start a");
        let peer = MeshRuntime::start(opts("udp-peer", &dir_b)).await.expect("start b");
        let mut events = runtime.subscribe();
        let sender = UdpSocket::bind("127.0.0.1:0").await.expect("sender");

        // 1. Unauthenticated UDP sender MUST be dropped.
        let unauth = InputDatagram {
            seq: 99,
            source_node: "untrusted-attacker".into(),
            target_node: runtime.local_node_id(),
            event: InputEvent::ReleaseAll,
        };
        sender
            .send_to(&encode_input_datagram(&unauth).unwrap(), ("127.0.0.1", runtime.input_port()))
            .await
            .expect("send unauth");
        let unauth_res = tokio::time::timeout(StdDuration::from_millis(300), async {
            loop {
                match events.recv().await {
                    Ok(MeshRuntimeEvent::RemoteInput(d)) if d.seq == 99 => return true,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => return false,
                }
            }
        })
        .await;
        assert!(unauth_res.is_err(), "unauthenticated UDP input datagram must be dropped");

        // 2. Pair peer over mTLS; authorized UDP datagram from peer's verified IP MUST succeed.
        let pairing = runtime.start_pairing();
        peer.join_peer("127.0.0.1".into(), runtime.control_port(), pairing.code)
            .await
            .expect("pair");
        let datagram = InputDatagram {
            seq: 1,
            source_node: peer.local_node_id(),
            target_node: runtime.local_node_id(),
            event: InputEvent::ReleaseAll,
        };
        sender
            .send_to(&encode_input_datagram(&datagram).unwrap(), ("127.0.0.1", runtime.input_port()))
            .await
            .expect("send auth");
        let mut got = false;
        let deadline = tokio::time::Instant::now() + StdDuration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(StdDuration::from_millis(250), events.recv()).await {
                Ok(Ok(MeshRuntimeEvent::RemoteInput(d))) if d.seq == 1 => {
                    got = true;
                    break;
                }
                Ok(Ok(_)) | Ok(Err(broadcast::error::RecvError::Lagged(_))) => {}
                _ => {}
            }
        }
        assert!(got, "runtime did not receive authorized UDP input");
        runtime.shutdown();
        peer.shutdown();
        let _ = std::fs::remove_dir_all(dir_a);
        let _ = std::fs::remove_dir_all(dir_b);
    }

    #[test]
    fn mouse_scroll_wire_is_backwards_compatible() {
        // Legacy v0.1.14 JSON without `pixel` field must decode as pixel=false.
        let legacy: InputEvent =
            serde_json::from_str(r#"{"type":"mouse_scroll","dx":0,"dy":-2}"#).unwrap();
        assert_eq!(
            legacy,
            InputEvent::MouseScroll {
                dx: 0,
                dy: -2,
                pixel: false,
            }
        );
        // Line scroll omits `pixel` on the wire so legacy nodes stay byte-identical.
        let line_json = serde_json::to_string(&legacy).unwrap();
        assert!(!line_json.contains("pixel"), "line scroll json: {line_json}");

        // Pixel scroll round-trips across both JSON and bincode UDP datagrams.
        let px = InputEvent::MouseScroll {
            dx: 7,
            dy: -15,
            pixel: true,
        };
        let px_json = serde_json::to_string(&px).unwrap();
        assert!(px_json.contains(r#""pixel":true"#));
        assert_eq!(serde_json::from_str::<InputEvent>(&px_json).unwrap(), px);

        let dg = InputDatagram {
            seq: 42,
            source_node: "a".into(),
            target_node: "b".into(),
            event: px.clone(),
        };
        let encoded = encode_input_datagram(&dg).unwrap();
        let decoded = decode_input_datagram(&encoded).unwrap();
        assert_eq!(decoded.event, px);
    }

    #[test]
    fn mac_raw_event_wire_and_capability_are_backwards_compatible() {
        let raw = InputEvent::MacRawEvent {
            event_type: 29,
            data_base64: "AQIDBA==".into(),
        };
        let json = serde_json::to_string(&raw).unwrap();
        assert!(json.contains(r#""type":"mac_raw_event""#));
        assert_eq!(serde_json::from_str::<InputEvent>(&json).unwrap(), raw);

        let dg = InputDatagram {
            seq: 77,
            source_node: "mac-a".into(),
            target_node: "mac-b".into(),
            event: raw.clone(),
        };
        let encoded = encode_input_datagram(&dg).unwrap();
        let decoded = decode_input_datagram(&encoded).unwrap();
        assert_eq!(decoded.event, raw);

        // Legacy NodeInfo JSON without `supports_mac_raw_events` defaults to false.
        let legacy_node: NodeInfo = serde_json::from_str(
            r#"{
                "node_id":"old-mac",
                "name":"Old Mac",
                "os":"mac_os",
                "role":"desktop",
                "addr":"10.0.0.5",
                "control_port":29710,
                "input_port":29711,
                "displays":[],
                "status":"online",
                "rtt_ms":null,
                "clipboard_mode":"bidirectional",
                "scroll_invert":false,
                "ssh_enabled":false,
                "is_local":false,
                "is_elevated":false,
                "has_accessibility":true
            }"#,
        )
        .unwrap();
        assert!(!legacy_node.supports_mac_raw_events);
        let reserialized = serde_json::to_string(&legacy_node).unwrap();
        assert!(!reserialized.contains("supports_mac_raw_events"));
    }
}
