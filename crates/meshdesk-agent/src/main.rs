//! Headless MeshDesk agent daemon.
//!
//! Examples:
//!   meshdesk-agent --name node-a --pair
//!   meshdesk-agent --name node-b --join 192.168.1.10:29710 --code 123456
//!   meshdesk-agent --name node-c --data-dir /tmp/node-c --control-port 0 --input-port 0

use anyhow::{anyhow, bail, Context, Result};
use meshdesk_core::{MeshRuntime, MeshRuntimeEvent, MeshStartOptions};
use std::path::PathBuf;
use tokio::sync::broadcast::error::RecvError;
use tracing::{debug, info, warn};

const HELP: &str = "\
meshdesk-agent - headless MeshDesk node

USAGE:
    meshdesk-agent [OPTIONS]

OPTIONS:
    --name <NAME>              Friendly node name
    --data-dir <PATH>          Override the persistent data directory
    --control-port <PORT>      TLS control port (default 29710; 0 = ephemeral)
    --input-port <PORT>        UDP input port (default 29711; 0 = ephemeral)
    --pair                     Create a pairing code and keep the daemon running
    --join <ADDR:PORT>         Join an existing node's control endpoint
    --code <6DIGITS>           Pairing code required by --join
    -h, --help                 Print this help
";

#[derive(Debug, Clone, PartialEq, Eq)]
struct CliArgs {
    name: Option<String>,
    data_dir: Option<PathBuf>,
    control_port: u16,
    input_port: u16,
    pair: bool,
    join: Option<(String, u16)>,
    code: Option<String>,
}

impl Default for CliArgs {
    fn default() -> Self {
        Self {
            name: None,
            data_dir: None,
            control_port: meshdesk_core::meshdesk_proto::DEFAULT_CONTROL_PORT,
            input_port: meshdesk_core::meshdesk_proto::DEFAULT_INPUT_PORT,
            pair: false,
            join: None,
            code: None,
        }
    }
}

fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<CliArgs> {
    let mut parsed = CliArgs::default();
    let mut iter = args.into_iter().peekable();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                std::process::exit(0);
            }
            "--name" => {
                parsed.name = Some(
                    iter.next()
                        .ok_or_else(|| anyhow!("--name requires a value"))?,
                );
            }
            "--data-dir" => {
                parsed.data_dir = Some(PathBuf::from(
                    iter.next()
                        .ok_or_else(|| anyhow!("--data-dir requires a value"))?,
                ));
            }
            "--control-port" => {
                parsed.control_port = iter
                    .next()
                    .ok_or_else(|| anyhow!("--control-port requires a value"))?
                    .parse()
                    .context("invalid --control-port")?;
            }
            "--input-port" => {
                parsed.input_port = iter
                    .next()
                    .ok_or_else(|| anyhow!("--input-port requires a value"))?
                    .parse()
                    .context("invalid --input-port")?;
            }
            "--pair" => parsed.pair = true,
            "--join" => {
                let value = iter
                    .next()
                    .ok_or_else(|| anyhow!("--join requires ADDR:PORT"))?;
                parsed.join = Some(parse_endpoint(&value)?);
            }
            "--code" => {
                let value = iter
                    .next()
                    .ok_or_else(|| anyhow!("--code requires a value"))?;
                if value.len() != 6 || !value.chars().all(|ch| ch.is_ascii_digit()) {
                    bail!("--code must be exactly six digits");
                }
                parsed.code = Some(value);
            }
            other => bail!("unknown argument {other}; use --help"),
        }
    }
    if parsed.join.is_some() && parsed.code.is_none() {
        bail!("--join requires --code <6DIGITS>");
    }
    if parsed.code.is_some() && parsed.join.is_none() {
        bail!("--code is only valid together with --join");
    }
    Ok(parsed)
}

fn parse_endpoint(value: &str) -> Result<(String, u16)> {
    let (addr, port) = value
        .rsplit_once(':')
        .ok_or_else(|| anyhow!("--join must be ADDR:PORT"))?;
    if addr.trim().is_empty() {
        bail!("--join address is empty");
    }
    let port: u16 = port.parse().context("invalid --join port")?;
    if port == 0 {
        bail!("--join port must be non-zero");
    }
    Ok((addr.trim_matches(['[', ']']).to_string(), port))
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let args = parse_args(std::env::args().skip(1))?;
    let runtime = MeshRuntime::start(MeshStartOptions {
        node_name: args.name.clone(),
        data_dir: args.data_dir.clone(),
        control_port: Some(args.control_port),
        input_port: Some(args.input_port),
        ..Default::default()
    })
    .await?;

    info!(
        node_id = %runtime.local_node_id(),
        name = %runtime.local_node_name(),
        control_port = runtime.control_port(),
        input_port = runtime.input_port(),
        addr = %runtime.advertise_addr(),
        "meshdesk agent online"
    );

    if args.pair {
        let pairing = runtime.start_pairing();
        println!("pairing_code={}", pairing.code);
        println!("fingerprint={}", pairing.fingerprint);
        println!("expires_at={}", pairing.expires_at);
    }

    if let Some((addr, port)) = args.join {
        let code = args.code.expect("validated by parse_args");
        match runtime.join_peer(addr.clone(), port, code).await {
            Ok(peer) => info!(
                peer = %peer.node_id,
                name = %peer.name,
                %addr,
                port,
                "joined peer"
            ),
            Err(error) => {
                runtime.shutdown();
                return Err(error);
            }
        }
    }

    let mut events = runtime.subscribe();
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                info!("shutdown requested");
                break;
            }
            event = events.recv() => {
                match event {
                    Ok(MeshRuntimeEvent::State(snapshot)) => {
                        let online = snapshot
                            .nodes
                            .iter()
                            .filter(|node| !node.is_local)
                            .map(|node| format!("{}:{:?}", node.node_id, node.status))
                            .collect::<Vec<_>>();
                        debug!(nodes = ?online, "mesh state updated");
                    }
                    Ok(MeshRuntimeEvent::Clipboard(item)) => {
                        info!(origin = %item.origin_node, sha256 = %item.sha256, "clipboard item");
                    }
                    Ok(MeshRuntimeEvent::Transfer(record)) => {
                        info!(
                            transfer = %record.id,
                            file = %record.filename,
                            status = ?record.status,
                            "file transfer update"
                        );
                    }
                    Ok(MeshRuntimeEvent::Audit(event)) => {
                        info!(
                            node = %event.node_id,
                            source = ?event.source,
                            severity = ?event.severity,
                            "audit: {}",
                            event.command_or_summary
                        );
                    }
                    Ok(MeshRuntimeEvent::PtyExit { session_id, exit_code }) => {
                        info!(%session_id, ?exit_code, "pty exited");
                    }
                    Ok(MeshRuntimeEvent::Focus { focused_node_id, kvm_enabled }) => {
                        info!(%focused_node_id, kvm_enabled, "focus changed");
                    }
                    Ok(_) => {}
                    Err(RecvError::Lagged(skipped)) => {
                        warn!(skipped, "event stream lagged");
                    }
                    Err(RecvError::Closed) => break,
                }
            }
        }
    }

    runtime.shutdown();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_cli() {
        let args = parse_args([
            "--name".to_string(),
            "node-b".to_string(),
            "--data-dir".to_string(),
            "/tmp/node-b".to_string(),
            "--control-port".to_string(),
            "31000".to_string(),
            "--input-port".to_string(),
            "31001".to_string(),
            "--join".to_string(),
            "127.0.0.1:29710".to_string(),
            "--code".to_string(),
            "123456".to_string(),
        ])
        .expect("parse");
        assert_eq!(args.name.as_deref(), Some("node-b"));
        assert_eq!(args.control_port, 31000);
        assert_eq!(args.input_port, 31001);
        assert_eq!(args.join, Some(("127.0.0.1".into(), 29710)));
        assert_eq!(args.code.as_deref(), Some("123456"));
    }

    #[test]
    fn rejects_join_without_code() {
        let error = parse_args(["--join".to_string(), "127.0.0.1:29710".to_string()])
            .expect_err("must fail");
        assert!(error.to_string().contains("--code"));
    }

    #[test]
    fn rejects_bad_code() {
        let error = parse_args([
            "--join".to_string(),
            "127.0.0.1:29710".to_string(),
            "--code".to_string(),
            "12ab".to_string(),
        ])
        .expect_err("must fail");
        assert!(error.to_string().contains("six digits"));
    }
}
