//! Remote PTY sessions and generic custom-task supervision.
//!
//! PTY sessions are multi-tab and may be local or forwarded to a peer.  Custom
//! tasks are deliberately generic: a `CustomTaskSpec` supplies the command,
//! working directory, and an optional TCP `watch_port`.  No application names
//! are hard-coded anywhere in this module.

use anyhow::{anyhow, Context, Result};
use base64::Engine;
use chrono::Utc;
use meshdesk_proto::{CustomTaskSpec, CustomTaskStatus, NodeId, PtySessionInfo};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

use crate::config::ConfigStore;

const OUTPUT_LIMIT_BYTES: usize = 64 * 1024;
const OUTPUT_LIMIT_LINES: usize = 500;

/// Events emitted by local PTY sessions.
#[derive(Debug, Clone)]
pub enum PtyEvent {
    Output {
        session_id: String,
        data: Vec<u8>,
        owner: Option<NodeId>,
    },
    Exit {
        session_id: String,
        exit_code: Option<i32>,
        owner: Option<NodeId>,
    },
}

enum SessionIo {
    Pty {
        master: Box<dyn MasterPty + Send>,
        writer: Box<dyn Write + Send>,
    },
    Pipe {
        writer: std::process::ChildStdin,
    },
}

struct LocalSession {
    info: PtySessionInfo,
    io: SessionIo,
    killer: Box<dyn ChildKiller + Send + Sync>,
    owner: Option<NodeId>,
}

enum SessionBacking {
    Local(LocalSession),
    Remote { peer: NodeId, info: PtySessionInfo },
}

/// Owns all PTY tabs for this node (both local and remotely forwarded).
pub struct PtyManager {
    sessions: Mutex<HashMap<String, SessionBacking>>,
    events: UnboundedSender<PtyEvent>,
    local_node_id: NodeId,
}

impl std::fmt::Debug for PtyManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PtyManager")
            .field("sessions", &self.session_infos().len())
            .finish()
    }
}

impl PtyManager {
    pub fn new(local_node_id: NodeId, events: UnboundedSender<PtyEvent>) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            events,
            local_node_id,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, SessionBacking>> {
        self.sessions
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn local_node_id(&self) -> &str {
        &self.local_node_id
    }

    pub fn session_infos(&self) -> Vec<PtySessionInfo> {
        self.lock()
            .values()
            .map(|backing| match backing {
                SessionBacking::Local(session) => session.info.clone(),
                SessionBacking::Remote { info, .. } => info.clone(),
            })
            .collect()
    }

    pub fn session(&self, session_id: &str) -> Option<PtySessionInfo> {
        self.lock().get(session_id).map(|backing| match backing {
            SessionBacking::Local(session) => session.info.clone(),
            SessionBacking::Remote { info, .. } => info.clone(),
        })
    }

    /// Register a session that lives on a remote peer.
    pub fn register_remote(&self, info: PtySessionInfo, peer: NodeId) {
        self.lock().insert(
            info.session_id.clone(),
            SessionBacking::Remote { peer, info },
        );
    }

    pub fn remote_peer(&self, session_id: &str) -> Option<NodeId> {
        match self.lock().get(session_id) {
            Some(SessionBacking::Remote { peer, .. }) => Some(peer.clone()),
            _ => None,
        }
    }

    pub fn is_local(&self, session_id: &str) -> bool {
        matches!(self.lock().get(session_id), Some(SessionBacking::Local(_)))
    }

    /// Spawn a local PTY.  `owner` is `Some(peer)` when this session was opened
    /// remotely; output/exit events are then routed back to that peer.
    ///
    /// portable-pty is the primary backend.  In restricted sandboxes where
    /// `openpty` is denied (and on unusual headless hosts), a persistent pipe
    /// backend provides the same session semantics.
    pub fn spawn_local(
        &self,
        session_id: &str,
        title: Option<String>,
        cols: u16,
        rows: u16,
        owner: Option<NodeId>,
    ) -> Result<PtySessionInfo> {
        let cols = cols.max(2);
        let rows = rows.max(1);
        let title = title.unwrap_or_else(|| "Terminal".to_string());
        let shells = candidate_shells();
        let mut last_error = None;

        for shell in &shells {
            match spawn_pty_process(shell, cols, rows) {
                Ok((master, writer, killer, reader, child)) => {
                    let pid = child.process_id();
                    let info = self.session_info(session_id, &title, shell, cols, rows);
                    spawn_reader_thread(reader, self.events.clone(), session_id, owner.clone());
                    spawn_wait_thread(child, self.events.clone(), session_id, owner.clone());
                    self.lock().insert(
                        session_id.to_string(),
                        SessionBacking::Local(LocalSession {
                            info: info.clone(),
                            io: SessionIo::Pty { master, writer },
                            killer,
                            owner,
                        }),
                    );
                    tracing::debug!(
                        session_id,
                        shell,
                        pid = pid.unwrap_or_default(),
                        "spawned local PTY"
                    );
                    return Ok(info);
                }
                Err(error) => last_error = Some(error),
            }
        }

        // Fallback: no PTY device available.  Use a persistent shell with
        // pipes; terminal semantics are reduced but input/output still work.
        for shell in &shells {
            match spawn_pipe_process(shell, &self.events, session_id, &owner, cols, rows) {
                Ok((io, killer, pid)) => {
                    let info = self.session_info(session_id, &title, shell, cols, rows);
                    self.lock().insert(
                        session_id.to_string(),
                        SessionBacking::Local(LocalSession {
                            info: info.clone(),
                            io,
                            killer,
                            owner,
                        }),
                    );
                    tracing::debug!(
                        session_id,
                        shell,
                        pid,
                        "spawned local pipe-backed terminal (openpty unavailable)"
                    );
                    return Ok(info);
                }
                Err(error) => last_error = Some(error),
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("no usable shell found")))
    }

    fn session_info(
        &self,
        session_id: &str,
        title: &str,
        shell: &str,
        cols: u16,
        rows: u16,
    ) -> PtySessionInfo {
        PtySessionInfo {
            session_id: session_id.to_string(),
            node_id: self.local_node_id.clone(),
            title: title.to_string(),
            shell: shell.to_string(),
            cols,
            rows,
            created_at: Utc::now().to_rfc3339(),
            alive: true,
        }
    }

    pub fn write_local(&self, session_id: &str, data: &[u8]) -> Result<()> {
        let mut guard = self.lock();
        let Some(SessionBacking::Local(session)) = guard.get_mut(session_id) else {
            return Err(anyhow!("PTY session {session_id} is not local"));
        };
        match &mut session.io {
            SessionIo::Pty { writer, .. } => {
                writer
                    .write_all(data)
                    .with_context(|| format!("write PTY session {session_id}"))?;
                writer.flush().ok();
            }
            SessionIo::Pipe { writer } => {
                writer
                    .write_all(data)
                    .with_context(|| format!("write pipe session {session_id}"))?;
                writer.flush().ok();
            }
        }
        Ok(())
    }

    pub fn resize_local(&self, session_id: &str, cols: u16, rows: u16) -> Result<()> {
        let mut guard = self.lock();
        let Some(SessionBacking::Local(session)) = guard.get_mut(session_id) else {
            return Err(anyhow!("PTY session {session_id} is not local"));
        };
        if let SessionIo::Pty { master, .. } = &session.io {
            master
                .resize(PtySize {
                    rows: rows.max(1),
                    cols: cols.max(2),
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .with_context(|| format!("resize PTY session {session_id}"))?;
        }
        session.info.cols = cols.max(2);
        session.info.rows = rows.max(1);
        Ok(())
    }

    /// Remove and terminate a local session.  Returns `true` if it was local.
    pub fn close(&self, session_id: &str) -> bool {
        let removed = self.lock().remove(session_id);
        match removed {
            Some(SessionBacking::Local(mut session)) => {
                session.info.alive = false;
                let _ = session.killer.kill();
                true
            }
            Some(SessionBacking::Remote { .. }) | None => false,
        }
    }

    /// Close a local session only when it was opened by `peer`.
    pub fn close_owned_by(&self, session_id: &str, peer: &str) -> bool {
        let should_close = match self.lock().get(session_id) {
            Some(SessionBacking::Local(session)) => session.owner.as_deref() == Some(peer),
            _ => false,
        };
        if should_close {
            self.close(session_id);
        }
        should_close
    }

    /// Remove a remote-session registration only when it is hosted on `peer`.
    pub fn close_remote_session(&self, session_id: &str, peer: &str) -> bool {
        let mut guard = self.lock();
        let matches_peer = matches!(
            guard.get(session_id),
            Some(SessionBacking::Remote { peer: p, .. }) if p == peer
        );
        if matches_peer {
            guard.remove(session_id);
        }
        matches_peer
    }

    /// Clean up all sessions associated with a disconnected `peer`: kills local
    /// shells owned by `peer` and removes remote session tabs hosted on `peer`.
    /// Returns session IDs of removed remote tabs so UI can emit exit events.
    pub fn close_all_for_peer(&self, peer: &str) -> Vec<String> {
        let mut local_ids = Vec::new();
        let mut remote_ids = Vec::new();
        {
            let guard = self.lock();
            for (id, backing) in guard.iter() {
                match backing {
                    SessionBacking::Local(session) if session.owner.as_deref() == Some(peer) => {
                        local_ids.push(id.clone());
                    }
                    SessionBacking::Remote { peer: p, .. } if p == peer => {
                        remote_ids.push(id.clone());
                    }
                    _ => {}
                }
            }
        }
        for id in local_ids {
            self.close(&id);
        }
        for id in &remote_ids {
            self.close(id);
        }
        remote_ids
    }

    pub fn shutdown(&self) {
        let sessions: Vec<String> = self.lock().keys().cloned().collect();
        for session_id in sessions {
            self.close(&session_id);
        }
    }
}

fn spawn_reader_thread(
    mut reader: Box<dyn Read + Send>,
    events: UnboundedSender<PtyEvent>,
    session_id: &str,
    owner: Option<NodeId>,
) {
    let output_id = session_id.to_string();
    std::thread::Builder::new()
        .name("meshdesk-pty-read".into())
        .spawn(move || {
            let mut buffer = [0u8; 8192];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        if events
                            .send(PtyEvent::Output {
                                session_id: output_id.clone(),
                                data: buffer[..n].to_vec(),
                                owner: owner.clone(),
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        })
        .ok();
}

fn spawn_wait_thread(
    mut child: Box<dyn portable_pty::Child + Send + Sync>,
    events: UnboundedSender<PtyEvent>,
    session_id: &str,
    owner: Option<NodeId>,
) {
    let exit_id = session_id.to_string();
    std::thread::Builder::new()
        .name("meshdesk-pty-wait".into())
        .spawn(move || {
            let code = child.wait().ok().map(|status| status.exit_code() as i32);
            let _ = events.send(PtyEvent::Exit {
                session_id: exit_id,
                exit_code: code,
                owner,
            });
        })
        .ok();
}

#[derive(Debug)]
struct PipeKiller {
    pid: u32,
}

impl ChildKiller for PipeKiller {
    fn kill(&mut self) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            let status = std::process::Command::new("kill")
                .arg("-TERM")
                .arg(self.pid.to_string())
                .status()?;
            if status.success() {
                Ok(())
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    format!("kill {} failed", self.pid),
                ))
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let pid = self.pid.to_string();
            let status = std::process::Command::new("taskkill")
                .creation_flags(0x0800_0000)
                .arg("/PID")
                .arg(pid)
                .arg("/F")
                .status()?;
            if status.success() {
                Ok(())
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    format!("taskkill {} failed", self.pid),
                ))
            }
        }
    }

    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        Box::new(Self { pid: self.pid })
    }
}

fn spawn_pipe_process(
    shell: &str,
    events: &UnboundedSender<PtyEvent>,
    session_id: &str,
    owner: &Option<NodeId>,
    _cols: u16,
    _rows: u16,
) -> Result<(SessionIo, Box<dyn ChildKiller + Send + Sync>, u32)> {
    let mut command = std::process::Command::new(shell);
    command
        .env("TERM", "xterm-256color")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("spawn pipe-backed shell {shell}"))?;
    let pid = child.id();
    let stdin = child.stdin.take().context("take child stdin")?;
    if let Some(stdout) = child.stdout.take() {
        spawn_reader_thread(Box::new(stdout), events.clone(), session_id, owner.clone());
    }
    if let Some(stderr) = child.stderr.take() {
        spawn_reader_thread(Box::new(stderr), events.clone(), session_id, owner.clone());
    }
    let exit_id = session_id.to_string();
    let exit_owner = owner.clone();
    let events = events.clone();
    std::thread::Builder::new()
        .name("meshdesk-pipe-wait".into())
        .spawn(move || {
            let code = child.wait().ok().and_then(|status| status.code());
            let _ = events.send(PtyEvent::Exit {
                session_id: exit_id,
                exit_code: code,
                owner: exit_owner,
            });
        })
        .ok();
    Ok((
        SessionIo::Pipe { writer: stdin },
        Box::new(PipeKiller { pid }),
        pid,
    ))
}

fn candidate_shells() -> Vec<String> {
    #[cfg(unix)]
    {
        let mut shells = Vec::new();
        if let Ok(shell) = std::env::var("SHELL") {
            if !shell.trim().is_empty() {
                shells.push(shell);
            }
        }
        for shell in ["/bin/zsh", "/bin/bash", "/bin/sh"] {
            if !shells.iter().any(|existing| existing == shell) && Path::new(shell).exists() {
                shells.push(shell.to_string());
            }
        }
        if shells.is_empty() {
            shells.push("/bin/sh".into());
        }
        shells
    }
    #[cfg(windows)]
    {
        let mut shells = Vec::new();
        if let Ok(shell) = std::env::var("COMSPEC") {
            if !shell.trim().is_empty() {
                shells.push(shell);
            }
        }
        if let Ok(shell) = std::env::var("SHELL") {
            if !shell.trim().is_empty() && !shells.contains(&shell) {
                shells.push(shell);
            }
        }
        if shells.is_empty() {
            shells.push("powershell.exe".into());
        }
        shells
    }
}

type SpawnedPty = (
    Box<dyn MasterPty + Send>,
    Box<dyn Write + Send>,
    Box<dyn ChildKiller + Send + Sync>,
    Box<dyn Read + Send>,
    Box<dyn portable_pty::Child + Send + Sync>,
);

fn spawn_pty_process(shell: &str, cols: u16, rows: u16) -> Result<SpawnedPty> {
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: rows.max(1),
            cols: cols.max(2),
            pixel_width: 0,
            pixel_height: 0,
        })
        .context("open PTY")?;
    let mut command = CommandBuilder::new(shell);
    #[cfg(unix)]
    {
        command.arg("-i");
    }
    #[cfg(windows)]
    {
        let lower = shell.to_ascii_lowercase();
        if lower.contains("powershell") || lower.contains("pwsh") {
            command.arg("-NoLogo");
            command.arg("-NoExit");
        }
    }
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    let child = pair
        .slave
        .spawn_command(command)
        .with_context(|| format!("spawn shell {shell}"))?;
    let killer = child.clone_killer();
    let reader = pair.master.try_clone_reader().context("clone PTY reader")?;
    let writer = pair.master.take_writer().context("take PTY writer")?;
    drop(pair.slave);
    Ok((pair.master, writer, killer, reader, child))
}

// ---------------------------------------------------------------------------
// Generic custom tasks
// ---------------------------------------------------------------------------

struct TaskRuntime {
    status: CustomTaskStatus,
    output: VecDeque<String>,
    output_bytes: usize,
    stop_tx: Option<tokio::sync::oneshot::Sender<()>>,
}

/// Supervises arbitrary commands described by `CustomTaskSpec`.
pub struct TaskManager {
    config: Arc<ConfigStore>,
    tasks: Arc<Mutex<HashMap<String, TaskRuntime>>>,
}

impl std::fmt::Debug for TaskManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TaskManager").finish()
    }
}

impl TaskManager {
    pub fn new(config: Arc<ConfigStore>) -> Self {
        Self {
            config,
            tasks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, TaskRuntime>> {
        self.tasks
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn status_of(&self, spec: &CustomTaskSpec) -> Result<CustomTaskStatus> {
        let (mut status, output) = {
            let guard = self.lock();
            let entry = guard
                .get(&spec.id)
                .ok_or_else(|| anyhow!("custom task {} is not running", spec.id))?;
            (
                entry.status.clone(),
                entry.output.iter().cloned().collect::<Vec<_>>().join("\n"),
            )
        };
        status.recent_output = output;
        if let Some(port) = spec.watch_port {
            status.port_open = Some(port_open(port));
        }
        Ok(status)
    }

    pub fn statuses(&self) -> BTreeMap<String, CustomTaskStatus> {
        let mut result = BTreeMap::new();
        for spec in self.config.custom_tasks() {
            let status = self.status_of(&spec).unwrap_or_else(|_| CustomTaskStatus {
                task_id: spec.id.clone(),
                running: false,
                pid: None,
                port_open: spec.watch_port.map(port_open),
                last_exit_code: None,
                recent_output: String::new(),
            });
            result.insert(spec.id.clone(), status);
        }
        result
    }

    pub fn run(&self, task_id: &str) -> Result<CustomTaskStatus> {
        let spec = self
            .config
            .custom_task(task_id)
            .ok_or_else(|| anyhow!("custom task {task_id} not found"))?;

        let already_running = {
            let guard = self.lock();
            guard
                .get(task_id)
                .map(|entry| entry.status.running)
                .unwrap_or(false)
        };
        if already_running {
            return self.status_of(&spec);
        }

        let cwd = if spec.cwd.trim().is_empty() {
            std::env::current_dir().context("resolve current directory")?
        } else {
            Path::new(&spec.cwd).to_path_buf()
        };
        if !cwd.is_dir() {
            return Err(anyhow!(
                "working directory {} does not exist for task {}",
                cwd.display(),
                spec.id
            ));
        }

        let mut command = build_task_command(&spec.command);
        command
            .current_dir(&cwd)
            .env("MESHDESK_TASK_ID", &spec.id)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);

        let mut child = command
            .spawn()
            .with_context(|| format!("spawn custom task {}", spec.id))?;
        let pid = child.id();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();

        {
            let mut guard = self.lock();
            guard.insert(
                task_id.to_string(),
                TaskRuntime {
                    status: CustomTaskStatus {
                        task_id: task_id.to_string(),
                        running: true,
                        pid,
                        port_open: spec.watch_port.map(port_open),
                        last_exit_code: None,
                        recent_output: String::new(),
                    },
                    output: VecDeque::new(),
                    output_bytes: 0,
                    stop_tx: Some(stop_tx),
                },
            );
        }

        if let Some(stdout) = child.stdout.take() {
            let tasks = self.tasks.clone();
            let id = task_id.to_string();
            tokio::spawn(async move {
                use tokio::io::AsyncBufReadExt;
                let mut lines = tokio::io::BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    append_output(&tasks, &id, line);
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            let tasks = self.tasks.clone();
            let id = task_id.to_string();
            tokio::spawn(async move {
                use tokio::io::AsyncBufReadExt;
                let mut lines = tokio::io::BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    append_output(&tasks, &id, format!("[stderr] {line}"));
                }
            });
        }

        let tasks = self.tasks.clone();
        let id = task_id.to_string();
        let watch_port = spec.watch_port;
        tokio::spawn(async move {
            let mut child = child;
            let mut stop_rx = stop_rx;
            let mut last_port = watch_port.map(port_open);
            loop {
                match tokio::time::timeout(Duration::from_millis(300), child.wait()).await {
                    Ok(Ok(status)) => {
                        finish_task(&tasks, &id, status.code(), watch_port);
                        break;
                    }
                    Ok(Err(_)) => {
                        finish_task(&tasks, &id, None, watch_port);
                        break;
                    }
                    Err(_) => {
                        if !matches!(
                            stop_rx.try_recv(),
                            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
                        ) {
                            let _ = child.start_kill();
                            let status = child.wait().await.ok();
                            finish_task(
                                &tasks,
                                &id,
                                status.and_then(|status| status.code()),
                                watch_port,
                            );
                            break;
                        }
                        if let Some(port) = watch_port {
                            let open = port_open(port);
                            if last_port != Some(open) {
                                last_port = Some(open);
                                let mut guard =
                                    tasks.lock().unwrap_or_else(|poison| poison.into_inner());
                                if let Some(entry) = guard.get_mut(&id) {
                                    entry.status.port_open = Some(open);
                                }
                            }
                        }
                    }
                }
            }
        });

        self.status_of(&spec)
    }

    pub async fn stop(&self, task_id: &str) -> Result<CustomTaskStatus> {
        let spec = self
            .config
            .custom_task(task_id)
            .ok_or_else(|| anyhow!("custom task {task_id} not found"))?;
        let stop_tx = {
            let mut guard = self.lock();
            let entry = guard
                .get_mut(task_id)
                .ok_or_else(|| anyhow!("custom task {task_id} is not running"))?;
            entry.stop_tx.take()
        };
        if let Some(tx) = stop_tx {
            let _ = tx.send(());
        }
        for _ in 0..30 {
            if let Ok(status) = self.status_of(&spec) {
                if !status.running {
                    return Ok(status);
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.status_of(&spec)
    }

    pub fn remove(&self, task_id: &str) {
        if let Some(entry) = self.lock().remove(task_id) {
            if let Some(tx) = entry.stop_tx {
                let _ = tx.send(());
            }
        }
    }

    pub fn shutdown(&self) {
        let mut guard = self.lock();
        for entry in guard.values_mut() {
            if let Some(tx) = entry.stop_tx.take() {
                let _ = tx.send(());
            }
        }
    }
}

fn build_task_command(command_line: &str) -> tokio::process::Command {
    #[cfg(unix)]
    {
        let mut command = tokio::process::Command::new("sh");
        command.arg("-c").arg(command_line);
        command
    }
    #[cfg(windows)]
    {
        let mut command = tokio::process::Command::new("cmd");
        command.creation_flags(0x0800_0000);
        command.arg("/C").arg(command_line);
        command
    }
}

fn append_output(tasks: &Arc<Mutex<HashMap<String, TaskRuntime>>>, task_id: &str, line: String) {
    let mut guard = tasks.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(entry) = guard.get_mut(task_id) {
        entry.output_bytes += line.len() + 1;
        entry.output.push_back(line);
        while entry.output.len() > OUTPUT_LIMIT_LINES || entry.output_bytes > OUTPUT_LIMIT_BYTES {
            if let Some(removed) = entry.output.pop_front() {
                entry.output_bytes = entry.output_bytes.saturating_sub(removed.len() + 1);
            } else {
                break;
            }
        }
        entry.status.recent_output = entry.output.iter().cloned().collect::<Vec<_>>().join("\n");
    }
}

fn finish_task(
    tasks: &Arc<Mutex<HashMap<String, TaskRuntime>>>,
    task_id: &str,
    exit_code: Option<i32>,
    watch_port: Option<u16>,
) {
    let mut guard = tasks.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(entry) = guard.get_mut(task_id) {
        entry.status.running = false;
        entry.status.last_exit_code = exit_code;
        entry.status.port_open = watch_port.map(port_open);
        entry.stop_tx = None;
        entry.status.recent_output = entry.output.iter().cloned().collect::<Vec<_>>().join("\n");
    }
}

/// Check whether a local TCP port is accepting connections.
pub fn port_open(port: u16) -> bool {
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    std::net::TcpStream::connect_timeout(&address, Duration::from_millis(150)).is_ok()
}

/// Decode base64 PTY input, returning a clear error for malformed input.
pub fn decode_input(data_base64: &str) -> Result<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(data_base64)
        .context("decode base64 PTY input")
}

/// Encode PTY output for the wire/event contract.
pub fn encode_output(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

/// Create a new unique session id.
pub fn new_session_id() -> String {
    Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ConfigStore, MeshConfigOptions};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("meshdesk-pty-{tag}-{}", Uuid::new_v4()))
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pty_echo_roundtrip() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let manager = PtyManager::new("local".into(), tx);
        let info = manager
            .spawn_local("s1", Some("test".into()), 80, 24, None)
            .expect("spawn");
        assert_eq!(info.cols, 80);
        manager
            .write_local("s1", b"echo meshdesk_pty_ok\n")
            .expect("write");
        let mut output = Vec::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(250), rx.recv()).await {
                Ok(Some(PtyEvent::Output { data, .. })) => {
                    output.extend_from_slice(&data);
                    if String::from_utf8_lossy(&output).contains("meshdesk_pty_ok") {
                        break;
                    }
                }
                Ok(Some(PtyEvent::Exit { .. })) | Ok(None) => break,
                Err(_) => {}
            }
        }
        assert!(
            String::from_utf8_lossy(&output).contains("meshdesk_pty_ok"),
            "output was {:?}",
            String::from_utf8_lossy(&output)
        );
        manager.close("s1");
        manager.shutdown();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn custom_task_runs_and_stops() {
        let dir = temp_dir("task");
        let config = Arc::new(
            ConfigStore::load(&MeshConfigOptions {
                data_dir: Some(dir.clone()),
                node_name: Some("task-node".into()),
            })
            .expect("config"),
        );
        let spec = CustomTaskSpec {
            id: "t1".into(),
            node_id: "task-node".into(),
            name: "echo".into(),
            cwd: dir.to_string_lossy().to_string(),
            command: "echo meshdesk_task_ok".into(),
            watch_port: None,
        };
        config.upsert_custom_task(spec).expect("save");
        let manager = TaskManager::new(config.clone());
        let status = manager.run("t1").expect("run");
        assert!(status.running || status.last_exit_code == Some(0));
        tokio::time::sleep(Duration::from_millis(600)).await;
        let status = manager
            .status_of(&config.custom_task("t1").expect("spec"))
            .expect("status");
        assert_eq!(status.last_exit_code, Some(0));
        assert!(status.recent_output.contains("meshdesk_task_ok"));
        manager.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }
}
