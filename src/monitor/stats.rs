use std::collections::{BTreeMap, HashMap};
use std::ffi::{c_char, c_uint, c_void, CStr, OsString};
use std::os::windows::ffi::OsStringExt;
use std::time::{Duration, Instant};

use windows::core::{w, PCSTR, PCWSTR};
use windows::Win32::Foundation::{FreeLibrary, FILETIME, HMODULE, LUID};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetAdaptersAddresses, GetIfTable2, GAA_FLAG_SKIP_ANYCAST,
    GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH, MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{IpDadStatePreferred, AF_UNSPEC};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W,
    PDH_FMT_DOUBLE,
};
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows::Win32::System::SystemInformation::{
    GetSystemCpuSetInformation, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows::Win32::System::Threading::GetSystemTimes;

use super::disks::{DiskSampler, PhysicalDiskInfo};
use super::network::{network_interface_kind, socket_address};

const PDH_MORE_DATA_CODE: u32 = 0x800007D2;

#[derive(Debug, Clone)]
pub struct VolumeInfo {
    pub name: String,
    pub volume_id: String,
    pub sampled_at: Instant,
    pub used: u64,
    pub total: u64,
    pub label: Option<String>,
    pub file_system: Option<String>,
    pub is_system: bool,
    pub disk_numbers: Vec<u32>,
}

impl VolumeInfo {
    pub fn remaining(&self) -> u64 {
        self.total.saturating_sub(self.used)
    }

    pub fn free_percent(&self) -> Option<f64> {
        (self.total > 0).then(|| self.remaining() as f64 * 100.0 / self.total as f64)
    }

    pub fn low_capacity(&self, threshold_gb: f64) -> bool {
        self.total > 0 && self.remaining() as f64 / 1_073_741_824.0 <= threshold_gb
    }
}

#[derive(Debug, Clone)]
pub struct InterfaceStat {
    pub luid: u64,
    pub name: String,
    pub is_hardware: bool,
    pub up_bps: f64,
    pub down_bps: f64,
    pub sent: u64,
    pub received: u64,
    pub ipv4: Option<String>,
}

#[derive(Debug, Clone)]
pub struct GpuAdapterSnap {
    pub luid: String,
    pub name: String,
    pub vendor_id: u32,
    pub load: Option<f64>,
    pub temp_c: Option<f64>,
    pub power_w: Option<f64>,
    pub video_memory: Option<f64>,
    pub video_memory_total: Option<f64>,
    pub shared_video: Option<f64>,
    pub engines: BTreeMap<String, f64>,
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub at: Instant,
    pub cpu: Option<f64>,
    pub user: f64,
    pub kernel: f64,
    pub memory: f64,
    pub total_memory: f64,
    pub committed: Option<f64>,
    pub commit_limit: Option<f64>,
    pub cache: Option<f64>,
    pub nonpaged: Option<f64>,
    pub frequency_mhz: Option<f64>,
    pub cpu_temp_c: Option<f64>,
    pub cpu_power_w: Option<f64>,
    pub gpu: Option<f64>,
    pub gpu_temp_c: Option<f64>,
    pub gpu_power_w: Option<f64>,
    pub video_memory: Option<f64>,
    pub video_memory_total: Option<f64>,
    pub shared_video: Option<f64>,
    pub disk_read_bps: Option<f64>,
    pub disk_write_bps: Option<f64>,
    pub disk_sample_at: Option<Instant>,
    pub net_down_bps: f64,
    pub net_up_bps: f64,
    pub threads: BTreeMap<usize, f64>,
    pub engines: BTreeMap<String, f64>,
    pub gpus: Vec<GpuAdapterSnap>,
    pub volumes: Vec<VolumeInfo>,
    pub volumes_at: Option<Instant>,
    pub disks: Vec<PhysicalDiskInfo>,
    pub interfaces: Vec<InterfaceStat>,
}

impl Snapshot {
    pub fn active_network_slice(&self, include_virtual: bool) -> Vec<&InterfaceStat> {
        if !include_virtual && self.interfaces.iter().any(|n| n.is_hardware) {
            self.interfaces.iter().filter(|n| n.is_hardware).collect()
        } else {
            self.interfaces.iter().collect()
        }
    }

    pub fn effective_net_down(&self, include_virtual: bool) -> f64 {
        if self.interfaces.is_empty() {
            return self.net_down_bps;
        }
        self.active_network_slice(include_virtual)
            .into_iter()
            .map(|n| n.down_bps)
            .sum()
    }

    pub fn effective_net_up(&self, include_virtual: bool) -> f64 {
        if self.interfaces.is_empty() {
            return self.net_up_bps;
        }
        self.active_network_slice(include_virtual)
            .into_iter()
            .map(|n| n.up_bps)
            .sum()
    }

    pub fn effective_net_totals(&self, include_virtual: bool) -> (f64, f64) {
        let slice = self.active_network_slice(include_virtual);
        let recv: f64 = slice.iter().map(|n| n.received as f64).sum();
        let sent: f64 = slice.iter().map(|n| n.sent as f64).sum();
        (recv, sent)
    }

    pub fn gpu_at(&self, index: usize) -> Option<&GpuAdapterSnap> {
        self.gpus.get(index)
    }

    pub fn memory_percent(&self) -> Option<f64> {
        if self.total_memory > 0.0 {
            Some((self.memory * 100.0 / self.total_memory).clamp(0.0, 100.0))
        } else {
            None
        }
    }

    pub fn primary_disk_percent(&self) -> Option<f64> {
        let v = self.volumes.first()?;
        if v.total > 0 {
            Some((v.used as f64 * 100.0 / v.total as f64).clamp(0.0, 100.0))
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
struct GpuAdapterInfo {
    luid: String,
    name: String,
    vendor_id: u32,
    dedicated_total: u64,
}

pub struct WindowsStats {
    pub processor_name: String,
    pub gpu_name: Option<String>,
    pub core_topology: HashMap<usize, (usize, u8)>,
    gpu_adapters: Vec<GpuAdapterInfo>,
    last_idle: u64,
    last_total: u64,
    last_user: u64,
    last_cpu: Option<(f64, f64, f64)>,
    last_net_at: Option<Instant>,
    last_net: HashMap<u64, (u64, u64)>,
    disks: DiskSampler,
    pdh: PdhCounters,
    nvml: Option<NvmlClient>,
}

impl WindowsStats {
    pub fn new() -> Self {
        let nvml = NvmlClient::try_load();
        let gpu_adapters = read_dxgi_adapters();
        let gpu_name = gpu_adapters
            .first()
            .map(|a| a.name.clone())
            .or_else(|| nvml.as_ref().and_then(|n| n.device_name.clone()))
            .or_else(read_gpu_name_from_registry);
        Self {
            processor_name: read_processor_name(),
            gpu_name,
            core_topology: read_core_topology(),
            gpu_adapters,
            last_idle: 0,
            last_total: 0,
            last_user: 0,
            last_cpu: None,
            last_net_at: None,
            last_net: HashMap::new(),
            disks: DiskSampler::default(),
            pdh: PdhCounters::new(),
            nvml,
        }
    }

    pub fn uptime_duration() -> Duration {
        let ms = unsafe { GetTickCount64() };
        Duration::from_millis(ms)
    }

    pub fn pause_disks(&mut self) {
        self.disks.pause();
    }

    pub fn read(&mut self) -> Snapshot {
        let now = Instant::now();
        let mut snap = Snapshot {
            at: now,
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
            disk_sample_at: None,
            net_down_bps: 0.0,
            net_up_bps: 0.0,
            threads: BTreeMap::new(),
            engines: BTreeMap::new(),
            gpus: Vec::new(),
            volumes: Vec::new(),
            volumes_at: None,
            disks: Vec::new(),
            interfaces: Vec::new(),
        };

        // Physical memory
        let mut mem = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok() {
            snap.total_memory = mem.ullTotalPhys as f64;
            snap.memory = mem.ullTotalPhys.saturating_sub(mem.ullAvailPhys) as f64;
        }

        // CPU total / user / kernel
        let mut idle_ft = FILETIME::default();
        let mut kernel_ft = FILETIME::default();
        let mut user_ft = FILETIME::default();
        if unsafe { GetSystemTimes(Some(&mut idle_ft), Some(&mut kernel_ft), Some(&mut user_ft)) }
            .is_ok()
        {
            let idle = ft_to_u64(idle_ft);
            let kernel = ft_to_u64(kernel_ft);
            let user = ft_to_u64(user_ft);
            let total = kernel.saturating_add(user);
            if self.last_total != 0 && total > self.last_total {
                let d_total = (total - self.last_total) as f64;
                let d_idle = idle.saturating_sub(self.last_idle) as f64;
                let d_user = user.saturating_sub(self.last_user) as f64;
                let cpu = (100.0 * (1.0 - d_idle / d_total)).clamp(0.0, 100.0);
                let user_pct = (100.0 * d_user / d_total).clamp(0.0, cpu);
                let kernel_pct = (cpu - user_pct).max(0.0);
                snap.cpu = Some(cpu);
                snap.user = user_pct;
                snap.kernel = kernel_pct;
                self.last_cpu = Some((cpu, user_pct, kernel_pct));
            } else if self.last_total != 0 && total == self.last_total {
                if let Some((cpu, user_pct, kernel_pct)) = self.last_cpu {
                    snap.cpu = Some(cpu);
                    snap.user = user_pct;
                    snap.kernel = kernel_pct;
                }
            }
            self.last_idle = idle;
            self.last_total = total;
            self.last_user = user;
        }

        // Performance info (commit, cache, nonpaged)
        let mut perf = PERFORMANCE_INFORMATION {
            cb: std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32,
            ..Default::default()
        };
        if unsafe { GetPerformanceInfo(&mut perf, perf.cb) }.is_ok() {
            let page = perf.PageSize as f64;
            snap.committed = Some(page * perf.CommitTotal as f64);
            snap.commit_limit = Some(page * perf.CommitLimit as f64);
            snap.cache = Some(page * perf.SystemCache as f64);
            snap.nonpaged = Some(page * perf.KernelNonpaged as f64);
        }

        // PDH counters (CPU freq/power/thermal, per-core load, GPU & VRAM)
        let pdh_gpu = self.pdh.sample(&mut snap);
        self.disks.update(&mut snap);

        // NVML live telemetry (NVIDIA GPU temperature, power draw, VRAM total/used)
        let nvml_sample = self.nvml.as_ref().map(|n| n.sample_telemetry());

        // Assemble per-adapter GPU telemetry so hybrid laptops never cross-wire iGPU & dGPU.
        if !self.gpu_adapters.is_empty() {
            // NVML device 0 does not necessarily match the first DXGI adapter.
            let single_nv = self.gpu_adapters.iter().filter(|a| a.vendor_id == 0x10DE).count() == 1;
            for adapter in &self.gpu_adapters {
                let nv = nvml_sample.as_ref().filter(|_| single_nv && adapter.vendor_id == 0x10DE);
                let load = pdh_gpu
                    .load_by_luid
                    .get(&adapter.luid)
                    .copied()
                    .or_else(|| nv.and_then(|s| s.gpu_util));
                let engines = pdh_gpu
                    .engines_by_luid
                    .get(&adapter.luid)
                    .cloned()
                    .unwrap_or_default();
                let vram_used = pdh_gpu
                    .dedicated_by_luid
                    .get(&adapter.luid)
                    .copied()
                    .or_else(|| nv.and_then(|s| s.vram_used));
                let vram_total = nv
                    .and_then(|s| s.vram_total)
                    .or_else(|| (adapter.dedicated_total > 0).then_some(adapter.dedicated_total as f64));
                let shared_video = pdh_gpu.shared_by_luid.get(&adapter.luid).copied();
                snap.gpus.push(GpuAdapterSnap {
                    luid: adapter.luid.clone(),
                    name: adapter.name.clone(),
                    vendor_id: adapter.vendor_id,
                    load,
                    temp_c: nv.and_then(|s| s.temp_c),
                    power_w: nv.and_then(|s| s.power_w),
                    video_memory: vram_used,
                    video_memory_total: vram_total,
                    shared_video,
                    engines,
                });
            }
            if let Some(primary) = snap.gpus.first() {
                snap.gpu = primary.load;
                snap.gpu_temp_c = primary.temp_c;
                snap.gpu_power_w = primary.power_w;
                snap.video_memory = primary.video_memory;
                snap.video_memory_total = primary.video_memory_total;
                snap.shared_video = primary.shared_video;
                snap.engines = primary.engines.clone();
            }
        } else if let Some(nv) = nvml_sample {
            snap.gpu_temp_c = nv.temp_c;
            snap.gpu_power_w = nv.power_w;
            if nv.vram_total.is_some() {
                snap.video_memory_total = nv.vram_total;
            }
            if snap.video_memory.is_none() {
                snap.video_memory = nv.vram_used;
            }
            if snap.gpu.is_none() {
                snap.gpu = nv.gpu_util;
            }
        }

        // Network interfaces
        self.read_network(&mut snap, now);

        snap
    }

    fn read_network(&mut self, snap: &mut Snapshot, now: Instant) {
        let elapsed = self
            .last_net_at
            .map(|prev| now.saturating_duration_since(prev).as_secs_f64())
            .unwrap_or(0.0);
        let adapters = read_adapters_by_luid();
        let mut table_ptr: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if unsafe { GetIfTable2(&mut table_ptr) }.is_err() || table_ptr.is_null() {
            return;
        }

        let mut next_net = HashMap::new();
        unsafe {
            let num = (*table_ptr).NumEntries as usize;
            let rows = std::slice::from_raw_parts((*table_ptr).Table.as_ptr(), num);
            for row in rows {
                if row.OperStatus != IfOperStatusUp {
                    continue;
                }
                let luid = row.InterfaceLuid.Value;
                let Some((friendly, ipv4, has_ip)) = adapters.get(&luid) else {
                    continue;
                };
                let Some(is_hardware) = network_interface_kind(
                    row.Type, row.InterfaceAndOperStatusFlags._bitfield, true, *has_ip,
                ) else {
                    continue;
                };
                let received = row.InOctets;
                let sent = row.OutOctets;
                next_net.insert(luid, (received, sent));

                let (mut down, mut up) = (0.0, 0.0);
                if elapsed > 0.0 {
                    if let Some(&(prev_in, prev_out)) = self.last_net.get(&luid) {
                        down = received.saturating_sub(prev_in) as f64 / elapsed;
                        up = sent.saturating_sub(prev_out) as f64 / elapsed;
                    }
                }

                let name = if !friendly.is_empty() {
                    friendly.clone()
                } else {
                    let alias = utf16_z_to_string(&row.Alias);
                    if alias.is_empty() {
                        utf16_z_to_string(&row.Description)
                    } else {
                        alias
                    }
                };
                snap.interfaces.push(InterfaceStat {
                    luid,
                    name,
                    is_hardware,
                    up_bps: up,
                    down_bps: down,
                    sent,
                    received,
                    ipv4: ipv4.clone(),
                });
            }
            FreeMibTable(table_ptr.cast());
        }
        sort_interfaces(&mut snap.interfaces);
        snap.net_down_bps = snap.effective_net_down(false);
        snap.net_up_bps = snap.effective_net_up(false);
        self.last_net_at = Some(now);
        self.last_net = next_net;
    }
}

fn is_usable_ipv4(ipv4: Option<&str>) -> bool {
    ipv4.is_some_and(|ip| !ip.is_empty() && !ip.starts_with("169.254.") && ip != "0.0.0.0")
}

/// Keeps active network adapters in a stable order across refreshes even when live throughput
/// fluctuates between physical NICs and VPN/virtual interfaces.
pub fn sort_interfaces(interfaces: &mut [InterfaceStat]) {
    interfaces.sort_by(|a, b| {
        let a_usable = is_usable_ipv4(a.ipv4.as_deref());
        let b_usable = is_usable_ipv4(b.ipv4.as_deref());
        b_usable
            .cmp(&a_usable)
            .then_with(|| b.ipv4.is_some().cmp(&a.ipv4.is_some()))
            .then_with(|| b.is_hardware.cmp(&a.is_hardware))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.luid.cmp(&b.luid))
    });
}

pub(super) fn ft_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn utf16_z_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..end])
        .to_string_lossy()
        .trim()
        .to_string()
}

fn read_processor_name() -> String {
    let mut buf = [0u16; 256];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_ok() {
        let s = utf16_z_to_string(&buf);
        if !s.is_empty() {
            return s;
        }
    }
    "CPU".to_string()
}

fn read_core_topology() -> HashMap<usize, (usize, u8)> {
    let mut result = HashMap::new();
    let mut required: u32 = 0;
    let _ = unsafe { GetSystemCpuSetInformation(None, 0, &mut required, None, 0) };
    if required == 0 || required > 1_048_576 {
        return result;
    }
    let mut buf = vec![0u8; required as usize];
    let ok = unsafe {
        GetSystemCpuSetInformation(
            Some(buf.as_mut_ptr().cast()),
            required,
            &mut required,
            None,
            0,
        )
    };
    if !ok.as_bool() {
        return result;
    }
    let total = (required as usize).min(buf.len());
    let mut i = 0;
    while i + 20 <= total {
        let len = u32::from_le_bytes(buf[i..i + 4].try_into().unwrap()) as usize;
        if len < 20 || len > total - i {
            break;
        }
        let kind = u32::from_le_bytes(buf[i + 4..i + 8].try_into().unwrap());
        let group = u16::from_le_bytes(buf[i + 12..i + 14].try_into().unwrap());
        if kind == 0 && group == 0 {
            let logical = buf[i + 14] as usize;
            let core = buf[i + 15] as usize;
            let eff_class = buf[i + 18];
            result.insert(logical, (core, eff_class));
        }
        i += len;
    }
    result
}

fn read_adapters_by_luid() -> HashMap<u64, (String, Option<String>, bool)> {
    let mut map = HashMap::new();
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 32768;
    let mut buf = vec![0u64; (size as usize).div_ceil(std::mem::size_of::<u64>())];
    let rc = unsafe {
        GetAdaptersAddresses(
            AF_UNSPEC.0 as u32,
            flags,
            None,
            Some(buf.as_mut_ptr().cast()),
            &mut size,
        )
    };
    if rc == 111 && size > 0 && size <= 1_048_576 {
        buf.resize((size as usize).div_ceil(std::mem::size_of::<u64>()), 0);
        if unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC.0 as u32,
                flags,
                None,
                Some(buf.as_mut_ptr().cast()),
                &mut size,
            )
        } != 0
        {
            return map;
        }
    } else if rc != 0 {
        return map;
    }

    let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    while !cur.is_null() {
        unsafe {
            let luid = (*cur).Luid.Value;
            let friendly = if !(*cur).FriendlyName.is_null() {
                (*cur).FriendlyName.to_string().unwrap_or_default()
            } else {
                String::new()
            };
            let mut ipv4: Option<String> = None;
            let mut has_ip = false;
            let mut ua = (*cur).FirstUnicastAddress;
            while let Some(node) = ua.as_ref() {
                if node.DadState == IpDadStatePreferred {
                    if let Some(address) = socket_address(node.Address) {
                        has_ip |= !address.ip().is_unspecified();
                        if let std::net::IpAddr::V4(ip) = address.ip() {
                            if !ip.is_unspecified() && !ip.is_link_local() {
                                ipv4 = Some(ip.to_string());
                                break;
                            }
                            if ipv4.is_none() {
                                ipv4 = Some(ip.to_string());
                            }
                        }
                    }
                }
                ua = node.Next;
            }
            map.insert(luid, (friendly, ipv4, has_ip));
            cur = (*cur).Next;
        }
    }
    map
}

struct PdhCounters {
    initialized: bool,
    query: isize,
    gpu: isize,
    threads: isize,
    frequency: isize,
    dedicated: isize,
    shared: isize,
    rapl_pkg_power: isize,
    thermal_hp: isize,
    thermal: isize,
}

#[derive(Default)]
struct PdhGpuData {
    load_by_luid: HashMap<String, f64>,
    engines_by_luid: HashMap<String, BTreeMap<String, f64>>,
    dedicated_by_luid: HashMap<String, f64>,
    shared_by_luid: HashMap<String, f64>,
}

impl PdhCounters {
    fn new() -> Self {
        Self {
            initialized: false,
            query: 0,
            gpu: 0,
            threads: 0,
            frequency: 0,
            dedicated: 0,
            shared: 0,
            rapl_pkg_power: 0,
            thermal_hp: 0,
            thermal: 0,
        }
    }

    fn init(&mut self) {
        self.initialized = true;
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut self.query) != 0 {
                self.query = 0;
                return;
            }
            self.threads = add_counter(self.query, w!("\\Processor(*)\\% Processor Time"));
            self.frequency = add_counter(
                self.query,
                w!("\\Processor Information(_Total)\\Processor Frequency"),
            );
            self.dedicated = add_counter(self.query, w!("\\GPU Adapter Memory(*)\\Dedicated Usage"));
            self.shared = add_counter(self.query, w!("\\GPU Adapter Memory(*)\\Shared Usage"));
            self.gpu = add_counter(self.query, w!("\\GPU Engine(*)\\Utilization Percentage"));
            self.rapl_pkg_power =
                add_counter(self.query, w!("\\Energy Meter(RAPL_Package0_PKG)\\Power"));
            self.thermal_hp = add_counter(
                self.query,
                w!("\\Thermal Zone Information(*)\\High Precision Temperature"),
            );
            self.thermal = add_counter(
                self.query,
                w!("\\Thermal Zone Information(*)\\Temperature"),
            );
        }
    }

    fn sample(&mut self, snap: &mut Snapshot) -> PdhGpuData {
        let mut gpu_data = PdhGpuData::default();
        if !self.initialized {
            self.init();
        }
        if self.query == 0 {
            return gpu_data;
        }
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return gpu_data;
        }
        snap.frequency_mhz = get_counter(self.frequency);
        if let Some(mw) = get_counter(self.rapl_pkg_power) {
            if mw > 0.0 && mw < 1_000_000.0 {
                snap.cpu_power_w = Some(mw / 1000.0);
            }
        }
        // ACPI Thermal Zone (works when OS/BIOS exposes thermal zone readings)
        let mut best_temp: Option<f64> = None;
        for (_, raw) in get_counter_array(self.thermal_hp) {
            let c = raw / 10.0 - 273.15;
            if (15.0..=115.0).contains(&c) {
                best_temp = Some(best_temp.map_or(c, |m| m.max(c)));
            }
        }
        if best_temp.is_none() {
            for (_, raw) in get_counter_array(self.thermal) {
                let c = raw - 273.15;
                if (15.0..=115.0).contains(&c) {
                    best_temp = Some(best_temp.map_or(c, |m| m.max(c)));
                }
            }
        }
        snap.cpu_temp_c = best_temp;

        for (name, val) in get_counter_array(self.threads) {
            if let Ok(idx) = name.parse::<usize>() {
                snap.threads.insert(idx, val.clamp(0.0, 100.0));
            }
        }
        for (name, val) in get_counter_array(self.dedicated) {
            *snap.video_memory.get_or_insert(0.0) += val;
            if let Some(luid) = extract_luid(&name) {
                *gpu_data.dedicated_by_luid.entry(luid).or_insert(0.0) += val;
            }
        }
        for (name, val) in get_counter_array(self.shared) {
            *snap.shared_video.get_or_insert(0.0) += val;
            if let Some(luid) = extract_luid(&name) {
                *gpu_data.shared_by_luid.entry(luid).or_insert(0.0) += val;
            }
        }

        let mut per_engine: HashMap<String, f64> = HashMap::new();
        for (name, val) in get_counter_array(self.gpu) {
            if let Some(pos) = name.find("luid_") {
                *per_engine.entry(name[pos..].to_string()).or_insert(0.0) += val;
            }
        }
        let mut max_gpu: Option<f64> = None;
        for (key, total) in &per_engine {
            let clamped = total.clamp(0.0, 100.0);
            max_gpu = Some(max_gpu.map_or(clamped, |m| m.max(clamped)));
            let luid = extract_luid(key);
            if let Some(ref luid) = luid {
                let cur = gpu_data.load_by_luid.entry(luid.clone()).or_insert(0.0);
                *cur = cur.max(clamped);
            }
            if let Some(kind) = extract_engine_type(key) {
                let entry = snap.engines.entry(kind.to_string()).or_insert(0.0);
                *entry = entry.max(clamped);
                if let Some(luid) = luid {
                    let eng = gpu_data
                        .engines_by_luid
                        .entry(luid)
                        .or_default()
                        .entry(kind.to_string())
                        .or_insert(0.0);
                    *eng = eng.max(clamped);
                }
            }
        }
        snap.gpu = max_gpu;
        gpu_data
    }
}

pub fn extract_luid(key: &str) -> Option<String> {
    let lower = key.to_ascii_lowercase();
    let start = lower.find("luid_")?;
    let rest = &lower[start..];
    let parts: Vec<&str> = rest.split('_').collect();
    if parts.len() >= 3 && parts[1].starts_with("0x") && parts[2].starts_with("0x") {
        Some(format!("luid_{}_{}", parts[1], parts[2]))
    } else {
        None
    }
}

#[repr(C)]
struct D3dkmtOpenAdapterFromLuid {
    adapter_luid: LUID,
    h_adapter: u32,
}

#[repr(C)]
struct D3dkmtCloseAdapter {
    h_adapter: u32,
}

#[repr(C)]
struct D3dkmtQueryAdapterInfo {
    h_adapter: u32,
    kind: u32,
    private_driver_data: *mut c_void,
    private_driver_data_size: u32,
}

type D3dkmtOpenAdapterFromLuidFn = unsafe extern "system" fn(*mut D3dkmtOpenAdapterFromLuid) -> i32;
type D3dkmtCloseAdapterFn = unsafe extern "system" fn(*const D3dkmtCloseAdapter) -> i32;
type D3dkmtQueryAdapterInfoFn = unsafe extern "system" fn(*mut D3dkmtQueryAdapterInfo) -> i32;

struct D3dkmt {
    module: HMODULE,
    open_from_luid: D3dkmtOpenAdapterFromLuidFn,
    close: D3dkmtCloseAdapterFn,
    query_info: D3dkmtQueryAdapterInfoFn,
}

impl D3dkmt {
    fn try_load() -> Option<Self> {
        unsafe {
            let module = LoadLibraryW(w!("gdi32.dll")).ok()?;
            let open = GetProcAddress(module, PCSTR(b"D3DKMTOpenAdapterFromLuid\0".as_ptr()));
            let close = GetProcAddress(module, PCSTR(b"D3DKMTCloseAdapter\0".as_ptr()));
            let query = GetProcAddress(module, PCSTR(b"D3DKMTQueryAdapterInfo\0".as_ptr()));
            match (open, close, query) {
                (Some(o), Some(c), Some(q)) => Some(Self {
                    module,
                    open_from_luid: std::mem::transmute(o),
                    close: std::mem::transmute(c),
                    query_info: std::mem::transmute(q),
                }),
                _ => {
                    let _ = FreeLibrary(module);
                    None
                }
            }
        }
    }

    fn adapter_type(&self, luid: LUID) -> Option<u32> {
        const KMTQAITYPE_ADAPTERTYPE: u32 = 15;
        unsafe {
            let mut open = D3dkmtOpenAdapterFromLuid {
                adapter_luid: luid,
                h_adapter: 0,
            };
            if (self.open_from_luid)(&mut open) != 0 || open.h_adapter == 0 {
                return None;
            }
            let mut adapter_type = 0u32;
            let mut query = D3dkmtQueryAdapterInfo {
                h_adapter: open.h_adapter,
                kind: KMTQAITYPE_ADAPTERTYPE,
                private_driver_data: &mut adapter_type as *mut u32 as *mut c_void,
                private_driver_data_size: std::mem::size_of::<u32>() as u32,
            };
            let status = (self.query_info)(&mut query);
            let close = D3dkmtCloseAdapter { h_adapter: open.h_adapter };
            (self.close)(&close);
            (status == 0).then_some(adapter_type)
        }
    }
}

impl Drop for D3dkmt {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.module);
        }
    }
}

/// Filters out software renderers, compute-only accelerators (e.g. NPU), and Indirect Display
/// Driver (IDD) virtual displays (e.g. GameViewer / Parsec / Sunshine) that DXGI presents with
/// the primary GPU's name and VRAM under a separate LUID.
pub(crate) fn is_physical_render_gpu(adapter_type: u32) -> bool {
    const RENDER_SUPPORTED: u32 = 1 << 0;
    const SOFTWARE_DEVICE: u32 = 1 << 2;
    const INDIRECT_DISPLAY_DEVICE: u32 = 1 << 6;
    const COMPUTE_ONLY: u32 = 1 << 11;
    (adapter_type & RENDER_SUPPORTED) != 0
        && (adapter_type & (SOFTWARE_DEVICE | INDIRECT_DISPLAY_DEVICE | COMPUTE_ONLY)) == 0
}

#[cfg(test)]
pub(crate) fn query_adapter_type(luid: &str) -> Option<u32> {
    let parts: Vec<&str> = luid.split('_').collect();
    if parts.len() != 3 {
        return None;
    }
    let high = u32::from_str_radix(parts[1].strip_prefix("0x")?, 16).ok()? as i32;
    let low = u32::from_str_radix(parts[2].strip_prefix("0x")?, 16).ok()?;
    D3dkmt::try_load()?.adapter_type(LUID { LowPart: low, HighPart: high })
}

fn read_dxgi_adapters() -> Vec<GpuAdapterInfo> {
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return Vec::new();
    };
    let d3dkmt = D3dkmt::try_load();
    let mut adapters = Vec::new();
    let mut idx = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
        idx += 1;
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 || desc.VendorId == 0x1414 {
            continue;
        }
        if let Some(kind) = d3dkmt.as_ref().and_then(|k| k.adapter_type(desc.AdapterLuid)) {
            if !is_physical_render_gpu(kind) {
                continue;
            }
        }
        let name = utf16_z_to_string(&desc.Description);
        if name.is_empty() {
            continue;
        }
        let luid = format!(
            "luid_0x{:08x}_0x{:08x}",
            desc.AdapterLuid.HighPart as u32, desc.AdapterLuid.LowPart
        );
        if adapters.iter().any(|a: &GpuAdapterInfo| a.luid == luid) {
            continue;
        }
        adapters.push(GpuAdapterInfo {
            luid,
            name,
            vendor_id: desc.VendorId,
            dedicated_total: desc.DedicatedVideoMemory as u64,
        });
    }
    // Discrete GPUs (NVIDIA / high dedicated VRAM) appear first for consistent primary reporting.
    adapters.sort_by(|a, b| {
        let rank = |g: &GpuAdapterInfo| {
            let discrete = g.vendor_id == 0x10DE || g.dedicated_total >= 1024 * 1024 * 1024;
            (discrete, g.dedicated_total)
        };
        rank(b).cmp(&rank(a))
    });
    adapters
}

pub fn extract_engine_type(key: &str) -> Option<&str> {
    let start = key.find("engtype_")?;
    let kind = key[start + 8..].trim();
    if kind.is_empty() {
        None
    } else {
        Some(kind)
    }
}

#[repr(C)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

#[repr(C)]
struct NvmlUtilization {
    gpu: c_uint,
    memory: c_uint,
}

#[derive(Default)]
struct NvmlTelemetry {
    temp_c: Option<f64>,
    power_w: Option<f64>,
    vram_total: Option<f64>,
    vram_used: Option<f64>,
    gpu_util: Option<f64>,
}

type NvmlInitV2Fn = unsafe extern "C" fn() -> c_uint;
type NvmlShutdownFn = unsafe extern "C" fn() -> c_uint;
type NvmlDeviceGetHandleByIndexV2Fn = unsafe extern "C" fn(c_uint, *mut *mut c_void) -> c_uint;
type NvmlDeviceGetNameFn = unsafe extern "C" fn(*mut c_void, *mut c_char, c_uint) -> c_uint;
type NvmlDeviceGetTempFn = unsafe extern "C" fn(*mut c_void, c_uint, *mut c_uint) -> c_uint;
type NvmlDeviceGetPowerFn = unsafe extern "C" fn(*mut c_void, *mut c_uint) -> c_uint;
type NvmlDeviceGetMemFn = unsafe extern "C" fn(*mut c_void, *mut NvmlMemory) -> c_uint;
type NvmlDeviceGetUtilFn = unsafe extern "C" fn(*mut c_void, *mut NvmlUtilization) -> c_uint;

struct NvmlClient {
    module: HMODULE,
    device: *mut c_void,
    pub device_name: Option<String>,
    shutdown: Option<NvmlShutdownFn>,
    get_temp: Option<NvmlDeviceGetTempFn>,
    get_power: Option<NvmlDeviceGetPowerFn>,
    get_mem: Option<NvmlDeviceGetMemFn>,
    get_util: Option<NvmlDeviceGetUtilFn>,
}

impl NvmlClient {
    fn try_load() -> Option<Self> {
        let module = unsafe {
            LoadLibraryW(w!("nvml.dll"))
                .or_else(|_| LoadLibraryW(w!("C:\\Program Files\\NVIDIA Corporation\\NVSMI\\nvml.dll")))
                .ok()?
        };
        unsafe {
            let init_ptr = GetProcAddress(module, PCSTR(b"nvmlInit_v2\0".as_ptr()));
            let Some(init_raw) = init_ptr else {
                let _ = FreeLibrary(module);
                return None;
            };
            let init_fn: NvmlInitV2Fn = std::mem::transmute(init_raw);
            if init_fn() != 0 {
                let _ = FreeLibrary(module);
                return None;
            }
            let shutdown: Option<NvmlShutdownFn> = GetProcAddress(module, PCSTR(b"nvmlShutdown\0".as_ptr()))
                .map(|p| std::mem::transmute(p));
            let get_handle: Option<NvmlDeviceGetHandleByIndexV2Fn> =
                GetProcAddress(module, PCSTR(b"nvmlDeviceGetHandleByIndex_v2\0".as_ptr()))
                    .map(|p| std::mem::transmute(p));
            let mut device: *mut c_void = std::ptr::null_mut();
            if get_handle.map_or(true, |f| f(0, &mut device) != 0) || device.is_null() {
                if let Some(sd) = shutdown {
                    let _ = sd();
                }
                let _ = FreeLibrary(module);
                return None;
            }

            let get_name: Option<NvmlDeviceGetNameFn> =
                GetProcAddress(module, PCSTR(b"nvmlDeviceGetName\0".as_ptr()))
                    .map(|p| std::mem::transmute(p));
            let mut name_buf = [0 as c_char; 96];
            let device_name = get_name.and_then(|f| {
                if f(device, name_buf.as_mut_ptr(), name_buf.len() as c_uint) == 0 {
                    let s = CStr::from_ptr(name_buf.as_ptr())
                        .to_string_lossy()
                        .trim()
                        .to_string();
                    if s.is_empty() { None } else { Some(s) }
                } else {
                    None
                }
            });

            let get_temp: Option<NvmlDeviceGetTempFn> =
                GetProcAddress(module, PCSTR(b"nvmlDeviceGetTemperature\0".as_ptr()))
                    .map(|p| std::mem::transmute(p));
            let get_power: Option<NvmlDeviceGetPowerFn> =
                GetProcAddress(module, PCSTR(b"nvmlDeviceGetPowerUsage\0".as_ptr()))
                    .map(|p| std::mem::transmute(p));
            let get_mem: Option<NvmlDeviceGetMemFn> =
                GetProcAddress(module, PCSTR(b"nvmlDeviceGetMemoryInfo\0".as_ptr()))
                    .map(|p| std::mem::transmute(p));
            let get_util: Option<NvmlDeviceGetUtilFn> =
                GetProcAddress(module, PCSTR(b"nvmlDeviceGetUtilizationRates\0".as_ptr()))
                    .map(|p| std::mem::transmute(p));

            Some(Self {
                module,
                device,
                device_name,
                shutdown,
                get_temp,
                get_power,
                get_mem,
                get_util,
            })
        }
    }

    fn sample_telemetry(&self) -> NvmlTelemetry {
        let mut out = NvmlTelemetry::default();
        unsafe {
            if let Some(f) = self.get_temp {
                let mut temp = 0u32;
                if f(self.device, 0, &mut temp) == 0 && (5..=130).contains(&temp) {
                    out.temp_c = Some(temp as f64);
                }
            }
            if let Some(f) = self.get_power {
                let mut mw = 0u32;
                if f(self.device, &mut mw) == 0 && mw > 0 && mw < 1_500_000 {
                    out.power_w = Some(mw as f64 / 1000.0);
                }
            }
            if let Some(f) = self.get_mem {
                let mut mem = NvmlMemory {
                    total: 0,
                    free: 0,
                    used: 0,
                };
                if f(self.device, &mut mem) == 0 && mem.total > 0 {
                    out.vram_total = Some(mem.total as f64);
                    if mem.used > 0 {
                        out.vram_used = Some(mem.used as f64);
                    }
                }
            }
            if let Some(f) = self.get_util {
                let mut util = NvmlUtilization { gpu: 0, memory: 0 };
                if f(self.device, &mut util) == 0 && util.gpu <= 100 {
                    out.gpu_util = Some(util.gpu as f64);
                }
            }
        }
        out
    }
}

impl Drop for NvmlClient {
    fn drop(&mut self) {
        unsafe {
            if let Some(sd) = self.shutdown {
                let _ = sd();
            }
            let _ = FreeLibrary(self.module);
        }
    }
}

fn read_gpu_name_from_registry() -> Option<String> {
    let mut best: Option<String> = None;
    for idx in 0..8u32 {
        let sub = format!(
            "SYSTEM\\CurrentControlSet\\Control\\Class\\{{4d36e968-e325-11ce-bfc1-08002be10318}}\\{idx:04}"
        );
        let wide_sub: Vec<u16> = sub.encode_utf16().chain(std::iter::once(0)).collect();
        let mut buf = [0u16; 256];
        let mut size = (buf.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(wide_sub.as_ptr()),
                w!("DriverDesc"),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if status.is_ok() {
            let name = utf16_z_to_string(&buf);
            if name.is_empty()
                || name.to_ascii_lowercase().contains("virtual")
                || name.to_ascii_lowercase().contains("basic display")
            {
                continue;
            }
            if name.contains("NVIDIA") || name.contains("RTX") || name.contains("Radeon") {
                return Some(name);
            }
            if best.is_none() {
                best = Some(name);
            }
        }
    }
    best
}

impl Drop for PdhCounters {
    fn drop(&mut self) {
        if self.query != 0 {
            unsafe {
                let _ = PdhCloseQuery(self.query);
            }
            self.query = 0;
        }
    }
}

unsafe fn add_counter(query: isize, path: PCWSTR) -> isize {
    let mut counter: isize = 0;
    if PdhAddEnglishCounterW(query, path, 0, &mut counter) == 0 {
        counter
    } else {
        0
    }
}

fn get_counter(counter: isize) -> Option<f64> {
    if counter == 0 {
        return None;
    }
    let mut val = PDH_FMT_COUNTERVALUE::default();
    let rc = unsafe { PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, None, &mut val) };
    if rc == 0 && val.CStatus <= 1 {
        let num = unsafe { val.Anonymous.doubleValue };
        if num.is_finite() {
            return Some(num.max(0.0));
        }
    }
    None
}

fn get_counter_array(counter: isize) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    if counter == 0 {
        return out;
    }
    let mut size = 0u32;
    let mut count = 0u32;
    let rc = unsafe {
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None)
    };
    if rc != PDH_MORE_DATA_CODE || size == 0 || size > 16_777_216 {
        return out;
    }
    let item_size = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    let cap = (size as usize + item_size - 1) / item_size;
    let mut buf: Vec<PDH_FMT_COUNTERVALUE_ITEM_W> = vec![Default::default(); cap];
    let rc = unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut size,
            &mut count,
            Some(buf.as_mut_ptr()),
        )
    };
    if rc != 0 {
        return out;
    }
    for item in buf.iter().take(count as usize) {
        if item.FmtValue.CStatus <= 1 && !item.szName.is_null() {
            let name = unsafe { item.szName.to_string().unwrap_or_default() };
            let num = unsafe { item.FmtValue.Anonymous.doubleValue };
            if num.is_finite() {
                out.push((name, num.max(0.0)));
            }
        }
    }
    out
}
