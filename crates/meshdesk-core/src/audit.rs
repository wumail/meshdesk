//! Unified audit store and cross-platform SSH / PowerShell watchers.
//!
//! The audit store is shared by local terminal sessions, file transfers, KVM
//! focus changes, and platform watchers.  Platform probing is deliberately
//! defensive: every external command has a timeout, and permission failures are
//! reported as clean errors instead of panicking.

use anyhow::{anyhow, Result};
use chrono::Utc;
use meshdesk_proto::{AuditEvent, AuditSeverity, AuditSource, NodeId};
use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use uuid::Uuid;

const AUDIT_LIMIT: usize = 500;
const SUMMARY_MAX_CHARS: usize = 240;
const DETAIL_MAX_CHARS: usize = 1024;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(4);

/// Recent SSH/sshd state used by telemetry and audit summaries.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlatformAuditState {
    pub sshd_running: Option<bool>,
    pub active_ssh_sessions: u32,
}

/// Ring buffer of the most recent audit events.
#[derive(Debug)]
pub struct AuditStore {
    events: Mutex<VecDeque<AuditEvent>>,
    capacity: usize,
}

impl Default for AuditStore {
    fn default() -> Self {
        Self::new(AUDIT_LIMIT)
    }
}

impl AuditStore {
    pub fn new(capacity: usize) -> Self {
        Self {
            events: Mutex::new(VecDeque::new()),
            capacity: capacity.max(1),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<AuditEvent>> {
        self.events
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Insert an event, ignoring duplicate ids and noisy self-probe PowerShell
    /// module logs, clamping oversized strings, and trimming the oldest events.
    pub fn add(&self, mut event: AuditEvent) {
        if event.source == AuditSource::PowerShell
            && (is_noisy_powershell_event(&event.command_or_summary)
                || event
                    .detail
                    .as_deref()
                    .is_some_and(is_noisy_powershell_event))
        {
            return;
        }
        event.command_or_summary = truncate(&event.command_or_summary, SUMMARY_MAX_CHARS);
        event.detail = event.detail.map(|d| truncate(&d, DETAIL_MAX_CHARS));
        let mut events = self.lock();
        if events.iter().any(|existing| existing.id == event.id) {
            return;
        }
        events.push_back(event);
        while events.len() > self.capacity {
            events.pop_front();
        }
    }

    /// Return newest-first events, optionally filtered by node and source.
    pub fn query(
        &self,
        node_id: Option<&str>,
        source: Option<AuditSource>,
        limit: Option<usize>,
    ) -> Vec<AuditEvent> {
        let limit = limit.unwrap_or(self.capacity);
        if limit == 0 {
            return Vec::new();
        }
        let events = self.lock();
        events
            .iter()
            .rev()
            .filter(|event| node_id.map(|node| event.node_id == node).unwrap_or(true))
            .filter(|event| source.map(|source| event.source == source).unwrap_or(true))
            .take(limit)
            .cloned()
            .collect()
    }

    pub fn clear(&self) {
        self.lock().clear();
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Build a fully-populated audit event.
#[allow(clippy::too_many_arguments)]
pub fn make_event(
    node_id: impl Into<NodeId>,
    node_name: impl Into<String>,
    source: AuditSource,
    severity: AuditSeverity,
    actor: impl Into<String>,
    summary: impl Into<String>,
    detail: Option<String>,
    exit_code: Option<i32>,
    duration_ms: Option<u64>,
) -> AuditEvent {
    AuditEvent {
        id: Uuid::new_v4().to_string(),
        timestamp: Utc::now().to_rfc3339(),
        node_id: node_id.into(),
        node_name: node_name.into(),
        source,
        severity,
        actor: actor.into(),
        command_or_summary: summary.into(),
        detail,
        exit_code,
        duration_ms,
    }
}

struct CommandOutput {
    success: bool,
    stdout: String,
    stderr: String,
}

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

async fn run_command(program: &str, args: &[&str]) -> Option<CommandOutput> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(target_os = "windows")]
    command.creation_flags(CREATE_NO_WINDOW);
    match tokio::time::timeout(COMMAND_TIMEOUT, command.output()).await {
        Ok(Ok(output)) => Some(CommandOutput {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }),
        _ => None,
    }
}

#[cfg(target_os = "windows")]
async fn run_powershell(script: &str) -> Option<CommandOutput> {
    let utf8_script = format!(
        "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); $OutputEncoding = [Console]::OutputEncoding; {script}"
    );
    run_command(
        "powershell",
        &[
            "-WindowStyle",
            "Hidden",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &utf8_script,
        ],
    )
    .await
}

/// Probe sshd and established SSH sessions for the current platform.
pub async fn detect_platform_state() -> PlatformAuditState {
    #[cfg(target_os = "macos")]
    {
        let sshd = run_command("pgrep", &["-x", "sshd"]).await;
        let sshd_running = sshd.map(|output| output.success);
        let sessions = run_command("lsof", &["-nP", "-iTCP:22", "-sTCP:ESTABLISHED"])
            .await
            .map(|output| count_lines(&output.stdout).saturating_sub(1) as u32)
            .unwrap_or(0);
        PlatformAuditState {
            sshd_running,
            active_ssh_sessions: sessions,
        }
    }
    #[cfg(target_os = "linux")]
    {
        let sshd = run_command("systemctl", &["is-active", "sshd"]).await;
        let sshd_running = match sshd {
            Some(output) => Some(output.stdout.trim() == "active"),
            None => run_command("pgrep", &["-x", "sshd"])
                .await
                .map(|output| output.success),
        };
        let sessions = match run_command("ss", &["-Htn", "state", "established", "( sport = :22 )"]).await {
            Some(output) => count_lines(&output.stdout) as u32,
            None => run_command("who", &[])
                .await
                .map(|output| {
                    output
                        .stdout
                        .lines()
                        .filter(|line| line.contains("ssh"))
                        .count() as u32
                })
                .unwrap_or(0),
        };
        PlatformAuditState {
            sshd_running,
            active_ssh_sessions: sessions,
        }
    }
    #[cfg(target_os = "windows")]
    {
        let combined = run_powershell(
            "$s = (Get-Service sshd -ErrorAction SilentlyContinue).Status; $c = @(Get-NetTCPConnection -LocalPort 22 -State Established -ErrorAction SilentlyContinue).Count; Write-Output \"$s|$c\"",
        )
        .await;
        if let Some(output) = combined.filter(|o| o.success) {
            let line = output.stdout.trim();
            let (status_part, count_part) = line.split_once('|').unwrap_or((line, "0"));
            let sshd_running = if status_part.trim().is_empty() {
                None
            } else {
                Some(status_part.trim().eq_ignore_ascii_case("Running"))
            };
            let active_ssh_sessions = count_part.trim().parse::<u32>().unwrap_or(0);
            PlatformAuditState {
                sshd_running,
                active_ssh_sessions,
            }
        } else {
            PlatformAuditState::default()
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        PlatformAuditState::default()
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn count_lines(text: &str) -> usize {
    text.lines().filter(|line| !line.trim().is_empty()).count()
}

/// Collect recent OS SSH/PowerShell log entries.  Commands that fail because of
/// permissions or unavailable logging systems simply yield an empty list.
pub async fn collect_recent_events(node_id: &str, node_name: &str) -> Vec<AuditEvent> {
    #[cfg(target_os = "macos")]
    {
        let output = run_command(
            "log",
            &[
                "show",
                "--last",
                "30s",
                "--style",
                "compact",
                "--predicate",
                "process == \"sshd\" OR process == \"sshd-session\"",
            ],
        )
        .await;
        let Some(output) = output.filter(|output| output.success) else {
            return Vec::new();
        };
        parse_log_lines(&output.stdout, node_id, node_name, AuditSource::OpenSsh)
    }
    #[cfg(target_os = "linux")]
    {
        let output = run_command(
            "journalctl",
            &[
                "-u",
                "ssh",
                "-u",
                "sshd",
                "--since",
                "-30s",
                "-o",
                "cat",
                "--no-pager",
            ],
        )
        .await;
        let Some(output) = output.filter(|output| output.success) else {
            return Vec::new();
        };
        parse_log_lines(&output.stdout, node_id, node_name, AuditSource::OpenSsh)
    }
    #[cfg(target_os = "windows")]
    {
        let mut events = Vec::new();
        let openssh = run_powershell(
            "Get-WinEvent -FilterHashtable @{LogName='OpenSSH/Operational'; StartTime=(Get-Date).AddSeconds(-30)} -MaxEvents 10 -ErrorAction SilentlyContinue | ForEach-Object { $_.TimeCreated.ToString('o') + '|' + ($_.Message -replace \"`r?`n\", ' ') }",
        )
        .await;
        if let Some(output) = openssh.filter(|output| output.success) {
            events.extend(parse_pipe_events(
                &output.stdout,
                node_id,
                node_name,
                AuditSource::OpenSsh,
            ));
        }
        let powershell = run_powershell(
            "Get-WinEvent -FilterHashtable @{LogName='Microsoft-Windows-PowerShell/Operational'; Id=4104; StartTime=(Get-Date).AddSeconds(-30)} -MaxEvents 10 -ErrorAction SilentlyContinue | ForEach-Object { $_.TimeCreated.ToString('o') + '|' + ($_.Message -replace \"`r?`n\", ' ') }",
        )
        .await;
        if let Some(output) = powershell.filter(|output| output.success) {
            events.extend(parse_pipe_events(
                &output.stdout,
                node_id,
                node_name,
                AuditSource::PowerShell,
            ));
        }
        events
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = (node_id, node_name);
        Vec::new()
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn parse_log_lines(
    text: &str,
    node_id: &str,
    node_name: &str,
    source: AuditSource,
) -> Vec<AuditEvent> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| !line.starts_with("Timestamp"))
        .take(25)
        .map(|line| {
            let summary = truncate(line, SUMMARY_MAX_CHARS);
            make_event(
                node_id,
                node_name,
                source,
                AuditSeverity::Info,
                "os-watcher",
                summary,
                Some(truncate(line, DETAIL_MAX_CHARS)),
                None,
                None,
            )
        })
        .collect()
}

/// Returns true when a PowerShell 4104 scriptblock log is MeshDesk's own
/// watcher/probe or Windows internal CDXML cmdlet boilerplate rather than user activity.
pub fn is_noisy_powershell_event(message: &str) -> bool {
    const NOISE_PATTERNS: &[&str] = &[
        "__cmdletization_",
        "ObjectModelWrapper",
        "Export-ModuleMember",
        "MSFT_Net",
        "Get-WinEvent -FilterHashtable",
        "OpenSSH/Operational",
        "Microsoft-Windows-PowerShell/Operational",
        "Get-NetTCPConnection -LocalPort 22",
        "Get-Service sshd",
        "[Console]::OutputEncoding = [System.Text.UTF8Encoding]",
        "gwmi win32_process",
        "$global:?",
    ];
    NOISE_PATTERNS.iter().any(|needle| message.contains(needle))
}

#[cfg(target_os = "windows")]
fn parse_pipe_events(
    text: &str,
    node_id: &str,
    node_name: &str,
    source: AuditSource,
) -> Vec<AuditEvent> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter_map(|line| {
            let (timestamp, message) = line.split_once('|').unwrap_or(("", line));
            if source == AuditSource::PowerShell && is_noisy_powershell_event(message) {
                return None;
            }
            let mut event = make_event(
                node_id,
                node_name,
                source,
                AuditSeverity::Info,
                "os-watcher",
                truncate(message, SUMMARY_MAX_CHARS),
                Some(truncate(message, DETAIL_MAX_CHARS)),
                None,
                None,
            );
            if !timestamp.is_empty() {
                event.timestamp = timestamp.to_string();
            }
            Some(event)
        })
        .take(25)
        .collect()
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut result: String = text.chars().take(max).collect();
        result.push('…');
        result
    }
}

/// Spawn the background platform watcher.  New events are added to `store` and
/// passed to `emit` (which broadcasts them to peers and UI subscribers).
/// Skips OS log subprocess polling while `lightweight` is enabled.
pub fn spawn_watcher<F>(
    store: Arc<AuditStore>,
    node_id: String,
    node_name: String,
    lightweight: Arc<AtomicBool>,
    mut shutdown: watch::Receiver<bool>,
    emit: F,
) -> tokio::task::JoinHandle<()>
where
    F: Fn(AuditEvent) + Send + Sync + 'static,
{
    tokio::spawn(async move {
        let mut seen: HashSet<String> = HashSet::new();
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        interval.tick().await; // consume the immediate tick
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                _ = interval.tick() => {
                    if lightweight.load(Ordering::Relaxed) {
                        continue;
                    }
                    let events = collect_recent_events(&node_id, &node_name).await;
                    for event in events {
                        let key = format!("{}|{}", event.timestamp, event.command_or_summary);
                        if !seen.insert(key) {
                            continue;
                        }
                        if seen.len() > 2000 {
                            seen.clear();
                        }
                        store.add(event.clone());
                        emit(event);
                    }
                }
            }
        }
    })
}

/// Enable or disable the local sshd service.  Returns a clear permission error
/// when the process is not elevated.
pub async fn toggle_local_sshd(enable: bool) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        let action = if enable {
            "Start-Service sshd"
        } else {
            "Stop-Service sshd"
        };
        let output = run_powershell(action)
            .await
            .ok_or_else(|| anyhow!("PowerShell is unavailable; cannot toggle sshd"))?;
        if output.success {
            Ok(())
        } else {
            Err(anyhow!(
                "failed to {} sshd (administrator privileges required): {}",
                if enable { "start" } else { "stop" },
                output.stderr.trim()
            ))
        }
    }
    #[cfg(target_os = "macos")]
    {
        let attempts: Vec<(&str, Vec<&str>)> = if enable {
            vec![
                (
                    "launchctl",
                    vec![
                        "bootstrap",
                        "system",
                        "/System/Library/LaunchDaemons/ssh.plist",
                    ],
                ),
                (
                    "sudo",
                    vec![
                        "-n",
                        "launchctl",
                        "bootstrap",
                        "system",
                        "/System/Library/LaunchDaemons/ssh.plist",
                    ],
                ),
            ]
        } else {
            vec![
                ("launchctl", vec!["bootout", "system/com.openssh.sshd"]),
                (
                    "sudo",
                    vec!["-n", "launchctl", "bootout", "system/com.openssh.sshd"],
                ),
            ]
        };
        let mut last_error = String::new();
        for (program, args) in attempts {
            if let Some(output) = run_command(program, &args).await {
                if output.success {
                    return Ok(());
                }
                last_error = if output.stderr.trim().is_empty() {
                    output.stdout.trim().to_string()
                } else {
                    output.stderr.trim().to_string()
                };
            }
        }
        Err(anyhow!(
            "failed to {} sshd on macOS; administrator privileges are required (sudo/launchctl): {}",
            if enable { "start" } else { "stop" },
            last_error
        ))
    }
    #[cfg(target_os = "linux")]
    {
        let units = if enable {
            ["start", "sshd"]
        } else {
            ["stop", "sshd"]
        };
        let mut last_error = String::new();
        for unit in ["sshd", "ssh"] {
            if let Some(output) = run_command("systemctl", &[units[0], unit]).await {
                if output.success {
                    return Ok(());
                }
                last_error = output.stderr.trim().to_string();
            }
        }
        Err(anyhow!(
            "failed to {} sshd; root privileges are required (systemctl {} sshd): {}",
            units[0],
            units[0],
            last_error
        ))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        let _ = enable;
        Err(anyhow!("sshd control is not supported on this platform"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_filters_and_caps_events() {
        let store = AuditStore::new(3);
        for index in 0..5 {
            store.add(make_event(
                format!("node-{}", index % 2),
                "n",
                AuditSource::System,
                AuditSeverity::Info,
                "test",
                format!("event {index}"),
                None,
                None,
                None,
            ));
        }
        assert_eq!(store.len(), 3);
        let all = store.query(None, None, None);
        assert_eq!(all.len(), 3);
        assert!(all[0].command_or_summary.contains("event 4"));
        let filtered = store.query(Some("node-0"), Some(AuditSource::System), Some(10));
        assert_eq!(filtered.len(), 2);
        store.clear();
        assert!(store.is_empty());
    }

    #[test]
    fn truncation_is_unicode_safe() {
        let text = "é".repeat(300);
        let shortened = truncate(&text, 10);
        assert_eq!(shortened.chars().count(), 11);
    }

    #[test]
    fn filters_noisy_powershell_self_probes_and_clamps_detail() {
        let store = AuditStore::new(10);
        store.add(make_event(
            "win",
            "WinPC",
            AuditSource::PowerShell,
            AuditSeverity::Info,
            "os-watcher",
            "Get-WinEvent -FilterHashtable @{LogName='Microsoft-Windows-PowerShell/Operational'}",
            Some("__cmdletization_BindCommonParameters MSFT_NetUDPEndpoint".into()),
            None,
            None,
        ));
        assert!(store.is_empty(), "noisy PowerShell self-probe must be dropped");

        let huge_detail = "x".repeat(5000);
        store.add(make_event(
            "win",
            "WinPC",
            AuditSource::PowerShell,
            AuditSeverity::Info,
            "os-watcher",
            "git status",
            Some(huge_detail),
            None,
            None,
        ));
        let items = store.query(None, None, None);
        assert_eq!(items.len(), 1);
        assert!(items[0].detail.as_ref().unwrap().chars().count() <= DETAIL_MAX_CHARS + 1);
    }
}
