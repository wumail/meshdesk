//! Host telemetry: CPU, memory, disk, uptime, and GPU auto-detection.

use chrono::Utc;
use meshdesk_proto::{GpuStats, HostTelemetry, NodeId};
use std::process::Command;
use sysinfo::{Disks, System};

use crate::audit::PlatformAuditState;

/// Stateful collector (sysinfo requires a persistent `System` for CPU deltas).
#[derive(Debug)]
pub struct TelemetryCollector {
    system: System,
    disks: Disks,
}

impl Default for TelemetryCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetryCollector {
    pub fn new() -> Self {
        let mut system = System::new_all();
        system.refresh_cpu_usage();
        let disks = Disks::new_with_refreshed_list();
        Self { system, disks }
    }

    /// Collect a fresh snapshot for this node.
    pub fn collect(&mut self, node_id: &NodeId, platform: PlatformAuditState) -> HostTelemetry {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.disks.refresh(true);

        let cpu_pct = self.system.global_cpu_usage();
        let mem_total_mb = self.system.total_memory() / (1024 * 1024);
        let mem_used_mb = self.system.used_memory() / (1024 * 1024);

        let (disk_used_gb, disk_total_gb) = self.disk_usage();
        HostTelemetry {
            node_id: node_id.clone(),
            cpu_pct,
            mem_used_mb,
            mem_total_mb,
            disk_used_gb,
            disk_total_gb,
            gpus: detect_gpus(),
            active_ssh_sessions: platform.active_ssh_sessions,
            sshd_running: platform.sshd_running,
            uptime_sec: System::uptime(),
            updated_at: Utc::now().to_rfc3339(),
        }
    }

    fn disk_usage(&self) -> (f32, f32) {
        let root = if cfg!(target_os = "windows") {
            "C:\\"
        } else {
            "/"
        };
        let disk = self
            .disks
            .iter()
            .find(|disk| disk.mount_point().to_string_lossy() == root)
            .or_else(|| self.disks.iter().next());
        match disk {
            Some(disk) => {
                let total = disk.total_space();
                let available = disk.available_space();
                let used = total.saturating_sub(available);
                (
                    used as f32 / (1024.0 * 1024.0 * 1024.0),
                    total as f32 / (1024.0 * 1024.0 * 1024.0),
                )
            }
            None => (0.0, 0.0),
        }
    }
}

/// Detect NVIDIA GPUs via `nvidia-smi`, and label Apple Silicon GPUs on macOS.
pub fn detect_gpus() -> Vec<GpuStats> {
    let mut gpus = Vec::new();

    if let Ok(output) = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu",
            "--format=csv,noheader,nounits",
        ])
        .output()
    {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
                let fields: Vec<&str> = line.split(',').map(str::trim).collect();
                if fields.len() < 4 {
                    continue;
                }
                gpus.push(GpuStats {
                    name: fields[0].to_string(),
                    util_pct: fields[1].parse::<f32>().unwrap_or(0.0),
                    mem_used_mb: fields[2].parse::<u64>().unwrap_or(0),
                    mem_total_mb: fields[3].parse::<u64>().unwrap_or(0),
                    temp_c: fields.get(4).and_then(|value| value.parse::<f32>().ok()),
                });
            }
        }
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        gpus.push(GpuStats {
            name: "Apple Silicon GPU (integrated)".to_string(),
            util_pct: 0.0,
            mem_used_mb: 0,
            mem_total_mb: 0,
            temp_c: None,
        });
    }

    gpus
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_local_telemetry() {
        let mut collector = TelemetryCollector::new();
        let telemetry = collector.collect(&"local".to_string(), PlatformAuditState::default());
        assert_eq!(telemetry.node_id, "local");
        assert!(telemetry.mem_total_mb > 0);
        assert!(!telemetry.updated_at.is_empty());
        assert!(telemetry.cpu_pct >= 0.0);
        let _ = detect_gpus();
    }
}
