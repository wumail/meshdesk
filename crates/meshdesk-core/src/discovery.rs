//! mDNS discovery for `_meshdesk._tcp.local.`.
//!
//! Discovery is best-effort: restricted sandboxes, headless CI hosts, and
//! machines with no multicast route simply get a logged warning and the rest
//! of the runtime continues to work with explicit `join_peer` addresses.

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use meshdesk_proto::{DiscoveredPeer, NodeRole, OsKind, MDNS_SERVICE_TYPE};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use tokio::sync::mpsc::UnboundedSender;

/// Discovery updates delivered to the runtime.
#[derive(Debug, Clone)]
pub enum DiscoveryEvent {
    Found(DiscoveredPeer),
    Lost(String),
}

/// Handle to the mDNS broadcaster/listener threads.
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

impl DiscoveryManager {
    /// Start advertising and browsing.  Never returns an error: failures are
    /// logged and result in a disabled manager.
    pub fn start(local: DiscoveredPeer, updates: UnboundedSender<DiscoveryEvent>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let daemon = match ServiceDaemon::new() {
            Ok(daemon) => daemon,
            Err(error) => {
                tracing::warn!("mDNS unavailable ({error}); discovery disabled");
                return Self {
                    daemon: None,
                    fullname: None,
                    stop,
                };
            }
        };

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

        let ip: IpAddr = local
            .addr
            .parse()
            .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
        let service = match ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            &instance,
            &host,
            ip,
            local.control_port,
            properties,
        ) {
            Ok(service) => service,
            Err(error) => {
                tracing::warn!("mDNS service info invalid ({error}); discovery disabled");
                return Self {
                    daemon: None,
                    fullname: None,
                    stop,
                };
            }
        };
        let fullname = service.get_fullname().to_string();
        if let Err(error) = daemon.register(service) {
            tracing::warn!("mDNS registration failed ({error}); browse-only mode");
        }

        let receiver = match daemon.browse(MDNS_SERVICE_TYPE) {
            Ok(receiver) => receiver,
            Err(error) => {
                tracing::warn!("mDNS browse failed ({error}); discovery disabled");
                let _ = daemon.shutdown();
                return Self {
                    daemon: None,
                    fullname: None,
                    stop,
                };
            }
        };

        let local_id = local.node_id.clone();
        let stop_listener = stop.clone();
        thread::Builder::new()
            .name("meshdesk-mdns".into())
            .spawn(move || {
                let mut names: HashMap<String, String> = HashMap::new();
                while !stop_listener.load(Ordering::Relaxed) {
                    let event = match receiver.recv_timeout(std::time::Duration::from_millis(500)) {
                        Ok(event) => event,
                        Err(_) => {
                            if stop_listener.load(Ordering::Relaxed) {
                                break;
                            }
                            continue;
                        }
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
                            let Some(os) = info.get_property_val_str("os").and_then(parse_os)
                            else {
                                continue;
                            };
                            let role = info
                                .get_property_val_str("role")
                                .and_then(parse_role)
                                .unwrap_or(NodeRole::Headless);
                            let addr = info
                                .get_addresses()
                                .iter()
                                .find(|ip| ip.is_ipv4())
                                .or_else(|| info.get_addresses().iter().next())
                                .map(ToString::to_string)
                                .unwrap_or_else(|| "127.0.0.1".into());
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
                                addr,
                                control_port: info.get_port(),
                                input_port,
                                fingerprint: info
                                    .get_property_val_str("fingerprint")
                                    .unwrap_or_default()
                                    .to_string(),
                            };
                            names.insert(info.get_fullname().to_string(), node_id);
                            if updates.send(DiscoveryEvent::Found(peer)).is_err() {
                                break;
                            }
                        }
                        ServiceEvent::ServiceRemoved(_ty, fullname) => {
                            if let Some(node_id) = names.remove(&fullname) {
                                if updates.send(DiscoveryEvent::Lost(node_id)).is_err() {
                                    break;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            })
            .ok();

        Self {
            daemon: Some(daemon),
            fullname: Some(fullname),
            stop,
        }
    }

    /// Stop advertising and close the mDNS daemon.  Safe to call repeatedly.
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
}
