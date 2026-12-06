//! Localhost NDJSON IPC protocol between the persistent MeshDesk Daemon and
//! on-demand UI subprocesses (`--ui-window`).

use anyhow::{anyhow, bail, Context, Result};
use directories::ProjectDirs;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonEndpoint {
    pub pid: u32,
    pub port: u16,
    pub token: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientHandshake {
    pub auth: String,
    /// `"rpc"` or `"events"`.
    pub role: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcRequest {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcResponse {
    pub id: u64,
    pub ok: bool,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonPushEvent {
    pub event: String,
    #[serde(default)]
    pub payload: Value,
}

pub fn endpoint_path() -> PathBuf {
    if let Ok(override_dir) = std::env::var("MESHDESK_DATA_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("daemon-ipc.json");
        }
    }
    let base = ProjectDirs::from("io", "meshdesk", "MeshDesk")
        .map(|dirs| dirs.data_dir().to_path_buf())
        .unwrap_or_else(|| std::env::temp_dir().join("meshdesk"));
    base.join("daemon-ipc.json")
}

pub fn generate_token() -> String {
    let mut buf = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

pub fn write_endpoint(endpoint: &DaemonEndpoint) -> Result<()> {
    let path = endpoint_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    let bytes = serde_json::to_vec_pretty(endpoint).context("serialize daemon endpoint")?;
    fs::write(&tmp, bytes).with_context(|| format!("write {}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, &path)
        .with_context(|| format!("rename {} -> {}", tmp.display(), path.display()))?;
    Ok(())
}

pub fn read_endpoint() -> Option<DaemonEndpoint> {
    let bytes = fs::read(endpoint_path()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn remove_endpoint_if_owned(pid: u32) {
    if let Some(ep) = read_endpoint() {
        if ep.pid == pid {
            let _ = fs::remove_file(endpoint_path());
        }
    }
}

/// Fast synchronous one-shot RPC used for single-instance wakeup before
/// booting Tokio or Tauri.
pub fn send_oneshot_rpc(
    endpoint: &DaemonEndpoint,
    method: &str,
    params: Value,
) -> Result<Value> {
    let addr: SocketAddr = ([127, 0, 0, 1], endpoint.port).into();
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(600))
        .with_context(|| format!("connect daemon IPC on 127.0.0.1:{}", endpoint.port))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_nodelay(true);

    let handshake = ClientHandshake {
        auth: endpoint.token.clone(),
        role: "rpc".to_string(),
    };
    let mut line = serde_json::to_string(&handshake)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;

    let req = RpcRequest {
        id: 1,
        method: method.to_string(),
        params,
    };
    let mut req_line = serde_json::to_string(&req)?;
    req_line.push('\n');
    stream.write_all(req_line.as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut resp_line = String::new();
    let n = reader.read_line(&mut resp_line)?;
    if n == 0 {
        bail!("daemon closed IPC connection");
    }
    let resp: RpcResponse = serde_json::from_str(resp_line.trim())
        .context("parse daemon RPC response")?;
    if resp.ok {
        Ok(resp.result.unwrap_or(Value::Null))
    } else {
        Err(anyhow!(resp
            .error
            .unwrap_or_else(|| "unknown daemon error".to_string())))
    }
}

/// Returns `true` if a live daemon is already running (and was optionally
/// instructed to open the main window).
pub fn try_wakeup_existing_daemon(open_main: bool) -> bool {
    let Some(endpoint) = read_endpoint() else {
        return false;
    };
    if endpoint.pid == std::process::id() {
        return false;
    }
    if send_oneshot_rpc(&endpoint, "ping", Value::Null).is_err() {
        return false;
    }
    if open_main {
        let _ = send_oneshot_rpc(&endpoint, "open_main_window", serde_json::json!({}));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn oneshot_rpc_roundtrip_authenticates_and_returns_result() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let token = generate_token();
        assert_eq!(token.len(), 64);

        let expected_token = token.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut hs_line = String::new();
            reader.read_line(&mut hs_line).expect("hs");
            let hs: ClientHandshake = serde_json::from_str(hs_line.trim()).expect("parse hs");
            assert_eq!(hs.auth, expected_token);
            assert_eq!(hs.role, "rpc");

            let mut req_line = String::new();
            reader.read_line(&mut req_line).expect("req");
            let req: RpcRequest = serde_json::from_str(req_line.trim()).expect("parse req");
            assert_eq!(req.method, "ping");

            let resp = RpcResponse {
                id: req.id,
                ok: true,
                result: Some(serde_json::json!("pong")),
                error: None,
            };
            let mut out = serde_json::to_string(&resp).expect("ser");
            out.push('\n');
            stream.write_all(out.as_bytes()).expect("write");
        });

        let ep = DaemonEndpoint {
            pid: 999_999,
            port,
            token,
            version: "0.1.12".to_string(),
        };
        let res = send_oneshot_rpc(&ep, "ping", Value::Null).expect("rpc");
        assert_eq!(res, serde_json::json!("pong"));
        server.join().expect("join");
    }
}
