//! Dual LAN discovery: mDNS (`_meshdesk._tcp.local.`) pinned to physical
//! IPv4 interfaces plus a lightweight UDP LAN broadcast beacon (`29712`).
//!
//! Filtering out virtual/TUN adapters (such as Clash/Mihomo `198.18.0.1` or
//! Docker/WSL `172.18.0.1`) prevents advertising unreachable fake-IP addresses
//! that cause TLS handshake timeouts, while the UDP beacon ensures peers can
//! still find each other when routers or TUN drivers interfere with multicast.

use if_addrs::IfAddr;
use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent, ServiceInfo};
use meshdesk_proto::{DiscoveredPeer, NodeRole, OsKind, MDNS_SERVICE_TYPE};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

pub const LAN_BEACON_PORT: u16 = 29712;
const BEACON_MAGIC: &str = "meshdesk-v1";
const BEACON_INTERVAL: Duration = Duration::from_secs(3);
const BEACON_STALE_TTL: Duration = Duration::from_secs(16);

/// Physical LAN IPv4 interface summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanInterface {
    pub name: String,
    pub ip: Ipv4Addr,
    pub netmask: Ipv4Addr,
    pub broadcast: Ipv4Addr,
}

/// Discovery updates delivered to the runtime.
#[derive(Debug, Clone)]
pub enum DiscoveryEvent {
    Found(DiscoveredPeer),
    Lost(String),
}

/// Handle to the mDNS and UDP broadcast discovery threads.
pub struct DiscoveryManager {
    daemon: Option<ServiceDaemon>,
    fullname: Option<String>,
    stop: Arc<AtomicBool>,
}

impl std::fmt::Debug for DiscoveryManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscoveryManager")
            .field("enabled", &self.daemon.is_some())
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LanBeacon {
    magic: String,
    node_id: String,
    name: String,
    os: OsKind,
    role: NodeRole,
    control_port: u16,
    input_port: u16,
    fingerprint: String,
}

pub fn os_label(os: OsKind) -> &'static str {
    match os {
        OsKind::MacOs => "macos",
        OsKind::Windows => "windows",
        OsKind::Linux => "linux",
    }
}

fn role_label(role: NodeRole) -> &'static str {
    match role {
        NodeRole::Desktop => "desktop",
        NodeRole::Headless => "headless",
    }
}

fn parse_os(value: &str) -> Option<OsKind> {
    match value {
        "macos" => Some(OsKind::MacOs),
        "windows" => Some(OsKind::Windows),
        "linux" => Some(OsKind::Linux),
        _ => None,
    }
}

fn parse_role(value: &str) -> Option<NodeRole> {
    match value {
        "desktop" => Some(NodeRole::Desktop),
        "headless" => Some(NodeRole::Headless),
        _ => None,
    }
}

/// Returns true when the adapter name clearly belongs to a virtual/TUN/container interface.
pub fn is_virtual_interface_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    const VIRTUAL_SUBSTRINGS: &[&str] = &[
        "utun",
        "awdl",
        "llw",
        "anpi",
        "bridge",
        "vmenet",
        "docker",
        "br-",
        "veth",
        "virbr",
        "vmnet",
        "vbox",
        "virtualbox",
        "vmware",
        "vethernet",
        "hyper-v",
        "wintun",
        "clash",
        "mihomo",
        "sing-box",
        "wireguard",
        "tailscale",
        "zerotier",
        "flclash",
        "nekobox",
        "npcap",
        "bluetooth",
        "local area connection*",
        "teredo",
        "isatap",
        "loopback",
        "feth",
        "pdp_ip",
    ];
    if VIRTUAL_SUBSTRINGS.iter().any(|needle| lower.contains(needle)) {
        return true;
    }
    const VIRTUAL_PREFIXES: &[&str] = &["tun", "tap", "gif", "stf", "lo", "wg", "zt", "wsl", "ap"];
    for prefix in VIRTUAL_PREFIXES {
        if lower == *prefix {
            return true;
        }
        if let Some(rest) = lower.strip_prefix(prefix) {
            if rest.chars().next().is_some_and(|ch| ch.is_ascii_digit() || ch == '-' || ch == '_') {
                return true;
            }
        }
    }
    false
}

/// Returns true when an IPv4 address must never be advertised as a reachable LAN host address.
pub fn is_disallowed_lan_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        // RFC 2544 benchmarking block — commonly hijacked by Clash / Surge / Mihomo Fake-IP TUN (198.18.0.0/15).
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
}

/// Heuristic score ranking candidate LAN IPv4 addresses (higher is better).
pub fn score_lan_ipv4(name: &str, ip: Ipv4Addr, prefer_same_subnet: Option<Ipv4Addr>) -> i32 {
    if is_disallowed_lan_ipv4(ip) {
        return i32::MIN;
    }
    let mut score = if is_virtual_interface_name(name) {
        -1000
    } else {
        1000
    };

    let lower = name.trim().to_ascii_lowercase();
    if lower == "en0" {
        score += 120;
    } else if lower == "en1" {
        score += 100;
    } else if lower.starts_with("en")
        || lower.starts_with("eth")
        || lower.starts_with("eno")
        || lower.starts_with("enp")
        || lower.starts_with("wlan")
        || lower.starts_with("wlp")
    {
        score += 90;
    } else if lower.contains("wi-fi")
        || lower.contains("wifi")
        || lower.contains("wlan")
        || lower.contains("ethernet")
        || lower.contains("以太网")
        || lower.contains("本地连接")
    {
        score += 100;
    }

    let o = ip.octets();
    if o[0] == 192 && o[1] == 168 {
        score += 60;
    } else if o[0] == 10 {
        score += 45;
    } else if o[0] == 172 && (16..=31).contains(&o[1]) {
        score += 20;
        // Virtual bridge gateways (Docker/WSL/Hyper-V) often end in `.1` (e.g. 172.18.0.1).
        if o[3] == 1 {
            score -= 40;
        }
    } else if o[0] == 100 && (64..=127).contains(&o[1]) {
        // CGNAT / Tailscale overlay — fallback only when no real LAN NIC is present.
        score -= 500;
    }

    if let Some(local) = prefer_same_subnet {
        let p = local.octets();
        if o[0..3] == p[0..3] {
            score += 500;
        } else if o[0..2] == p[0..2] {
            score += 120;
        }
    }

    score
}

/// Enumerate real physical LAN IPv4 interfaces sorted best-first.
pub fn list_lan_ipv4_interfaces() -> Vec<LanInterface> {
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut ranked: Vec<(i32, LanInterface)> = Vec::new();
    for iface in ifaces {
        let IfAddr::V4(v4) = iface.addr else {
            continue;
        };
        if is_disallowed_lan_ipv4(v4.ip) || is_virtual_interface_name(&iface.name) {
            continue;
        }
        let score = score_lan_ipv4(&iface.name, v4.ip, None);
        if score <= 0 {
            continue;
        }
        let broadcast = Ipv4Addr::from(u32::from(v4.ip) | !u32::from(v4.netmask));
        ranked.push((
            score,
            LanInterface {
                name: iface.name,
                ip: v4.ip,
                netmask: v4.netmask,
                broadcast,
            },
        ));
    }
    ranked.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| left.1.ip.cmp(&right.1.ip))
    });
    ranked.into_iter().map(|(_, item)| item).collect()
}

/// Pick the best reachable local IPv4 address, skipping Clash/Docker/WSL virtual interfaces.
pub fn best_lan_ipv4() -> Option<Ipv4Addr> {
    if let Some(first) = list_lan_ipv4_interfaces().into_iter().next() {
        return Some(first.ip);
    }
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return None;
    };
    ifaces
        .into_iter()
        .filter_map(|iface| match iface.addr {
            IfAddr::V4(v4) if !is_disallowed_lan_ipv4(v4.ip) => {
                Some((score_lan_ipv4(&iface.name, v4.ip, None), v4.ip))
            }
            _ => None,
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, ip)| ip)
}

/// Pick the best IPv4 address from a resolved peer's address list, preferring the local /24 subnet.
pub fn pick_best_peer_ipv4(addrs: &[IpAddr], local_ip: Option<Ipv4Addr>) -> Option<Ipv4Addr> {
    addrs
        .iter()
        .filter_map(|addr| match addr {
            IpAddr::V4(v4) if !is_disallowed_lan_ipv4(*v4) => {
                Some((score_lan_ipv4("peer", *v4, local_ip), *v4))
            }
            _ => None,
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, ip)| ip)
}

impl DiscoveryManager {
    /// Start advertising and browsing via physical-NIC mDNS + UDP LAN broadcast beacon.
    /// Never returns an error: restricted environments degrade cleanly.
    pub fn start(local: DiscoveredPeer, updates: UnboundedSender<DiscoveryEvent>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let lan_ifaces = list_lan_ipv4_interfaces();
        let local_v4 = local
            .addr
            .parse::<Ipv4Addr>()
            .ok()
            .filter(|ip| !is_disallowed_lan_ipv4(*ip))
            .or_else(best_lan_ipv4);

        let daemon = match ServiceDaemon::new() {
            Ok(daemon) => {
                let _ = daemon.disable_interface(IfKind::IPv6);
                if !lan_ifaces.is_empty() {
                    let _ = daemon.disable_interface(IfKind::All);
                    for iface in &lan_ifaces {
                        let _ = daemon.enable_interface(IfKind::Addr(IpAddr::V4(iface.ip)));
                    }
                }
                Some(daemon)
            }
            Err(error) => {
                tracing::warn!("mDNS unavailable ({error}); relying on UDP LAN beacon only");
                None
            }
        };

        let mut fullname = None;
        if let Some(ref daemon) = daemon {
            let host = format!(
                "meshdesk-{}.local.",
                local
                    .node_id
                    .chars()
                    .filter(|ch| ch.is_ascii_alphanumeric())
                    .take(12)
                    .collect::<String>()
            );
            let instance = format!("MeshDesk {}", local.name);
            let mut properties: HashMap<String, String> = HashMap::new();
            properties.insert("node_id".into(), local.node_id.clone());
            properties.insert("name".into(), local.name.clone());
            properties.insert("os".into(), os_label(local.os).into());
            properties.insert("role".into(), role_label(local.role).into());
            properties.insert("input_port".into(), local.input_port.to_string());
            properties.insert("fingerprint".into(), local.fingerprint.clone());

            let ip_list = if !lan_ifaces.is_empty() {
                lan_ifaces
                    .iter()
                    .map(|iface| iface.ip.to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            } else {
                local_v4
                    .map(|ip| ip.to_string())
                    .unwrap_or_else(|| "127.0.0.1".to_string())
            };

            match ServiceInfo::new(
                MDNS_SERVICE_TYPE,
                &instance,
                &host,
                ip_list.as_str(),
                local.control_port,
                properties,
            ) {
                Ok(service) => {
                    let name = service.get_fullname().to_string();
                    if let Err(error) = daemon.register(service) {
                        tracing::warn!("mDNS registration failed ({error}); browse-only mode");
                    }
                    fullname = Some(name);
                }
                Err(error) => {
                    tracing::warn!("mDNS service info invalid ({error})");
                }
            }

            if let Ok(receiver) = daemon.browse(MDNS_SERVICE_TYPE) {
                let local_id = local.node_id.clone();
                let stop_listener = stop.clone();
                let updates_mdns = updates.clone();
                thread::Builder::new()
                    .name("meshdesk-mdns".into())
                    .spawn(move || {
                        let mut names: HashMap<String, String> = HashMap::new();
                        while !stop_listener.load(Ordering::Relaxed) {
                            let event =
                                match receiver.recv_timeout(Duration::from_millis(500)) {
                                    Ok(event) => event,
                                    Err(_) => continue,
                                };
                            match event {
                                ServiceEvent::ServiceResolved(info) => {
                                    let node_id = info
                                        .get_property_val_str("node_id")
                                        .unwrap_or_default()
                                        .to_string();
                                    if node_id.is_empty() || node_id == local_id {
                                        continue;
                                    }
                                    let Some(os) =
                                        info.get_property_val_str("os").and_then(parse_os)
                                    else {
                                        continue;
                                    };
                                    let role = info
                                        .get_property_val_str("role")
                                        .and_then(parse_role)
                                        .unwrap_or(NodeRole::Headless);
                                    let addrs: Vec<IpAddr> =
                                        info.get_addresses().iter().copied().collect();
                                    let Some(best_v4) = pick_best_peer_ipv4(&addrs, local_v4)
                                    else {
                                        continue;
                                    };
                                    let input_port = info
                                        .get_property_val_str("input_port")
                                        .and_then(|port| port.parse::<u16>().ok())
                                        .unwrap_or(0);
                                    let peer = DiscoveredPeer {
                                        node_id: node_id.clone(),
                                        name: info
                                            .get_property_val_str("name")
                                            .unwrap_or("MeshDesk Node")
                                            .to_string(),
                                        os,
                                        role,
                                        addr: best_v4.to_string(),
                                        control_port: info.get_port(),
                                        input_port,
                                        fingerprint: info
                                            .get_property_val_str("fingerprint")
                                            .unwrap_or_default()
                                            .to_string(),
                                    };
                                    names.insert(info.get_fullname().to_string(), node_id);
                                    if updates_mdns.send(DiscoveryEvent::Found(peer)).is_err() {
                                        break;
                                    }
                                }
                                ServiceEvent::ServiceRemoved(_ty, fullname) => {
                                    if let Some(node_id) = names.remove(&fullname) {
                                        if updates_mdns.send(DiscoveryEvent::Lost(node_id)).is_err()
                                        {
                                            break;
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    })
                    .ok();
            } else {
                tracing::warn!("mDNS browse failed; relying on UDP LAN beacon");
            }
        }

        // Companion UDP LAN broadcast beacon (`29712`) so Windows <-> macOS discovery
        // succeeds even when VPN/TUN drivers or routers block multicast mDNS.
        spawn_lan_beacon(local, lan_ifaces, stop.clone(), updates);

        Self {
            daemon,
            fullname,
            stop,
        }
    }

    /// Stop advertising and close the mDNS daemon & UDP beacon. Safe to call repeatedly.
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(daemon) = &self.daemon {
            if let Some(fullname) = &self.fullname {
                let _ = daemon.unregister(fullname);
            }
            let _ = daemon.shutdown();
        }
    }
}

fn spawn_lan_beacon(
    local: DiscoveredPeer,
    lan_ifaces: Vec<LanInterface>,
    stop: Arc<AtomicBool>,
    updates: UnboundedSender<DiscoveryEvent>,
) {
    let socket = match UdpSocket::bind(("0.0.0.0", LAN_BEACON_PORT))
        .or_else(|_| UdpSocket::bind("0.0.0.0:0"))
    {
        Ok(sock) => sock,
        Err(error) => {
            tracing::warn!("UDP LAN beacon socket unavailable: {error}");
            return;
        }
    };
    let _ = socket.set_broadcast(true);
    let _ = socket.set_read_timeout(Some(Duration::from_millis(400)));

    let beacon_payload = match serde_json::to_vec(&LanBeacon {
        magic: BEACON_MAGIC.to_string(),
        node_id: local.node_id.clone(),
        name: local.name,
        os: local.os,
        role: local.role,
        control_port: local.control_port,
        input_port: local.input_port,
        fingerprint: local.fingerprint,
    }) {
        Ok(bytes) => bytes,
        Err(_) => return,
    };

    let mut targets: Vec<SocketAddr> = lan_ifaces
        .iter()
        .map(|iface| SocketAddr::new(IpAddr::V4(iface.broadcast), LAN_BEACON_PORT))
        .collect();
    let global_bcast = SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), LAN_BEACON_PORT);
    if !targets.contains(&global_bcast) {
        targets.push(global_bcast);
    }

    thread::Builder::new()
        .name("meshdesk-beacon".into())
        .spawn(move || {
            let mut last_sent = Instant::now() - BEACON_INTERVAL;
            let mut last_seen: HashMap<String, Instant> = HashMap::new();
            let mut buf = [0u8; 2048];
            while !stop.load(Ordering::Relaxed) {
                if last_sent.elapsed() >= BEACON_INTERVAL {
                    for target in &targets {
                        let _ = socket.send_to(&beacon_payload, target);
                    }
                    last_sent = Instant::now();

                    let stale: Vec<String> = last_seen
                        .iter()
                        .filter_map(|(id, seen)| {
                            (seen.elapsed() > BEACON_STALE_TTL).then(|| id.clone())
                        })
                        .collect();
                    for id in stale {
                        last_seen.remove(&id);
                        if updates.send(DiscoveryEvent::Lost(id)).is_err() {
                            return;
                        }
                    }
                }

                match socket.recv_from(&mut buf) {
                    Ok((len, src)) => {
                        let IpAddr::V4(src_v4) = src.ip() else {
                            continue;
                        };
                        if is_disallowed_lan_ipv4(src_v4) {
                            continue;
                        }
                        let Ok(beacon) = serde_json::from_slice::<LanBeacon>(&buf[..len]) else {
                            continue;
                        };
                        if beacon.magic != BEACON_MAGIC || beacon.node_id == local.node_id {
                            continue;
                        }
                        last_seen.insert(beacon.node_id.clone(), Instant::now());
                        let peer = DiscoveredPeer {
                            node_id: beacon.node_id,
                            name: beacon.name,
                            os: beacon.os,
                            role: beacon.role,
                            addr: src_v4.to_string(),
                            control_port: beacon.control_port,
                            input_port: beacon.input_port,
                            fingerprint: beacon.fingerprint,
                        };
                        if updates.send(DiscoveryEvent::Found(peer)).is_err() {
                            return;
                        }
                    }
                    Err(ref err)
                        if err.kind() == std::io::ErrorKind::WouldBlock
                            || err.kind() == std::io::ErrorKind::TimedOut => {}
                    Err(_) => {
                        thread::sleep(Duration::from_millis(200));
                    }
                }
            }
        })
        .ok();
}

impl Drop for DiscoveryManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_and_role_labels_roundtrip() {
        assert_eq!(parse_os(os_label(OsKind::MacOs)), Some(OsKind::MacOs));
        assert_eq!(
            parse_role(role_label(NodeRole::Desktop)),
            Some(NodeRole::Desktop)
        );
        assert_eq!(parse_os("solaris"), None);
    }

    #[test]
    fn rejects_clash_tun_and_wsl_virtual_interfaces() {
        assert!(is_disallowed_lan_ipv4(Ipv4Addr::new(198, 18, 0, 1)));
        assert!(is_disallowed_lan_ipv4(Ipv4Addr::new(198, 19, 12, 34)));
        assert!(!is_disallowed_lan_ipv4(Ipv4Addr::new(192, 168, 31, 54)));

        assert!(is_virtual_interface_name("utun4"));
        assert!(is_virtual_interface_name("vEthernet (WSL)"));
        assert!(is_virtual_interface_name("Clash"));
        assert!(is_virtual_interface_name("Tailscale"));
        assert!(is_virtual_interface_name("docker0"));
        assert!(!is_virtual_interface_name("en0"));
        assert!(!is_virtual_interface_name("WLAN"));

        let physical_score = score_lan_ipv4("en0", Ipv4Addr::new(192, 168, 31, 54), None);
        let wsl_score =
            score_lan_ipv4("vEthernet (WSL)", Ipv4Addr::new(172, 18, 0, 1), None);
        assert!(physical_score > 1000);
        assert!(wsl_score < 0);
    }

    #[test]
    fn prefers_same_subnet_peer_address() {
        let addrs = vec![
            IpAddr::V4(Ipv4Addr::new(198, 18, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(172, 18, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(192, 168, 31, 88)),
        ];
        let picked = pick_best_peer_ipv4(&addrs, Some(Ipv4Addr::new(192, 168, 31, 197)));
        assert_eq!(picked, Some(Ipv4Addr::new(192, 168, 31, 88)));
        if let Some(local) = best_lan_ipv4() {
            assert!(!is_disallowed_lan_ipv4(local), "unexpected disallowed LAN IP: {local}");
        }
    }
}
