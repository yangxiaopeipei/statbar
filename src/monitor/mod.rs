pub mod apps;
pub mod disks;
pub mod history;
pub mod network;
pub mod stats;

use std::path::{Path, PathBuf};

use crate::theme::{BLUE, CORAL, GOLD, MINT, PURPLE};
use apps::{AppEntry, AppSampler, RankMode};
use history::{HistoryStore, SeriesQuery};
use stats::{Snapshot, WindowsStats};

pub const MONITOR_LABELS: [&str; 5] = ["CPU", "MEM", "GPU", "DISK", "NET"];
pub const MONITOR_COLORS: [&str; 5] = [BLUE, PURPLE, GOLD, CORAL, MINT];

pub struct MonitorModule {
    reader: WindowsStats,
    app_sampler: AppSampler,
    pub ranked_apps: Vec<AppEntry>,
    pub apps_loading: bool,
    pub active_gpu: usize,
    pub active_disk: Option<String>,
    pub network: network::NetworkInfo,
    pub latest: Option<Snapshot>,
    pub latest_ts_ms: Option<i64>,
    pub history: HistoryStore,
}

impl MonitorModule {
    pub fn new() -> Self {
        Self {
            reader: WindowsStats::new(),
            app_sampler: AppSampler::new(),
            ranked_apps: Vec::new(),
            apps_loading: false,
            active_gpu: 0,
            active_disk: None,
            network: Default::default(),
            latest: None,
            latest_ts_ms: None,
            history: HistoryStore::new(),
        }
    }

    pub fn load_history_from(&mut self, dir: &Path) {
        self.history.load_from(dir, history::now_unix_ms());
    }

    pub fn save_history_to(&mut self, dir: &Path) {
        let _ = self.history.save_to(dir);
    }

    pub fn save_history_if_due(&mut self, dir: PathBuf) {
        self.history.save_if_due_async(dir);
    }

    #[cfg(test)]
    pub fn push_test_snapshot(&mut self, snap: Snapshot, ts_ms: i64) {
        self.history.push_snapshot(&snap, ts_ms);
        self.latest_ts_ms = Some(ts_ms);
        self.latest = Some(snap);
    }

    /// Returns `true` when a delta-based process list (`CPU` / `DiskIo`) just took its
    /// initial baseline and should be resampled shortly to populate the popup without lag.
    pub fn sample_apps(&mut self, key: &str, prefs: &crate::config::Prefs) -> bool {
        if !prefs.card_visible(key, "processes") {
            self.clear_apps();
            return false;
        }
        let mode = match key {
            "system:CPU" => RankMode::Cpu,
            "system:MEM" => RankMode::Memory,
            "system:DISK" => RankMode::DiskIo,
            _ => return false,
        };
        let needs_delta = matches!(mode, RankMode::Cpu | RankMode::DiskIo) && !self.app_sampler.has_baseline();
        self.ranked_apps = self.app_sampler.sample_top(mode, prefs.process_count(key));
        self.apps_loading = needs_delta && self.ranked_apps.is_empty();
        self.apps_loading
    }

    pub fn clear_apps(&mut self) {
        self.app_sampler.reset();
        self.ranked_apps.clear();
        self.apps_loading = false;
    }

    pub fn set_active_gpu(&mut self, index: usize) {
        let count = self.latest.as_ref().map_or(0, |s| s.gpus.len());
        self.active_gpu = if count == 0 { 0 } else { index.min(count - 1) };
    }

    pub fn select_gpu_by_luid(&mut self, luid: &str) -> bool {
        let Some(index) = self.latest.as_ref().and_then(|s| s.gpus.iter().position(|g| g.luid == luid)) else {
            return false;
        };
        self.active_gpu = index;
        true
    }

    pub fn processor_name(&self) -> &str {
        &self.reader.processor_name
    }

    pub fn gpu_name(&self) -> Option<&str> {
        self.reader.gpu_name.as_deref()
    }

    pub fn core_topology(&self) -> &std::collections::HashMap<usize, (usize, u8)> {
        &self.reader.core_topology
    }

    pub fn sample(&mut self) {
        let next = self.reader.read();
        if let Some(prev) = &self.latest {
            if let Some(selected) = prev.gpus.get(self.active_gpu) {
                self.active_gpu = next.gpus.iter().position(|g| g.luid == selected.luid).unwrap_or(0);
            }
        }
        if self.active_disk.as_ref().is_some_and(|id| !next.disks.iter().any(|d| &d.id == id)) {
            self.active_disk = None;
        }
        let ts_ms = history::now_unix_ms();
        // A missing CPU baseline must not discard valid readings from independent collectors.
        self.history.push_snapshot(&next, ts_ms);
        self.latest_ts_ms = Some(ts_ms);
        self.latest = Some(next);
    }

    pub fn clear_when_paused(&mut self) {
        if self.latest.is_some() { self.reader.pause_disks(); }
        self.active_disk = None;
        self.latest = None;
        self.latest_ts_ms = None;
    }

    pub fn percent_for(&self, key: &str) -> Option<f64> {
        let d = self.latest.as_ref()?;
        match key {
            "system:CPU" => d.cpu,
            "system:MEM" => d.memory_percent(),
            "system:GPU" if d.gpus.is_empty() => d.gpu,
            "system:GPU" => d.gpus.get(self.active_gpu)?.load,
            "system:DISK" => d.primary_volume().and_then(stats::VolumeInfo::used_percent),
            _ => None,
        }
    }

    pub fn reading_for(&self, key: &str) -> String {
        format_percent(self.percent_for(key))
    }

    pub fn network_rates(&self, include_virtual: bool) -> (String, String) {
        match &self.latest {
            Some(d) => (
                format_speed_compact(Some(d.effective_net_up(include_virtual))),
                format_speed_compact(Some(d.effective_net_down(include_virtual))),
            ),
            None => ("—".to_string(), "—".to_string()),
        }
    }

    pub fn series_for_window(&self, window_secs: u64, sample_interval_secs: u64) -> SeriesQuery {
        let now_ms = self.latest_ts_ms.unwrap_or_else(history::now_unix_ms);
        self.history.query(window_secs, now_ms, sample_interval_secs)
    }

    pub fn recorded_span_ms(&self) -> Option<i64> {
        let now_ms = self.latest_ts_ms.unwrap_or_else(history::now_unix_ms);
        self.history.recorded_span_ms(now_ms)
    }
}

pub fn format_percent(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => format!("{:.0}%", x.clamp(0.0, 100.0)),
        _ => "—".to_string(),
    }
}

pub fn format_percent_precise(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => {
            let rounded = (x * 10.0).round() / 10.0;
            if (rounded - rounded.round()).abs() < 0.05 {
                format!("{:.0}%", rounded)
            } else {
                format!("{:.1}%", rounded)
            }
        }
        _ => "—".to_string(),
    }
}

pub fn format_bytes(mut bytes: f64, compact: bool) -> String {
    if !bytes.is_finite() || bytes < 0.0 {
        return "—".to_string();
    }
    let mut level = 0usize;
    while bytes >= 1024.0 && level < 4 {
        bytes /= 1024.0;
        level += 1;
    }
    let unit = if compact {
        ["B", "K", "M", "G", "T"][level]
    } else {
        [" B", " KB", " MB", " GB", " TB"][level]
    };
    if level == 0 || bytes >= 100.0 {
        format!("{:.0}{}", bytes, unit)
    } else {
        let r = (bytes * 10.0).round() / 10.0;
        if (r - r.round()).abs() < 0.05 {
            format!("{:.0}{}", r, unit)
        } else {
            format!("{:.1}{}", r, unit)
        }
    }
}

pub fn format_speed(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => format!("{}/s", format_bytes(x, false)),
        _ => "—".to_string(),
    }
}

pub fn format_speed_compact(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => format!("{}/s", format_bytes(x, false).replace(' ', "")),
        _ => "—".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn formats_percentages_and_bytes() {
        assert_eq!(format_percent(Some(42.4)), "42%");
        assert_eq!(format_percent(None), "—");
        assert_eq!(format_bytes(512.0, false), "512 B");
        assert_eq!(format_bytes(1536.0, false), "1.5 KB");
        assert_eq!(format_speed_compact(Some(2.5 * 1024.0 * 1024.0)), "2.5MB/s");
    }

    #[test]
    fn live_windows_stats_reads_memory_and_drives() {
        let mut reader = WindowsStats::new();
        let snap1 = reader.read();
        assert!(snap1.total_memory > 0.0);
        assert!(snap1.memory > 0.0);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut volumes = snap1.volumes;
        while volumes.is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            volumes = reader.read().volumes;
        }
        assert!(!volumes.is_empty(), "no volume data within 5 seconds");
        assert!(!reader.processor_name.is_empty());
        for nic in &snap1.interfaces {
            assert!(!nic.name.contains("QoS Packet Scheduler"));
            assert!(!nic.name.contains("WFP Native MAC Layer"));
        }
        assert_eq!(stats::extract_engine_type("luid_0x0_phys_0_eng_1_engtype_3D"), Some("3D"));
        assert_eq!(stats::extract_engine_type("luid_0x0_phys_0_eng_6_engtype_"), None);
        assert_eq!(stats::extract_engine_type("luid_0x0_phys_0_eng_6_engtype_   "), None);
        for key in snap1.engines.keys() {
            assert!(!key.trim().is_empty());
        }
    }

    #[test]
    fn disk_indicator_follows_the_system_volume_then_the_first_readable_volume() {
        let mut monitor = MonitorModule::new();
        let mut snap = monitor.reader.read();
        let volume = |name: &str, is_system, used| stats::VolumeInfo {
            name: name.into(), is_system, used, total: 100,
            volume_id: name.into(), sampled_at: std::time::Instant::now(),
            label: None, file_system: None, disk_numbers: Vec::new(),
        };
        snap.volumes = vec![volume("C:", false, 25), volume("D:", true, 80)];
        assert_eq!(snap.primary_volume().unwrap().name, "D:");
        monitor.latest = Some(snap);
        assert_eq!(monitor.percent_for("system:DISK"), Some(80.0));
        let snap = monitor.latest.as_mut().unwrap();
        snap.volumes[1].total = 0;
        assert_eq!(snap.primary_volume().unwrap().name, "C:");
        assert_eq!(monitor.percent_for("system:DISK"), Some(25.0));
        monitor.latest.as_mut().unwrap().volumes.clear();
        assert_eq!(monitor.percent_for("system:DISK"), None);
    }

    #[test]
    fn active_network_interfaces_stay_stably_ordered_under_traffic_swaps() {
        let make = |wlan_bps: f64, vpn_bps: f64| {
            let mut list = vec![
                stats::InterfaceStat {
                    luid: 20,
                    name: "FlClash Meta Tunnel".into(),
                    is_hardware: false,
                    up_bps: vpn_bps,
                    down_bps: vpn_bps,
                    sent: 100,
                    received: 200,
                    ipv4: Some("198.18.0.1".into()),
                },
                stats::InterfaceStat {
                    luid: 10,
                    name: "WLAN".into(),
                    is_hardware: true,
                    up_bps: wlan_bps,
                    down_bps: wlan_bps,
                    sent: 50,
                    received: 60,
                    ipv4: Some("192.168.1.8".into()),
                },
                stats::InterfaceStat {
                    luid: 30,
                    name: "Bluetooth".into(),
                    is_hardware: true,
                    up_bps: 99999.0,
                    down_bps: 0.0,
                    sent: 0,
                    received: 0,
                    ipv4: None,
                },
                stats::InterfaceStat {
                    luid: 40,
                    name: "WSL".into(),
                    is_hardware: false,
                    up_bps: 5000.0,
                    down_bps: 5000.0,
                    sent: 0,
                    received: 0,
                    ipv4: Some("169.254.12.3".into()),
                },
            ];
            stats::sort_interfaces(&mut list);
            list.into_iter().map(|n| n.name).collect::<Vec<_>>()
        };

        let expected = vec![
            "WLAN".to_string(),
            "FlClash Meta Tunnel".to_string(),
            "WSL".to_string(),
            "Bluetooth".to_string(),
        ];
        assert_eq!(make(100.0, 50_000.0), expected);
        assert_eq!(make(50_000.0, 100.0), expected);
        assert_eq!(make(0.0, 0.0), expected);
    }

    #[test]
    fn vpn_tunnel_virtual_adapter_is_not_double_counted_by_default() {
        let snap = stats::Snapshot {
            at: std::time::Instant::now(),
            cpu: None,
            user: 0.0,
            kernel: 0.0,
            memory: 0.0,
            total_memory: 0.0,
            committed: None,
            commit_limit: None,
            cache: None,
            nonpaged: None,
            frequency_mhz: None,
            cpu_temp_c: None,
            cpu_power_w: None,
            gpu: None,
            gpu_temp_c: None,
            gpu_power_w: None,
            video_memory: None,
            video_memory_total: None,
            shared_video: None,
            disk_read_bps: None,
            disk_write_bps: None,
            net_down_bps: 0.0,
            net_up_bps: 0.0,
            threads: Default::default(),
            engines: Default::default(),
            gpus: Vec::new(),
            disks: Vec::new(),
            disk_sample_at: None,
            volumes_at: None,
            volumes: Vec::new(),
            interfaces: vec![
                stats::InterfaceStat {
                    luid: 1,
                    name: "WLAN".into(),
                    is_hardware: true,
                    up_bps: 300.0,
                    down_bps: 2_600.0,
                    sent: 1000,
                    received: 9000,
                    ipv4: Some("192.168.1.5".into()),
                },
                stats::InterfaceStat {
                    luid: 2,
                    name: "FlClash Meta Tunnel".into(),
                    is_hardware: false,
                    up_bps: 295.0,
                    down_bps: 2_550.0,
                    sent: 980,
                    received: 8800,
                    ipv4: Some("198.18.0.1".into()),
                },
            ],
        };
        assert_eq!(snap.effective_net_down(false), 2_600.0);
        assert_eq!(snap.effective_net_up(false), 300.0);
        assert_eq!(snap.effective_net_totals(false), (9000.0, 1000.0));
        assert_eq!(snap.effective_net_down(true), 5_150.0);
        assert_eq!(snap.effective_net_totals(true), (17800.0, 1980.0));
        let mut snap = snap;
        snap.interfaces.clear();
        let (recv, sent) = snap.effective_net_totals(false);
        assert_eq!((format_bytes(recv, false), format_bytes(sent, false)), ("0 B".into(), "0 B".into()));
        assert_eq!(
            stats::extract_luid("pid_1608_luid_0x00000000_0x000129D7_phys_0_eng_0_engtype_3d"),
            Some("luid_0x00000000_0x000129d7".into())
        );
    }

    #[test]
    fn filters_indirect_display_and_non_render_gpu_adapters() {
        // Real hybrid dGPU (Render=1, Display=1, Post=1, HybridDiscrete=1)
        assert!(stats::is_physical_render_gpu(0x231B));
        // Real hybrid iGPU (Render=1, Display=1, HybridIntegrated=1)
        assert!(stats::is_physical_render_gpu(0x2323));
        // Headless discrete GPU (Render=1 only)
        assert!(stats::is_physical_render_gpu(0x0001));
        // Indirect Display Driver virtual monitor (e.g. GameViewer: Display=1, IDD=1, Render=0)
        assert!(!stats::is_physical_render_gpu(0x0342));
        // Even if an IDD reports Render=1, IDD must be excluded
        assert!(!stats::is_physical_render_gpu(0x0043));
        // Software renderer (Microsoft Basic Render Driver: Render=1, Software=1)
        assert!(!stats::is_physical_render_gpu(0x0105));
        // Compute-only accelerator (e.g. NPU: Render=1, ComputeOnly=1)
        assert!(!stats::is_physical_render_gpu(0x2901));

        // Live verification: no virtual IDD clone should appear alongside real hardware GPUs
        let mut reader = WindowsStats::new();
        let snap = reader.read();
        let mut luids = std::collections::HashSet::new();
        for gpu in &snap.gpus {
            let kind = stats::query_adapter_type(&gpu.luid)
                .expect("D3DKMT adapter type query should succeed on live GPU");
            println!("live GPU: {} ({}) type=0x{:X}", gpu.name, gpu.luid, kind);
            assert!(stats::is_physical_render_gpu(kind));
            assert!(luids.insert(gpu.luid.clone()));
            assert!(!gpu.name.contains("Microsoft Basic Render"));
        }
    }
}
