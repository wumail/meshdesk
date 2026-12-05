//! MeshDesk core: configuration, pinned TLS, discovery, clipboard sync,
//! file transfer, remote PTY/tasks, audit, telemetry, and the mesh runtime.

pub mod audit;
pub mod clipboard;
pub mod config;
pub mod discovery;
pub mod pty;
pub mod runtime;
pub mod telemetry;
pub mod tls;
pub mod transfer;

pub use meshdesk_proto;

pub use config::{ConfigStore, DesktopPreferences, MeshConfigOptions, PersistedConfig, TrustedPeer};
pub use runtime::{MeshRuntime, MeshRuntimeEvent, MeshStartOptions};
pub use tls::TlsIdentity;

/// Protocol and crate version information.
pub const CORE_VERSION: &str = env!("CARGO_PKG_VERSION");
