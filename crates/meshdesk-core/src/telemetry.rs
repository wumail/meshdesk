//! Host telemetry: CPU, memory, disk, uptime, and GPU auto-detection.

use chrono::Utc;
use meshdesk_proto::{GpuStats, HostTelemetry, NodeId};
#[cfg(not(target_os = "macos"))]
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use sysinfo::{
    get_current_pid, CpuRefreshKind, Disks, MemoryRefreshKind, ProcessRefreshKind,
    ProcessesToUpdate, RefreshKind, System,
};

use crate::audit::PlatformAuditState;

/// Stateful collector (sysinfo requires a persistent `System` for CPU deltas).
#[derive(Debug)]
pub struct TelemetryCollector {
    system: System,
    disks: Disks,
    last_gpus: Vec<GpuStats>,
}

impl Default for TelemetryCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetryCollector {
    pub fn new() -> Self {
        let refresh = RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::everything())
            .with_memory(MemoryRefreshKind::everything());
        let mut system = System::new_with_specifics(refresh);
        system.refresh_cpu_usage();
        let disks = Disks::new_with_refreshed_list();
        Self {
            system,
            disks,
            last_gpus: Vec::new(),
        }
    }

    /// Collect a fresh snapshot for this node.
    pub fn collect(&mut self, node_id: &NodeId, platform: PlatformAuditState) -> HostTelemetry {
        self.collect_with_options(node_id, platform, true)
    }

    /// Collect a snapshot, optionally skipping expensive GPU subprocess probes.
    pub fn collect_with_options(
        &mut self,
        node_id: &NodeId,
        platform: PlatformAuditState,
        probe_gpu: bool,
    ) -> HostTelemetry {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.disks.refresh(true);

        let cpu_pct = self.system.global_cpu_usage();
        let mem_total_mb = self.system.total_memory() / (1024 * 1024);
        let mem_used_mb = self.system.used_memory() / (1024 * 1024);
        if probe_gpu || self.last_gpus.is_empty() {
            self.last_gpus = detect_gpus();
        }

        let (disk_used_gb, disk_total_gb) = self.disk_usage();
        HostTelemetry {
            node_id: node_id.clone(),
            cpu_pct,
            mem_used_mb,
            mem_total_mb,
            disk_used_gb,
            disk_total_gb,
            gpus: self.last_gpus.clone(),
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

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Detect NVIDIA GPUs via `nvidia-smi`, and label Apple Silicon GPUs on macOS.
pub fn detect_gpus() -> Vec<GpuStats> {
    let mut gpus = Vec::new();

    #[cfg(not(target_os = "macos"))]
    {
        let mut cmd = Command::new("nvidia-smi");
        cmd.args([
            "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu",
            "--format=csv,noheader,nounits",
        ]);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        if let Ok(output) = cmd.output() {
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

/// Physical memory footprint (MiB) of the current MeshDesk process.
///
/// On macOS this reads `rusage_info_v4::ri_phys_footprint`, matching Activity
/// Monitor instead of raw RSS (which double-counts shared OS frameworks).
pub fn current_process_rss_mb() -> f64 {
    #[cfg(target_os = "macos")]
    {
        let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
        let rc = unsafe {
            libc::proc_pid_rusage(
                libc::getpid(),
                libc::RUSAGE_INFO_V4,
                (&mut info as *mut libc::rusage_info_v4).cast::<libc::rusage_info_t>(),
            )
        };
        if rc == 0 && info.ri_phys_footprint > 0 {
            return info.ri_phys_footprint as f64 / (1024.0 * 1024.0);
        }
    }

    static SYS: OnceLock<Mutex<System>> = OnceLock::new();
    let Ok(pid) = get_current_pid() else {
        return 0.0;
    };
    let mutex = SYS.get_or_init(|| Mutex::new(System::new()));
    let mut sys = mutex.lock().unwrap_or_else(|poison| poison.into_inner());
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        false,
        ProcessRefreshKind::nothing().with_memory(),
    );
    sys.process(pid)
        .map(|process| process.memory() as f64 / (1024.0 * 1024.0))
        .unwrap_or(0.0)
}

/// Hint the OS allocator to return freed heap pages back to the kernel.
pub fn release_process_memory() {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        unsafe {
            malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }
    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> *mut std::ffi::c_void;
            fn SetProcessWorkingSetSize(
                h_process: *mut std::ffi::c_void,
                dw_minimum_working_set_size: usize,
                dw_maximum_working_set_size: usize,
            ) -> i32;
        }
        unsafe {
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        }
    }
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
        let light = collector.collect_with_options(&"local".to_string(), PlatformAuditState::default(), false);
        assert_eq!(light.node_id, "local");
        release_process_memory();
        assert!(current_process_rss_mb() > 0.0);
        let _ = detect_gpus();
    }
}
