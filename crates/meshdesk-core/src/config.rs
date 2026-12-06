//! Persistent configuration for MeshDesk nodes.
//!
//! Configuration is stored as JSON under the platform data directory (or an
//! explicit override used by tests).  Writes are atomic: a temporary file is
//! written and then renamed over the real file.

use anyhow::{Context, Result};
use directories::ProjectDirs;
use meshdesk_proto::{
    ClipboardSyncMode, CustomTaskSpec, DisplayRect, NodeId, NodeInfo, NodeRole, OsKind,
    RemapMatrixConfig, TopologyConfig,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use uuid::Uuid;

/// Options controlling where configuration lives and how a node is named.
#[derive(Debug, Clone, Default)]
pub struct MeshConfigOptions {
    /// Explicit data directory.  When `None` the platform project directory is
    /// used (`io.meshdesk.MeshDesk`).
    pub data_dir: Option<PathBuf>,
    /// Friendly node name.  Defaults to the host name.
    pub node_name: Option<String>,
}

/// A peer that has completed the pairing handshake and is pinned by
/// certificate fingerprint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrustedPeer {
    pub node_id: NodeId,
    pub name: String,
    pub os: OsKind,
    pub role: NodeRole,
    pub addr: String,
    pub control_port: u16,
    pub input_port: u16,
    pub cert_fingerprint: String,
    /// Cached display layout from the peer's last online session so offline nodes retain real geometry.
    #[serde(default)]
    pub displays: Vec<DisplayRect>,
}

/// Persistent desktop shell & ergonomics preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopPreferences {
    pub close_to_lightweight: bool,
    pub mini_pinned: bool,
    pub edge_corner_deadzone_px: i32,
    pub show_switch_hud: bool,
}

impl Default for DesktopPreferences {
    fn default() -> Self {
        Self {
            close_to_lightweight: true,
            mini_pinned: false,
            edge_corner_deadzone_px: 48,
            show_switch_hud: true,
        }
    }
}

/// Everything persisted to disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedConfig {
    pub node_id: NodeId,
    pub node_name: String,
    pub trusted_peers: Vec<TrustedPeer>,
    pub topology: TopologyConfig,
    pub keymap: RemapMatrixConfig,
    pub custom_tasks: Vec<CustomTaskSpec>,
    pub clipboard_modes: BTreeMap<NodeId, ClipboardSyncMode>,
    pub scroll_inverts: BTreeMap<NodeId, bool>,
    pub desktop: DesktopPreferences,
}

impl Default for PersistedConfig {
    fn default() -> Self {
        Self {
            node_id: Uuid::new_v4().to_string(),
            node_name: default_node_name(),
            trusted_peers: Vec::new(),
            topology: TopologyConfig::default(),
            keymap: RemapMatrixConfig::default(),
            custom_tasks: Vec::new(),
            clipboard_modes: BTreeMap::new(),
            scroll_inverts: BTreeMap::new(),
            desktop: DesktopPreferences::default(),
        }
    }
}

/// Detect the current operating system as a protocol `OsKind`.
pub fn current_os() -> OsKind {
    if cfg!(target_os = "macos") {
        OsKind::MacOs
    } else if cfg!(target_os = "windows") {
        OsKind::Windows
    } else {
        OsKind::Linux
    }
}

fn default_node_name() -> String {
    sysinfo::System::host_name()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "MeshDesk Node".to_string())
}

/// Thread-safe configuration store.
#[derive(Debug)]
pub struct ConfigStore {
    data_dir: PathBuf,
    config_path: PathBuf,
    inner: Mutex<PersistedConfig>,
}

impl ConfigStore {
    /// Load configuration from `options.data_dir`, creating defaults when the
    /// file does not yet exist.
    pub fn load(options: &MeshConfigOptions) -> Result<Self> {
        let data_dir = match &options.data_dir {
            Some(dir) => dir.clone(),
            None => ProjectDirs::from("io", "meshdesk", "MeshDesk")
                .map(|dirs| dirs.data_dir().to_path_buf())
                .unwrap_or_else(|| PathBuf::from(".meshdesk")),
        };
        fs::create_dir_all(&data_dir)
            .with_context(|| format!("create config dir {}", data_dir.display()))?;

        let config_path = data_dir.join("config.json");
        let mut config = if config_path.exists() {
            let bytes = fs::read(&config_path)
                .with_context(|| format!("read config {}", config_path.display()))?;
            serde_json::from_slice::<PersistedConfig>(&bytes)
                .with_context(|| format!("parse config {}", config_path.display()))?
        } else {
            PersistedConfig::default()
        };

        if let Some(name) = options
            .node_name
            .as_ref()
            .filter(|name| !name.trim().is_empty())
        {
            config.node_name = name.clone();
        }
        if config.node_id.trim().is_empty() {
            config.node_id = Uuid::new_v4().to_string();
        }
        if config.node_name.trim().is_empty() {
            config.node_name = default_node_name();
        }

        let store = Self {
            data_dir,
            config_path,
            inner: Mutex::new(config),
        };
        store.persist()?;
        Ok(store)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PersistedConfig> {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Directory holding config, TLS material, and received files.
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn node_id(&self) -> NodeId {
        self.lock().node_id.clone()
    }

    pub fn node_name(&self) -> String {
        self.lock().node_name.clone()
    }

    pub fn set_node_name(&self, name: impl Into<String>) -> Result<()> {
        self.lock().node_name = name.into();
        self.persist()
    }

    pub fn snapshot(&self) -> PersistedConfig {
        self.lock().clone()
    }

    pub fn trusted_peers(&self) -> Vec<TrustedPeer> {
        self.lock().trusted_peers.clone()
    }

    pub fn trusted_peer(&self, node_id: &str) -> Option<TrustedPeer> {
        self.lock()
            .trusted_peers
            .iter()
            .find(|peer| peer.node_id == node_id)
            .cloned()
    }

    pub fn upsert_peer(&self, peer: TrustedPeer) -> Result<()> {
        {
            let mut config = self.lock();
            if let Some(existing) = config
                .trusted_peers
                .iter_mut()
                .find(|existing| existing.node_id == peer.node_id)
            {
                let mut merged = peer;
                if merged.displays.is_empty() && !existing.displays.is_empty() {
                    merged.displays = existing.displays.clone();
                }
                *existing = merged;
            } else {
                config.trusted_peers.push(peer);
            }
        }
        self.persist()
    }

    /// Persist refreshed runtime metadata (name, role, address, displays) for an existing trusted peer.
    pub fn update_peer_metadata(&self, info: &NodeInfo, addr: Option<&str>) -> Result<bool> {
        let changed = {
            let mut config = self.lock();
            if let Some(existing) = config
                .trusted_peers
                .iter_mut()
                .find(|existing| existing.node_id == info.node_id)
            {
                let mut dirty = false;
                if !info.name.trim().is_empty() && existing.name != info.name {
                    existing.name = info.name.clone();
                    dirty = true;
                }
                if existing.role != info.role {
                    existing.role = info.role;
                    dirty = true;
                }
                if let Some(new_addr) = addr {
                    if !new_addr.trim().is_empty() && existing.addr != new_addr {
                        existing.addr = new_addr.to_string();
                        dirty = true;
                    }
                }
                if !info.displays.is_empty() && existing.displays != info.displays {
                    existing.displays = info.displays.clone();
                    dirty = true;
                }
                dirty
            } else {
                false
            }
        };
        if changed {
            self.persist()?;
        }
        Ok(changed)
    }

    pub fn remove_peer(&self, node_id: &str) -> Result<()> {
        {
            let mut config = self.lock();
            config.trusted_peers.retain(|peer| peer.node_id != node_id);
            config.clipboard_modes.remove(node_id);
            config.scroll_inverts.remove(node_id);
        }
        self.persist()
    }

    pub fn topology(&self) -> TopologyConfig {
        self.lock().topology.clone()
    }

    pub fn set_topology(&self, topology: TopologyConfig) -> Result<()> {
        self.lock().topology = topology;
        self.persist()
    }

    pub fn keymap(&self) -> RemapMatrixConfig {
        self.lock().keymap.clone()
    }

    pub fn set_keymap(&self, keymap: RemapMatrixConfig) -> Result<()> {
        self.lock().keymap = keymap;
        self.persist()
    }

    pub fn custom_tasks(&self) -> Vec<CustomTaskSpec> {
        self.lock().custom_tasks.clone()
    }

    pub fn custom_task(&self, task_id: &str) -> Option<CustomTaskSpec> {
        self.lock()
            .custom_tasks
            .iter()
            .find(|task| task.id == task_id)
            .cloned()
    }

    pub fn upsert_custom_task(&self, spec: CustomTaskSpec) -> Result<CustomTaskSpec> {
        {
            let mut config = self.lock();
            if let Some(existing) = config
                .custom_tasks
                .iter_mut()
                .find(|existing| existing.id == spec.id)
            {
                *existing = spec.clone();
            } else {
                config.custom_tasks.push(spec.clone());
            }
        }
        self.persist()?;
        Ok(spec)
    }

    pub fn remove_custom_task(&self, task_id: &str) -> Result<()> {
        self.lock().custom_tasks.retain(|task| task.id != task_id);
        self.persist()
    }

    pub fn clipboard_mode(&self, node_id: &str) -> ClipboardSyncMode {
        self.lock()
            .clipboard_modes
            .get(node_id)
            .copied()
            .unwrap_or(ClipboardSyncMode::Bidirectional)
    }

    pub fn set_clipboard_mode(&self, node_id: &str, mode: ClipboardSyncMode) -> Result<()> {
        self.lock()
            .clipboard_modes
            .insert(node_id.to_string(), mode);
        self.persist()
    }

    pub fn scroll_invert(&self, node_id: &str) -> bool {
        self.lock()
            .scroll_inverts
            .get(node_id)
            .copied()
            .unwrap_or(false)
    }

    pub fn set_scroll_invert(&self, node_id: &str, invert: bool) -> Result<()> {
        self.lock()
            .scroll_inverts
            .insert(node_id.to_string(), invert);
        self.persist()
    }

    pub fn desktop_preferences(&self) -> DesktopPreferences {
        self.lock().desktop.clone()
    }

    pub fn set_desktop_preferences(&self, mut prefs: DesktopPreferences) -> Result<DesktopPreferences> {
        prefs.edge_corner_deadzone_px = prefs.edge_corner_deadzone_px.clamp(0, 240);
        self.lock().desktop = prefs.clone();
        self.persist()?;
        Ok(prefs)
    }

    fn persist(&self) -> Result<()> {
        let bytes =
            serde_json::to_vec_pretty(&*self.lock()).context("serialize MeshDesk configuration")?;
        let tmp = self.config_path.with_extension("json.tmp");
        fs::write(&tmp, &bytes).with_context(|| format!("write config {}", tmp.display()))?;
        match fs::rename(&tmp, &self.config_path) {
            Ok(()) => {}
            Err(first_error) => {
                // Windows cannot atomically replace an existing file with
                // `rename`; retry after removing the destination.
                if self.config_path.exists() {
                    fs::remove_file(&self.config_path).with_context(|| {
                        format!("replace config {}", self.config_path.display())
                    })?;
                    fs::rename(&tmp, &self.config_path).with_context(|| {
                        format!(
                            "rename config {} -> {}",
                            tmp.display(),
                            self.config_path.display()
                        )
                    })?;
                } else {
                    return Err(first_error).with_context(|| {
                        format!(
                            "rename config {} -> {}",
                            tmp.display(),
                            self.config_path.display()
                        )
                    });
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("meshdesk-config-{tag}-{}", Uuid::new_v4()))
    }

    #[test]
    fn persists_node_and_trusted_peer() {
        let dir = temp_dir("roundtrip");
        let store = ConfigStore::load(&MeshConfigOptions {
            data_dir: Some(dir.clone()),
            node_name: Some("alpha".into()),
        })
        .expect("load");
        let node_id = store.node_id();
        store
            .upsert_peer(TrustedPeer {
                node_id: "peer-1".into(),
                name: "beta".into(),
                os: OsKind::Linux,
                role: NodeRole::Headless,
                addr: "127.0.0.1".into(),
                control_port: 1234,
                input_port: 1235,
                cert_fingerprint: "abc".into(),
                displays: Vec::new(),
            })
            .expect("upsert");
        store
            .set_clipboard_mode("peer-1", ClipboardSyncMode::Paused)
            .expect("mode");
        drop(store);

        let reloaded = ConfigStore::load(&MeshConfigOptions {
            data_dir: Some(dir.clone()),
            node_name: None,
        })
        .expect("reload");
        assert_eq!(reloaded.node_id(), node_id);
        assert_eq!(reloaded.node_name(), "alpha");
        assert_eq!(reloaded.trusted_peers().len(), 1);
        assert_eq!(reloaded.clipboard_mode("peer-1"), ClipboardSyncMode::Paused);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn persists_desktop_preferences() {
        let dir = temp_dir("desktop-prefs");
        let store = ConfigStore::load(&MeshConfigOptions {
            data_dir: Some(dir.clone()),
            node_name: None,
        })
        .expect("load");
        assert!(store.desktop_preferences().close_to_lightweight);
        assert!(store.desktop_preferences().show_switch_hud);
        assert_eq!(store.desktop_preferences().edge_corner_deadzone_px, 48);

        store
            .set_desktop_preferences(DesktopPreferences {
                close_to_lightweight: false,
                mini_pinned: true,
                edge_corner_deadzone_px: 96,
                show_switch_hud: false,
            })
            .expect("save prefs");
        drop(store);

        let reloaded = ConfigStore::load(&MeshConfigOptions {
            data_dir: Some(dir.clone()),
            node_name: None,
        })
        .expect("reload");
        let prefs = reloaded.desktop_preferences();
        assert!(!prefs.close_to_lightweight);
        assert!(prefs.mini_pinned);
        assert_eq!(prefs.edge_corner_deadzone_px, 96);
        assert!(!prefs.show_switch_hud);
        let _ = fs::remove_dir_all(dir);
    }
}
