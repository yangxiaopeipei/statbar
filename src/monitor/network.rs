use std::mem::{offset_of, size_of};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6};
use std::ptr::{addr_of, null_mut};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
use windows::Security::Authorization::AppCapabilityAccess::{
    AppCapability, AppCapabilityAccessStatus,
};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_BUFFER_OVERFLOW, ERROR_IO_PENDING, ERROR_NO_DATA,
    ERROR_SUCCESS, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::NetworkManagement::Ndis::{
    IfOperStatusDormant as IF_DORMANT, IfOperStatusDown as IF_DOWN,
    IfOperStatusLowerLayerDown as IF_LOWER_LAYER_DOWN, IfOperStatusNotPresent as IF_NOT_PRESENT,
    IfOperStatusTesting as IF_TESTING, IfOperStatusUp as IF_UP, NET_IF_ADMIN_STATUS_DOWN,
    NET_LUID_LH,
};
use windows::Win32::NetworkManagement::{IpHelper::*, WiFi::*};
use windows::Win32::Networking::WinSock::{
    FreeAddrInfoExW, GetAddrInfoExCancel, GetAddrInfoExOverlappedResult, GetAddrInfoExW,
    IpDadStateDeprecated, IpDadStatePreferred, WSACleanup, WSAStartup, ADDRESS_FAMILY, ADDRINFOEXW,
    AF_INET, AF_INET6, AF_UNSPEC, NS_DNS, SOCKADDR_IN, SOCKADDR_IN6, SOCKADDR_INET, SOCKET_ADDRESS,
    SOCK_STREAM, WSADATA,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows::Win32::System::IO::OVERLAPPED;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_NETWORK_DONE: u32 = WM_APP + 17;
pub const MAX_LATENCY_MS: u32 = 1_000;
const PROBE_INTERVAL: Duration = Duration::from_secs(10);
const DETAIL_INTERVAL: Duration = Duration::from_secs(10);
const SAMPLE_TTL: Duration = Duration::from_secs(30);
const PUBLIC_TTL: Duration = Duration::from_secs(300);
const DNS_TIMEOUT_MS: u32 = 1_250;
const ATTEMPTS: u32 = 3;
const MAX_CANDIDATES: usize = 3;
// Keep room above the maximum alert threshold so it remains observable.
const ECHO_TIMEOUT_MS: u32 = MAX_LATENCY_MS + 150;
const PING_BUDGET: Duration =
    Duration::from_millis(((MAX_CANDIDATES as u32 + ATTEMPTS - 1) * ECHO_TIMEOUT_MS + 100) as u64);

pub struct Adapter {
    pub luid: u64,
    pub name: String,
    pub kind: &'static str,
    pub status: &'static str,
    pub up: bool,
    pub hardware: bool,
    pub rx_link_bps: u64,
    pub tx_link_bps: u64,
    pub addresses: Vec<SocketAddr>,
    pub dns: Vec<SocketAddr>,
    pub gateways: Vec<SocketAddr>,
    pub wifi: Option<Wifi>,
}

pub struct Wifi {
    pub ssid: String,
    pub signal: String,
    pub band: Option<&'static str>,
    pub channel: Option<u32>,
}

pub struct PublicIps {
    pub v4: Option<IpAddr>,
    pub v6: Option<IpAddr>,
}

pub struct Probes {
    pub gateway: Probe,
    pub target: Option<Probe>,
}

impl Probes {
    pub fn gateway(&self) -> Option<&Probe> {
        self.gateway.is_fresh().then_some(&self.gateway)
    }

    pub fn target(&self) -> Option<&Probe> {
        self.target.as_ref().filter(|probe| probe.is_fresh())
    }
}

pub struct Probe {
    pub address: Option<SocketAddr>,
    pub result: ProbeResult,
    at: Option<Instant>,
}

impl Probe {
    fn is_fresh(&self) -> bool {
        self.at.is_some_and(|at| at.elapsed() < SAMPLE_TTL)
    }
}

#[derive(Debug, PartialEq)]
pub enum ProbeResult {
    NoGateway,
    InvalidTarget,
    Unresolved,
    Unavailable,
    Measured {
        rtt_ms: Option<f64>,
        lost: u32,
        sent: u32,
    },
}

/// Prints an address without its (unused) port, retaining IPv6 link-local scope IDs.
pub fn address_text(address: SocketAddr) -> String {
    match address {
        SocketAddr::V6(a) if a.scope_id() != 0 => format!("{}%{}", a.ip(), a.scope_id()),
        _ => address.ip().to_string(),
    }
}

pub fn valid_target(target: &str) -> bool {
    let target = target.trim();
    if target.is_empty() {
        return true;
    }
    if let Ok(ip) = target.parse::<IpAddr>() {
        return usable_target(ip);
    }
    let host = target.strip_suffix('.').unwrap_or(target);
    host.len() <= 253
        && !host.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn usable_target(ip: IpAddr) -> bool {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        _ => ip,
    };
    !ip.is_unspecified() && !ip.is_multicast() && ip != Ipv4Addr::BROADCAST
}

struct Job<T> {
    receiver: Option<Receiver<T>>,
    canceled: Arc<AtomicBool>,
}

impl<T: Send + 'static> Job<T> {
    fn cancel(&mut self) {
        // Keep the receiver so repeated UI changes can't enqueue unbounded workers.
        self.canceled.store(true, Ordering::Relaxed);
    }

    fn take(&mut self) -> Option<T> {
        let result = self.receiver.as_ref()?.try_recv();
        if matches!(result, Err(TryRecvError::Empty)) {
            return None;
        }
        self.receiver = None;
        (!self.canceled.load(Ordering::Relaxed))
            .then(|| result.ok())
            .flatten()
    }

    fn start(&mut self, host: HWND, work: impl FnOnce(&AtomicBool) -> T + Send + 'static) -> bool {
        if self.receiver.is_some() {
            return false;
        }
        let host = host.0 as usize;
        let (sender, receiver) = mpsc::channel();
        let canceled = Arc::new(AtomicBool::new(false));
        let worker_flag = canceled.clone();
        if std::thread::Builder::new()
            .name("statbar-network".into())
            .spawn(move || {
                let value = work(&worker_flag);
                if worker_flag.load(Ordering::Relaxed) {
                    drop(sender);
                } else {
                    let _ = sender.send(value);
                }
                unsafe {
                    let _ = PostMessageW(HWND(host as _), WM_NETWORK_DONE, WPARAM(0), LPARAM(0));
                }
            })
            .is_err()
        {
            return false;
        }
        self.receiver = Some(receiver);
        self.canceled = canceled;
        true
    }

    fn pending(&self) -> bool {
        self.receiver.is_some() && !self.canceled.load(Ordering::Relaxed)
    }
}

impl<T> Default for Job<T> {
    fn default() -> Self {
        Self {
            receiver: None,
            canceled: Arc::default(),
        }
    }
}

type Timed<T> = (Instant, T);

fn fresh<T>(value: &Option<Timed<T>>, ttl: Duration) -> Option<&T> {
    value
        .as_ref()
        .filter(|(at, _)| at.elapsed() < ttl)
        .map(|(_, value)| value)
}

#[derive(Default)]
pub struct NetworkInfo {
    target: String,
    host: Option<HWND>,
    details_disabled: bool,
    probes_disabled: bool,
    details_job: Job<Timed<Option<Vec<Adapter>>>>,
    gateway_job: Job<Probe>,
    target_job: Job<Probe>,
    public_job: Job<Timed<PublicIps>>,
    next_details: Option<Instant>,
    next_gateway: Option<Instant>,
    next_target: Option<Instant>,
    public_requested: bool,
    details: Option<Timed<Option<Vec<Adapter>>>>,
    probes: Option<Probes>,
    public: Option<Timed<PublicIps>>,
}

impl NetworkInfo {
    pub fn poll(&mut self, host: HWND, target: &str, force: bool, public_ip: bool) {
        let target_changed = self.update_target(target);
        self.collect_jobs();
        self.host = Some(host);
        let now = Instant::now();
        if fresh(&self.public, PUBLIC_TTL).is_none() {
            self.public = None;
        }
        if fresh(&self.details, SAMPLE_TTL).is_none() {
            self.details = None;
        }
        if force {
            self.next_details = None;
            // The settings path also forces refresh when saving a new target.
            if !target_changed {
                self.next_gateway = None;
            }
            self.next_target = None;
        }
        if !self.details_disabled
            && self.next_details.is_none_or(|at| now >= at)
            && self
                .details_job
                .start(host, |canceled| (Instant::now(), adapters(canceled)))
        {
            self.next_details = Some(now + DETAIL_INTERVAL);
        }
        if !self.probes_disabled {
            if self.next_gateway.is_none_or(|at| now >= at)
                && self.gateway_job.start(host, probe_gateway)
            {
                self.next_gateway = Some(now + PROBE_INTERVAL);
            }
        }
        self.start_target_if_due(host, now);
        if public_ip && !self.public_job.pending() {
            self.public = None;
            self.public_requested = true;
        }
        if self.public_requested
            && self.public_job.start(host, |canceled| {
                let v4 = (!canceled.load(Ordering::Relaxed))
                    .then(|| public_lookup("https://api.ipify.org/", true))
                    .flatten();
                let v6 = (!canceled.load(Ordering::Relaxed))
                    .then(|| public_lookup("https://api6.ipify.org/", false))
                    .flatten();
                (Instant::now(), PublicIps { v4, v6 })
            })
        {
            self.public_requested = false;
        }
    }

    fn update_target(&mut self, target: &str) -> bool {
        let target = target.trim();
        if self.target.eq_ignore_ascii_case(target) {
            return false;
        }
        self.target = target.to_ascii_lowercase();
        if let Some(probes) = &mut self.probes {
            probes.target = None;
        }
        self.target_job.cancel();
        self.next_target = None;
        true
    }

    fn start_target_if_due(&mut self, host: HWND, now: Instant) {
        if !self.probes_disabled
            && !self.target.is_empty()
            && self.next_target.is_none_or(|at| now >= at)
        {
            let target = self.target.clone();
            if self
                .target_job
                .start(host, move |canceled| probe_target(&target, canceled))
            {
                self.next_target = Some(now + PROBE_INTERVAL);
            }
        }
    }

    pub fn on_done(&mut self) {
        self.collect_jobs();
        // A replacement target starts as soon as the canceled job releases its slot.
        if self.next_target.is_none() {
            if let Some(host) = self.host {
                self.start_target_if_due(host, Instant::now());
            }
        }
    }

    fn collect_jobs(&mut self) {
        if let Some(value) = self.details_job.take() {
            self.details = Some(value);
        }
        if let Some(gateway) = self.gateway_job.take() {
            self.probes_mut().gateway = gateway;
        }
        if let Some(target) = self.target_job.take() {
            self.probes_mut().target = Some(target);
        }
        if let Some(value) = self.public_job.take() {
            self.public = Some(value);
        }
    }

    fn probes_mut(&mut self) -> &mut Probes {
        self.probes.get_or_insert_with(|| Probes {
            gateway: Probe {
                address: None,
                result: ProbeResult::Unavailable,
                at: None,
            },
            target: None,
        })
    }

    pub fn adapters(&self) -> Option<&[Adapter]> {
        fresh(&self.details, SAMPLE_TTL)?.as_deref()
    }

    pub fn details_failed(&self) -> bool {
        matches!(fresh(&self.details, SAMPLE_TTL), Some(None))
    }

    pub fn probes(&self) -> Option<&Probes> {
        self.probes
            .as_ref()
            .filter(|p| p.gateway().is_some() || p.target().is_some())
    }

    pub fn public_ips(&self) -> Option<&PublicIps> {
        fresh(&self.public, PUBLIC_TTL)
    }

    pub fn public_pending(&self) -> bool {
        self.public_requested || self.public_job.pending()
    }

    pub fn latency_sample(&self) -> Option<(Instant, f64)> {
        let probes = self.probes()?;
        let probe = if self.target.is_empty() {
            probes.gateway()?
        } else {
            probes.target()?
        };
        if let ProbeResult::Measured {
            rtt_ms: Some(ms), ..
        } = probe.result
        {
            Some((probe.at?, ms))
        } else {
            None
        }
    }

    pub fn set_details_enabled(&mut self, enabled: bool) {
        if !enabled {
            self.details = None;
            self.details_job.cancel();
            self.next_details = None;
        }
        self.details_disabled = !enabled;
    }

    pub fn set_probes_enabled(&mut self, enabled: bool) {
        if !enabled {
            self.clear_probes();
        }
        self.probes_disabled = !enabled;
    }

    fn clear_probes(&mut self) {
        self.probes = None;
        self.gateway_job.cancel();
        self.target_job.cancel();
        self.next_gateway = None;
        self.next_target = None;
    }

    pub fn clear_private(&mut self) {
        self.public = None;
        self.public_requested = false;
        self.public_job.cancel();
    }

    pub fn clear(&mut self) {
        self.clear_private();
        self.details = None;
        self.details_job.cancel();
        self.next_details = None;
        self.target.clear();
        self.clear_probes();
    }
}

fn public_lookup(url: &str, v4: bool) -> Option<IpAddr> {
    // This is the egress address as seen by the service, including any system proxy.
    let body = crate::http::get_text(url, 2600, 128).ok()?;
    parse_public_ip(&body, v4)
}

fn parse_public_ip(body: &str, v4: bool) -> Option<IpAddr> {
    let address = body.trim().parse::<IpAddr>().ok()?;
    if address.is_ipv4() != v4 {
        return None;
    }
    let global = match address {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            (1..224).contains(&a)
                && !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_documentation()
                && !(a == 100 && (64..128).contains(&b))
                && !(a == 198 && matches!(b, 18 | 19))
                && !(a == 192 && b == 0 && c == 0)
        }
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            a & 0xe000 == 0x2000 && (a, b) != (0x2001, 0x0db8) && !(a == 0x3fff && b <= 0x0fff)
        }
    };
    global.then_some(address)
}

// Return whether the interface is physical, or None if it should not be listed.
// An addressed, up tunnel participates only in the virtual-inclusive aggregation.
pub(super) fn network_interface_kind(kind: u32, flags: u8, up: bool, has_ip: bool) -> Option<bool> {
    if kind == IF_TYPE_SOFTWARE_LOOPBACK || flags & 2 != 0 {
        return None;
    }
    let hardware = kind != IF_TYPE_TUNNEL && flags & 1 != 0;
    (hardware || up && has_ip).then_some(hardware)
}

fn adapters(canceled: &AtomicBool) -> Option<Vec<Adapter>> {
    let mut size = 15 * 1024u32;
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_INCLUDE_GATEWAYS;
    for _ in 0..3 {
        if size as usize > 4 * 1024 * 1024 {
            break;
        }
        let mut buffer = vec![0u64; (size as usize).div_ceil(size_of::<u64>())];
        let start = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let status = unsafe {
            GetAdaptersAddresses(AF_UNSPEC.0.into(), flags, None, Some(start), &mut size)
        };
        match status {
            n if n == ERROR_BUFFER_OVERFLOW.0 => continue,
            n if n == ERROR_NO_DATA.0 => return Some(Vec::new()),
            n if n == ERROR_SUCCESS.0 => {}
            _ => break,
        }

        let mut results = Vec::new();
        let mut next = start;
        while let Some(raw) = unsafe { next.as_ref() } {
            if canceled.load(Ordering::Relaxed) {
                return None;
            }
            next = raw.Next;
            if raw.IfType == IF_TYPE_SOFTWARE_LOOPBACK {
                continue;
            }
            let mut row = MIB_IF_ROW2 {
                InterfaceLuid: raw.Luid,
                ..Default::default()
            };
            let row_ok = unsafe { GetIfEntry2(&mut row) == ERROR_SUCCESS };
            let flags = if row_ok {
                row.InterfaceAndOperStatusFlags._bitfield
            } else {
                0
            };
            let up = raw.OperStatus == IF_UP;
            let addresses =
                unsafe { collect_addresses(raw.FirstUnicastAddress, |a| (a.Address, a.Next)) };
            let Some(hardware) =
                network_interface_kind(raw.IfType, flags, up, !addresses.is_empty())
            else {
                continue;
            };
            let name = (!raw.FriendlyName.is_null())
                .then(|| unsafe { raw.FriendlyName.to_string().ok() })
                .flatten()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "未知网卡".into());
            let is_wifi = raw.IfType == IF_TYPE_IEEE80211;
            results.push(Adapter {
                luid: unsafe { raw.Luid.Value },
                name,
                kind: match raw.IfType {
                    IF_TYPE_IEEE80211 => "Wi-Fi",
                    IF_TYPE_ETHERNET_CSMACD => "以太网",
                    IF_TYPE_WWANPP | IF_TYPE_WWANPP2 => "移动网络",
                    IF_TYPE_PPP => "PPP",
                    IF_TYPE_TUNNEL => "隧道",
                    _ => "其他",
                },
                status: if row_ok && row.AdminStatus == NET_IF_ADMIN_STATUS_DOWN {
                    "已禁用"
                } else {
                    match raw.OperStatus {
                        IF_UP => "已连接",
                        IF_DOWN | IF_LOWER_LAYER_DOWN => "未连接",
                        IF_DORMANT => "待连接",
                        IF_TESTING => "测试中",
                        IF_NOT_PRESENT => "未就绪",
                        _ => "未知状态",
                    }
                },
                up,
                hardware,
                addresses,
                rx_link_bps: if up { raw.ReceiveLinkSpeed } else { 0 },
                tx_link_bps: if up { raw.TransmitLinkSpeed } else { 0 },
                dns: unsafe {
                    collect_addresses(raw.FirstDnsServerAddress, |a| (a.Address, a.Next))
                },
                gateways: unsafe {
                    collect_addresses(raw.FirstGatewayAddress, |a| (a.Address, a.Next))
                },
                wifi: if is_wifi && up && row_ok {
                    wifi_connection(&row.InterfaceGuid)
                } else {
                    None
                },
            });
        }
        results.sort_by(|a, b| {
            b.up.cmp(&a.up)
                .then_with(|| b.hardware.cmp(&a.hardware))
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.luid.cmp(&b.luid))
        });
        return Some(results);
    }
    None
}

unsafe fn collect_addresses<T>(
    mut next: *const T,
    entry: impl Fn(&T) -> (SOCKET_ADDRESS, *mut T),
) -> Vec<SocketAddr> {
    let mut addresses = Vec::new();
    while let Some(node) = next.as_ref() {
        let (raw, following) = entry(node);
        if let Some(address) = socket_address(raw).filter(|a| !a.ip().is_unspecified()) {
            if !addresses.contains(&address) {
                addresses.push(address);
            }
        }
        next = following;
    }
    addresses
}

pub(super) unsafe fn socket_address(raw: SOCKET_ADDRESS) -> Option<SocketAddr> {
    let ptr = raw.lpSockaddr;
    if ptr.is_null() || raw.iSockaddrLength < size_of::<u16>() as i32 {
        return None;
    }
    match (*ptr).sa_family {
        AF_INET if raw.iSockaddrLength >= size_of::<SOCKADDR_IN>() as i32 => {
            Some(from_v4(*ptr.cast()))
        }
        AF_INET6 if raw.iSockaddrLength >= size_of::<SOCKADDR_IN6>() as i32 => {
            Some(from_v6(*ptr.cast()))
        }
        _ => None,
    }
}

fn from_v4(addr: SOCKADDR_IN) -> SocketAddr {
    SocketAddr::new(
        Ipv4Addr::from(unsafe { addr.sin_addr.S_un.S_addr }.to_ne_bytes()).into(),
        0,
    )
}

fn from_v6(addr: SOCKADDR_IN6) -> SocketAddr {
    SocketAddrV6::new(
        Ipv6Addr::from(unsafe { addr.sin6_addr.u.Byte }),
        0,
        0,
        unsafe { addr.Anonymous.sin6_scope_id },
    )
    .into()
}

fn wifi_connection(guid: &GUID) -> Option<Wifi> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.ok()?;
    let info = WifiHandle::open()
        .and_then(|w| w.connection(guid))
        .or_else(|| wifi_profile(guid));
    unsafe { RoUninitialize() };
    info
}

// Windows can expose the current connection profile without granting access to BSSID data.
fn wifi_profile(guid: &GUID) -> Option<Wifi> {
    let profiles = NetworkInformation::GetConnectionProfiles().ok()?;
    for i in 0..profiles.Size().ok()? {
        let Ok(profile) = profiles.GetAt(i) else {
            continue;
        };
        if !profile.IsWlanConnectionProfile().unwrap_or(false)
            || profile
                .NetworkAdapter()
                .and_then(|a| a.NetworkAdapterId())
                .ok()
                != Some(*guid)
            || profile
                .GetNetworkConnectivityLevel()
                .unwrap_or(NetworkConnectivityLevel::None)
                == NetworkConnectivityLevel::None
        {
            continue;
        }
        let ssid = profile
            .WlanConnectionProfileDetails()
            .and_then(|w| w.GetConnectedSsid())
            .ok()
            .map(|s| s.to_string_lossy().replace(char::is_control, "\u{fffd}"))
            .unwrap_or_default();
        let bars = profile
            .GetSignalBars()
            .and_then(|b| b.Value())
            .ok()
            .filter(|&b| b <= 5);
        if ssid.is_empty() && bars.is_none() {
            return None;
        }
        let signal = bars.map_or_else(|| "—".into(), |b| format!("{b}/5 格"));
        return Some(Wifi {
            ssid,
            signal,
            channel: None,
            band: None,
        });
    }
    None
}

struct WifiHandle(HANDLE);

impl WifiHandle {
    fn open() -> Option<Self> {
        let allowed = AppCapability::Create(&HSTRING::from("wiFiControl"))
            .and_then(|cap| cap.CheckAccess())
            .is_ok_and(|status| status == AppCapabilityAccessStatus::Allowed);
        // On current Windows the first restricted WLAN call can prompt. Fail closed.
        if !allowed {
            return None;
        }
        let mut handle = HANDLE::default();
        let mut version = 0;
        (unsafe { WlanOpenHandle(2, None, &mut version, &mut handle) } == ERROR_SUCCESS.0)
            .then_some(Self(handle))
    }

    fn connection(&self, guid: &GUID) -> Option<Wifi> {
        let connection: WLAN_CONNECTION_ATTRIBUTES =
            self.query(guid, wlan_intf_opcode_current_connection)?;
        if connection.isState != wlan_interface_state_connected {
            return None;
        }
        let assoc = connection.wlanAssociationAttributes;
        let ssid = &assoc.dot11Ssid.ucSSID[..(assoc.dot11Ssid.uSSIDLength as usize).min(32)];
        let ssid = String::from_utf8_lossy(ssid)
            .chars()
            .map(|c| if c.is_control() { '\u{fffd}' } else { c })
            .collect();
        let channel = self
            .query::<u32>(guid, wlan_intf_opcode_channel_number)
            .filter(|&ch| ch != 0);
        let mut list = null_mut();
        let mut band = None;
        // Only read the cache for the current BSSID; never initiate a scan.
        unsafe {
            if WlanGetNetworkBssList(
                self.0,
                guid,
                Some(&assoc.dot11Ssid),
                assoc.dot11BssType,
                connection.wlanSecurityAttributes.bSecurityEnabled,
                None,
                &mut list,
            ) == ERROR_SUCCESS.0
                && !list.is_null()
            {
                let header = offset_of!(WLAN_BSS_LIST, wlanBssEntries);
                let count = ((*list).dwTotalSize as usize).saturating_sub(header)
                    / size_of::<WLAN_BSS_ENTRY>();
                let entries = std::slice::from_raw_parts(
                    addr_of!((*list).wlanBssEntries).cast(),
                    count.min((*list).dwNumberOfItems as usize),
                );
                band = entries
                    .iter()
                    .find(|e: &&WLAN_BSS_ENTRY| e.dot11Bssid == assoc.dot11Bssid)
                    .and_then(|entry| wifi_band(entry.ulChCenterFrequency));
                WlanFreeMemory(list.cast());
            }
        }
        Some(Wifi {
            ssid,
            signal: format!("{}%", assoc.wlanSignalQuality.min(100)),
            band,
            channel,
        })
    }

    fn query<T: Copy>(&self, guid: &GUID, opcode: WLAN_INTF_OPCODE) -> Option<T> {
        let mut bytes = 0;
        let mut data = null_mut();
        unsafe {
            let status =
                WlanQueryInterface(self.0, guid, opcode, None, &mut bytes, &mut data, None);
            if status != ERROR_SUCCESS.0 || data.is_null() {
                return None;
            }
            let value = (bytes as usize >= size_of::<T>()).then(|| data.cast::<T>().read());
            WlanFreeMemory(data);
            value
        }
    }
}

impl Drop for WifiHandle {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.0, None);
        }
    }
}

fn wifi_band(khz: u32) -> Option<&'static str> {
    match khz {
        2_400_000..=2_500_000 => Some("2.4 GHz"),
        4_900_000..=5_924_999 => Some("5 GHz"),
        5_925_000..=7_125_000 => Some("6 GHz"),
        57_000_000..=71_000_000 => Some("60 GHz"),
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct GatewayRoute {
    address: SocketAddr,
    luid: NET_LUID_LH,
    index: u32,
    metric: u32,
}

impl GatewayRoute {
    fn rank(self) -> (u32, u32) {
        (self.metric, self.index)
    }
}

fn default_gateway() -> Result<Option<GatewayRoute>, ()> {
    let mut table = null_mut();
    unsafe {
        if GetIpForwardTable2(AF_UNSPEC, &mut table) != ERROR_SUCCESS || table.is_null() {
            return Err(());
        }
        let entries = std::slice::from_raw_parts(
            addr_of!((*table).Table).cast::<MIB_IPFORWARD_ROW2>(),
            (*table).NumEntries as usize,
        );
        let mut best_v4 = None;
        let mut best_v6 = None;
        for route in entries
            .iter()
            .filter(|r| r.DestinationPrefix.PrefixLength == 0)
        {
            let family = route.NextHop.si_family;
            let mut ip_interface = MIB_IPINTERFACE_ROW {
                Family: family,
                InterfaceLuid: route.InterfaceLuid,
                ..Default::default()
            };
            if GetIpInterfaceEntry(&mut ip_interface) != ERROR_SUCCESS
                || ip_interface.Connected.0 == 0
            {
                continue;
            }
            let (best, address) = match family {
                AF_INET => (&mut best_v4, from_v4(route.NextHop.Ipv4)),
                AF_INET6 => (&mut best_v6, from_v6(route.NextHop.Ipv6)),
                _ => continue,
            };
            let candidate = GatewayRoute {
                address: scoped(address, route.InterfaceIndex),
                luid: route.InterfaceLuid,
                index: route.InterfaceIndex,
                metric: route.Metric.saturating_add(ip_interface.Metric),
            };
            keep_best_gateway(best, candidate);
        }
        FreeMibTable(table.cast());
        // On-link defaults have no remote next hop (e.g. some VPNs). Do not
        // substitute a higher-metric next hop from another interface.
        Ok(best_v4
            .filter(|r| usable_target(r.address.ip()))
            .or_else(|| best_v6.filter(|r| usable_target(r.address.ip()))))
    }
}

fn keep_best_gateway(best: &mut Option<GatewayRoute>, candidate: GatewayRoute) {
    if best.is_none_or(|old| candidate.rank() < old.rank()) {
        *best = Some(candidate);
    }
}

fn scoped(mut address: SocketAddr, index: u32) -> SocketAddr {
    if let SocketAddr::V6(a) = &mut address {
        if a.ip().is_unicast_link_local() {
            a.set_scope_id(index);
        }
    }
    address
}

impl GatewayRoute {
    fn source(self) -> Option<SocketAddr> {
        let dest = to_sockaddr(self.address);
        let mut source = SOCKADDR_INET::default();
        let mut route = MIB_IPFORWARD_ROW2::default();
        // Constrain the route lookup to the default route's interface, even
        // when several NICs can reach an identically numbered gateway.
        unsafe {
            if GetBestRoute2(
                Some(&self.luid),
                self.index,
                None,
                &dest,
                0,
                &mut route,
                &mut source,
            ) != ERROR_SUCCESS
                || route.InterfaceLuid.Value != self.luid.Value
                || route.InterfaceIndex != self.index
            {
                return None;
            }
            let candidate = match source.si_family {
                AF_INET if self.address.is_ipv4() => from_v4(source.Ipv4),
                AF_INET6 if self.address.is_ipv6() => from_v6(source.Ipv6),
                _ => return None,
            };
            if !usable_target(candidate.ip()) || candidate.ip().is_loopback() {
                return None;
            }
            // Validate that the source still belongs to this interface and is
            // assigned (do not send on a tentative, duplicate or removed IP).
            let candidate = scoped(candidate, self.index);
            let mut row = MIB_UNICASTIPADDRESS_ROW {
                Address: to_sockaddr(candidate),
                InterfaceLuid: self.luid,
                ..Default::default()
            };
            (GetUnicastIpAddressEntry(&mut row) == ERROR_SUCCESS
                && row.InterfaceIndex == self.index
                && (row.DadState == IpDadStatePreferred || row.DadState == IpDadStateDeprecated)
                && (matches!(candidate, SocketAddr::V6(a) if a.ip().is_unicast_link_local())
                    || source_ip_is_unique(candidate.ip(), source.si_family)))
            .then_some(candidate)
        }
    }
}

unsafe fn source_ip_is_unique(ip: IpAddr, family: ADDRESS_FAMILY) -> bool {
    // These ICMP APIs cannot select an interface index for an IPv4 or global
    // IPv6 source. Refuse an ambiguous binding rather than risk another NIC.
    let mut table = null_mut();
    if GetUnicastIpAddressTable(family, &mut table) != ERROR_SUCCESS || table.is_null() {
        return false;
    }
    let rows = std::slice::from_raw_parts(
        addr_of!((*table).Table).cast::<MIB_UNICASTIPADDRESS_ROW>(),
        (*table).NumEntries as usize,
    );
    let found = rows
        .iter()
        .filter(|row| match row.Address.si_family {
            AF_INET => from_v4(row.Address.Ipv4).ip() == ip,
            AF_INET6 => from_v6(row.Address.Ipv6).ip() == ip,
            _ => false,
        })
        .take(2)
        .count();
    FreeMibTable(table.cast());
    found == 1
}

fn probe_gateway(canceled: &AtomicBool) -> Probe {
    let route = match default_gateway() {
        Ok(Some(route)) => route,
        Ok(None) => return missing(ProbeResult::NoGateway),
        Err(()) => return missing(ProbeResult::Unavailable),
    };
    let Some(source) = route.source() else {
        return sampled(Some(route.address), ProbeResult::Unavailable);
    };
    measure(&[route.address], canceled, |address, timeout| {
        echo(address, Some(source), timeout)
    })
}

fn probe_target(target: &str, canceled: &AtomicBool) -> Probe {
    if !valid_target(target) {
        return missing(ProbeResult::InvalidTarget);
    }
    if canceled.load(Ordering::Relaxed) {
        return missing(ProbeResult::Unavailable);
    }
    let candidates = match target.parse::<IpAddr>() {
        Ok(ip) => vec![normalize_candidate(SocketAddr::new(ip, 0))],
        Err(_) => resolve(target, canceled),
    };
    if candidates.is_empty() {
        return missing(ProbeResult::Unresolved);
    }
    measure(&candidates, canceled, |address, timeout| {
        echo(address, None, timeout)
    })
}

fn missing(result: ProbeResult) -> Probe {
    sampled(None, result)
}

fn sampled(address: Option<SocketAddr>, result: ProbeResult) -> Probe {
    Probe {
        address,
        result,
        at: Some(Instant::now()),
    }
}

fn normalize_candidate(address: SocketAddr) -> SocketAddr {
    match address {
        SocketAddr::V6(a) => a
            .ip()
            .to_ipv4_mapped()
            .map_or(address, |ip| SocketAddr::new(ip.into(), 0)),
        _ => address,
    }
}

struct Winsock;

impl Drop for Winsock {
    fn drop(&mut self) {
        unsafe { WSACleanup() };
    }
}

struct LookupEvent(HANDLE);

impl Drop for LookupEvent {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

// The oldest lookup can finish native cancellation without holding up a new
// target, but repeated edits cannot create arbitrarily many resolver workers.
const MAX_DNS_IN_FLIGHT: usize = 2;
static DNS_IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

struct DnsSlot;

impl DnsSlot {
    fn try_acquire() -> Option<Self> {
        let mut n = DNS_IN_FLIGHT.load(Ordering::Relaxed);
        while n < MAX_DNS_IN_FLIGHT {
            match DNS_IN_FLIGHT.compare_exchange_weak(
                n,
                n + 1,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(Self),
                Err(current) => n = current,
            }
        }
        None
    }
}

impl Drop for DnsSlot {
    fn drop(&mut self) {
        DNS_IN_FLIGHT.fetch_sub(1, Ordering::Relaxed);
    }
}

fn resolve(target: &str, canceled: &AtomicBool) -> Vec<SocketAddr> {
    let deadline = Instant::now() + Duration::from_millis(u64::from(DNS_TIMEOUT_MS));
    let Some(slot) = DnsSlot::try_acquire() else {
        return Vec::new();
    };
    let (sender, receiver) = mpsc::channel();
    let native_cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&native_cancel);
    let target = target.to_owned();
    if std::thread::Builder::new()
        .name("statbar-dns".into())
        .spawn(move || {
            let _slot = slot;
            let addresses = resolve_native(&target, &worker_cancel, deadline);
            let _ = sender.send(addresses);
        })
        .is_err()
    {
        return Vec::new();
    }
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if canceled.load(Ordering::Relaxed) || remaining.is_zero() {
            native_cancel.store(true, Ordering::Relaxed);
            return Vec::new();
        }
        match receiver.recv_timeout(remaining.min(Duration::from_millis(25))) {
            Ok(addresses) => return addresses,
            Err(RecvTimeoutError::Disconnected) => return Vec::new(),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn resolve_native(target: &str, canceled: &AtomicBool, deadline: Instant) -> Vec<SocketAddr> {
    unsafe {
        let mut data = WSADATA::default();
        if canceled.load(Ordering::Relaxed) || WSAStartup(0x0202, &mut data) != 0 {
            return Vec::new();
        }
        let _winsock = Winsock;
        let Ok(event) = CreateEventW(None, true, false, PCWSTR::null()) else {
            return Vec::new();
        };
        let event = LookupEvent(event);
        let mut overlapped = OVERLAPPED {
            hEvent: event.0,
            ..Default::default()
        };
        let overlapped = &raw mut overlapped;
        let name: Vec<u16> = target.encode_utf16().chain([0]).collect();
        let hints = ADDRINFOEXW {
            ai_family: i32::from(AF_UNSPEC.0),
            ai_socktype: SOCK_STREAM.0,
            ..Default::default()
        };
        let mut result = null_mut();
        let mut handle = HANDLE::default();
        let mut status = GetAddrInfoExW(
            PCWSTR(name.as_ptr()),
            PCWSTR::null(),
            NS_DNS,
            None,
            Some(&hints),
            &raw mut result,
            None,
            Some(overlapped),
            None,
            Some(&raw mut handle),
        );
        if status == ERROR_IO_PENDING.0 as i32 {
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let wait = if canceled.load(Ordering::Relaxed) || remaining.is_zero() {
                    WAIT_TIMEOUT
                } else {
                    WaitForSingleObject(event.0, (remaining.as_millis() as u32).clamp(1, 25))
                };
                if wait == WAIT_OBJECT_0 {
                    status = GetAddrInfoExOverlappedResult(overlapped);
                    break;
                }
                if wait != WAIT_TIMEOUT
                    || canceled.load(Ordering::Relaxed)
                    || Instant::now() >= deadline
                {
                    let _ = GetAddrInfoExCancel(&handle);
                    // Cancellation also completes the overlapped request. Keep
                    // all input/output storage and the worker slot until then.
                    while WaitForSingleObject(event.0, INFINITE) != WAIT_OBJECT_0 {
                        // Do not unwind native-owned storage if the wait fails.
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    break;
                }
            }
        }
        let addresses =
            if status == 0 && !canceled.load(Ordering::Relaxed) && Instant::now() < deadline {
                let mut next = result;
                candidate_addresses(
                    std::iter::from_fn(|| {
                        let node = next.as_ref()?;
                        next = node.ai_next;
                        Some(socket_address(SOCKET_ADDRESS {
                            lpSockaddr: node.ai_addr,
                            iSockaddrLength: node.ai_addrlen.try_into().unwrap_or(0),
                        }))
                    })
                    .flatten(),
                )
            } else {
                Vec::new()
            };
        if !result.is_null() {
            FreeAddrInfoExW(Some(result));
        }
        addresses
    }
}

fn candidate_addresses(addresses: impl IntoIterator<Item = SocketAddr>) -> Vec<SocketAddr> {
    let mut candidates = Vec::<SocketAddr>::new();
    for address in addresses.into_iter().map(normalize_candidate) {
        if !usable_target(address.ip()) || candidates.contains(&address) {
            continue;
        }
        if candidates.len() < MAX_CANDIDATES {
            candidates.push(address);
        } else if candidates.iter().all(|a| a.is_ipv4() != address.is_ipv4()) {
            candidates[MAX_CANDIDATES - 1] = address;
        }
        if candidates.len() == MAX_CANDIDATES {
            if let Some(other) =
                (1..MAX_CANDIDATES).find(|&i| candidates[i].is_ipv4() != candidates[0].is_ipv4())
            {
                // Try the other family immediately after the preferred address.
                candidates[1..=other].rotate_right(1);
                break;
            }
        }
    }
    candidates
}

fn measure(
    candidates: &[SocketAddr],
    canceled: &AtomicBool,
    mut echo: impl FnMut(SocketAddr, u32) -> Result<Option<u32>, ()>,
) -> Probe {
    let deadline = Instant::now() + PING_BUDGET;
    let mut send = |address| {
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .as_millis();
        if canceled.load(Ordering::Relaxed) || remaining <= u128::from(MAX_LATENCY_MS) {
            return Err(());
        }
        echo(address, remaining.min(u128::from(ECHO_TIMEOUT_MS)) as u32)
    };

    let mut loss_only = None;
    for &address in candidates.iter().take(MAX_CANDIDATES) {
        // Only one discovery packet per candidate until one responds. Loss and
        // RTT always refer to this address, never to other candidates tried.
        let (mut sent, mut received, mut total_ms) = (0, 0, 0.0);
        for _ in 0..ATTEMPTS {
            match send(address) {
                Ok(reply) => {
                    sent += 1;
                    if let Some(ms) = reply {
                        received += 1;
                        total_ms += f64::from(ms);
                    }
                }
                Err(()) => break,
            }
            if received == 0 && candidates.len() > 1 {
                break;
            }
        }
        if sent == 0 {
            continue;
        }
        let result = ProbeResult::Measured {
            rtt_ms: (received != 0).then(|| total_ms / f64::from(received)),
            lost: sent - received,
            sent,
        };
        if received != 0 {
            return sampled(Some(address), result);
        }
        loss_only.get_or_insert_with(|| sampled(Some(address), result));
    }
    loss_only.unwrap_or_else(|| sampled(candidates.first().copied(), ProbeResult::Unavailable))
}

fn to_sockaddr(address: SocketAddr) -> SOCKADDR_INET {
    match address {
        SocketAddr::V4(addr) => {
            let mut sin = SOCKADDR_IN {
                sin_family: AF_INET,
                ..Default::default()
            };
            sin.sin_addr.S_un.S_addr = u32::from_ne_bytes(addr.ip().octets());
            SOCKADDR_INET { Ipv4: sin }
        }
        SocketAddr::V6(addr) => {
            let mut sin = SOCKADDR_IN6 {
                sin6_family: AF_INET6,
                ..Default::default()
            };
            sin.sin6_addr.u.Byte = addr.ip().octets();
            sin.Anonymous.sin6_scope_id = addr.scope_id();
            SOCKADDR_INET { Ipv6: sin }
        }
    }
}

struct IcmpHandle(HANDLE);
impl Drop for IcmpHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = IcmpCloseHandle(self.0);
        }
    }
}

fn echo(address: SocketAddr, source: Option<SocketAddr>, timeout: u32) -> Result<Option<u32>, ()> {
    let data = [0u8; 16];
    // Aligned, with room for payload and ICMP errors.
    let mut buffer = [0u64; 32];
    let reply = buffer.as_mut_ptr().cast();
    let size = size_of::<[u64; 32]>() as u32;
    unsafe {
        let (matches_address, status, rtt_ms) = match address {
            SocketAddr::V4(addr) => {
                let handle = IcmpHandle(IcmpCreateFile().map_err(|_| ())?);
                let dest = u32::from_ne_bytes(addr.ip().octets());
                let count = match source {
                    Some(SocketAddr::V4(src)) => IcmpSendEcho2Ex(
                        handle.0,
                        HANDLE::default(),
                        None,
                        None,
                        u32::from_ne_bytes(src.ip().octets()),
                        dest,
                        data.as_ptr().cast(),
                        data.len() as u16,
                        None,
                        reply,
                        size,
                        timeout,
                    ),
                    None => IcmpSendEcho(
                        handle.0,
                        dest,
                        data.as_ptr().cast(),
                        data.len() as u16,
                        None,
                        reply,
                        size,
                        timeout,
                    ),
                    _ => return Err(()),
                };
                if count == 0 {
                    return echo_error(GetLastError().0);
                }
                let echo = &*reply.cast::<ICMP_ECHO_REPLY>();
                (echo.Address == dest, echo.Status, echo.RoundTripTime)
            }
            SocketAddr::V6(addr) => {
                let handle = IcmpHandle(Icmp6CreateFile().map_err(|_| ())?);
                let source = source.unwrap_or(SocketAddr::new(Ipv6Addr::UNSPECIFIED.into(), 0));
                if !source.is_ipv6() {
                    return Err(());
                }
                let count = Icmp6SendEcho2(
                    handle.0,
                    HANDLE::default(),
                    None,
                    None,
                    &to_sockaddr(source).Ipv6,
                    &to_sockaddr(address).Ipv6,
                    data.as_ptr().cast(),
                    data.len() as u16,
                    None,
                    reply,
                    size,
                    timeout,
                );
                if count == 0 {
                    return echo_error(GetLastError().0);
                }
                let echo = &*reply.cast::<ICMPV6_ECHO_REPLY_LH>();
                let ip = Ipv6Addr::from(echo.Address.sin6_addr.map(u16::from_be));
                (ip == *addr.ip(), echo.Status, echo.RoundTripTime)
            }
        };
        Ok((matches_address && status == IP_SUCCESS).then_some(rtt_ms))
    }
}

fn echo_error(error: u32) -> Result<Option<u32>, ()> {
    match error {
        IP_REQ_TIMED_OUT
        | IP_DEST_NO_ROUTE
        | IP_DEST_ADDR_UNREACHABLE
        | IP_DEST_PROHIBITED
        | IP_DEST_PORT_UNREACHABLE
        | IP_DEST_UNREACHABLE => Ok(None),
        _ => Err(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_plain_hosts_not_urls_ports_or_unusable_addresses() {
        for target in [
            "",
            "  ",
            "gateway",
            "example.test.",
            " xn--fiqs8s.test ",
            "192.168.0.1",
            "2001:db8::1",
        ] {
            assert!(valid_target(target), "{target:?}");
        }
        for target in [
            ".",
            "a..b",
            "-x",
            "x-",
            "a_b",
            "a/b",
            "https://example.test",
            "a:53",
            "[::1]",
            "fe80::1%3",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "::",
            "::ffff:0.0.0.0",
            "1234",
        ] {
            assert!(!valid_target(target), "{target:?}");
        }
        assert!(!valid_target(&"a".repeat(64)));
        let label = "a".repeat(63);
        assert!(valid_target(&format!(
            "{label}.{label}.{label}.{}. ",
            "a".repeat(61)
        )));
        assert!(!valid_target(&format!("{label}.{label}.{label}.{label}")));
    }

    #[test]
    fn verifies_ip_family_scope_and_wifi_band_without_using_network() {
        assert_eq!(
            parse_public_ip(" 8.8.8.8\n", true),
            Some(Ipv4Addr::new(8, 8, 8, 8).into())
        );
        assert!(parse_public_ip("8.8.8.8", false).is_none());
        assert!(parse_public_ip("192.168.1.1", true).is_none());
        assert!(parse_public_ip("::ffff:8.8.8.8", false).is_none());
        assert!(parse_public_ip("2001:4860::1", false).is_some());
        assert_eq!(
            address_text("[fe80::1%19]:0".parse().unwrap()),
            "fe80::1%19"
        );
        assert_eq!(wifi_band(2_412_000), Some("2.4 GHz"));
        assert_eq!(wifi_band(5_955_000), Some("6 GHz"));
        assert_eq!(wifi_band(0), None);
    }

    #[test]
    fn only_fresh_measured_rtt_matters_and_target_failure_is_not_masked() {
        let mut info = NetworkInfo::default();
        let measured = || {
            missing(ProbeResult::Measured {
                rtt_ms: Some(0.0),
                lost: 0,
                sent: 3,
            })
        };
        info.probes_mut().gateway = measured();
        assert_eq!(info.latency_sample().map(|(_, ms)| ms), Some(0.0));
        info.update_target("Example.test");
        assert_eq!(info.latency_sample().map(|(_, ms)| ms), None);
        assert!(info.probes().and_then(Probes::gateway).is_some());
        info.probes_mut().target = Some(missing(ProbeResult::Unresolved));
        assert!(!info.update_target("example.TEST "));
        assert!(info.probes().and_then(Probes::target).is_some());
        assert_eq!(info.latency_sample().map(|(_, ms)| ms), None);
        let mut stale = measured();
        stale.at = stale.at.map(|at| at - SAMPLE_TTL);
        info.probes_mut().target = Some(stale);
        assert!(info.probes().and_then(Probes::target).is_none());
        assert_eq!(info.latency_sample().map(|(_, ms)| ms), None);
        info.probes_mut().target = Some(missing(ProbeResult::Measured {
            rtt_ms: None,
            lost: 3,
            sent: 3,
        }));
        assert_eq!(info.latency_sample().map(|(_, ms)| ms), None);
    }

    #[test]
    fn target_completion_and_changes_do_not_supersede_gateway_samples() {
        let mut info = NetworkInfo::default();
        info.update_target("old.test");
        let (send_gateway, gateway) = mpsc::channel();
        let (send_target, target) = mpsc::channel();
        info.gateway_job.receiver = Some(gateway);
        info.target_job.receiver = Some(target);
        send_gateway.send(missing(ProbeResult::NoGateway)).unwrap();
        info.on_done();
        assert!(info.probes().and_then(Probes::gateway).is_some());
        let gateway_due = Some(Instant::now() + PROBE_INTERVAL);
        info.next_gateway = gateway_due;
        info.set_details_enabled(false);
        // A force-refresh from settings must not restart the gateway when
        // only the target changed. Neither of these fake jobs touches the OS.
        info.poll(HWND::default(), "new.test", true, false);
        assert_eq!(info.next_gateway, gateway_due);
        send_target.send(missing(ProbeResult::Unresolved)).unwrap();
        info.host = None;
        info.on_done();
        assert!(info.probes().and_then(Probes::target).is_none());
        assert!(info.probes().and_then(Probes::gateway).is_some());
    }

    #[test]
    fn target_can_arrive_first_or_outlive_its_gateway_sample() {
        let mut info = NetworkInfo::default();
        info.update_target("new.test");
        let (sender, receiver) = mpsc::channel();
        info.target_job = Job {
            receiver: Some(receiver),
            ..Job::default()
        };
        sender
            .send(missing(ProbeResult::Measured {
                rtt_ms: Some(43.0),
                lost: 1,
                sent: 3,
            }))
            .unwrap();
        info.on_done();
        assert!(info.probes().and_then(Probes::gateway).is_none());
        let mut stale_gateway = missing(ProbeResult::NoGateway);
        stale_gateway.at = stale_gateway.at.map(|at| at - SAMPLE_TTL);
        info.probes_mut().gateway = stale_gateway;
        assert!(info.probes().and_then(Probes::gateway).is_none());
        assert_eq!(info.latency_sample().map(|(_, ms)| ms), Some(43.0));
    }

    #[test]
    fn route_keeps_interface_identity_and_uses_its_ipv6_scope() {
        let build = |index, metric| GatewayRoute {
            address: scoped("[fe80::1%99]:0".parse().unwrap(), index),
            luid: NET_LUID_LH {
                Value: u64::from(index) + 10,
            },
            index,
            metric,
        };
        let mut best = None;
        for route in [build(7, 40), build(11, 20), build(12, 20), build(4, 90)] {
            keep_best_gateway(&mut best, route);
        }
        let best = best.unwrap();
        assert_eq!(unsafe { best.luid.Value }, 21);
        assert_eq!(best.index, 11);
        assert_eq!(
            unsafe { from_v6(to_sockaddr(best.address).Ipv6) },
            "[fe80::1%11]:0".parse().unwrap()
        );
    }

    #[test]
    fn multi_address_probe_reports_only_the_selected_addresses_packets() {
        let v4 = "192.0.2.1:0".parse().unwrap();
        let v4_alt = "192.0.2.2:0".parse().unwrap();
        let v6 = "[2001:db8::1]:0".parse().unwrap();
        let candidates = candidate_addresses([
            v4,
            "[::ffff:192.0.2.1]:0".parse().unwrap(),
            v4_alt,
            "192.0.2.3:0".parse().unwrap(),
            v6,
        ]);
        assert_eq!(candidates, [v4, v6, v4_alt]);
        let mut sent = Vec::new();
        let mut responses = [None, Some(MAX_LATENCY_MS), None, Some(MAX_LATENCY_MS)].into_iter();
        let result = measure(&candidates, &AtomicBool::new(false), |address, timeout| {
            assert!(timeout > MAX_LATENCY_MS && timeout <= ECHO_TIMEOUT_MS);
            sent.push(address);
            Ok(responses.next().unwrap())
        });
        assert_eq!(result.address, Some(v6));
        assert_eq!(sent, [v4, v6, v6, v6]);
        assert_eq!(
            result.result,
            ProbeResult::Measured {
                rtt_ms: Some(f64::from(MAX_LATENCY_MS)),
                lost: 1,
                sent: 3,
            }
        );
    }

    #[test]
    fn no_reply_never_fabricates_latency_and_cancellation_stops_sending() {
        let address = "192.0.2.1:0".parse().unwrap();
        let canceled = AtomicBool::new(false);
        let sample = measure(&[address], &canceled, |_, _| echo_error(IP_REQ_TIMED_OUT));
        assert_eq!(
            sample.result,
            ProbeResult::Measured {
                rtt_ms: None,
                lost: 3,
                sent: 3
            }
        );
        let mut calls = 0;
        measure(&[address], &canceled, |_, _| {
            calls += 1;
            canceled.store(true, Ordering::Relaxed);
            Ok(None)
        });
        assert_eq!(calls, 1);
    }

    #[test]
    fn active_ip_tunnels_are_virtual_not_physical() {
        assert_eq!(
            network_interface_kind(IF_TYPE_TUNNEL, 0, true, true),
            Some(false)
        );
        assert_eq!(
            network_interface_kind(IF_TYPE_TUNNEL, 1, true, true),
            Some(false)
        );
        assert_eq!(network_interface_kind(IF_TYPE_TUNNEL, 1, true, false), None);
        assert_eq!(network_interface_kind(IF_TYPE_TUNNEL, 0, false, true), None);
        assert_eq!(network_interface_kind(IF_TYPE_TUNNEL, 2, true, true), None);
        assert_eq!(
            network_interface_kind(IF_TYPE_ETHERNET_CSMACD, 1, true, true),
            Some(true)
        );
    }

    #[test]
    fn dns_worker_limit_covers_pending_native_cancellation() {
        let first = DnsSlot::try_acquire().unwrap();
        let second = DnsSlot::try_acquire().unwrap();
        assert!(DnsSlot::try_acquire().is_none());
        drop(first);
        assert!(DnsSlot::try_acquire().is_some());
        drop(second);
    }

    #[test]
    fn disabling_probes_drops_the_inflight_result_without_starting_a_new_probe() {
        let mut info = NetworkInfo::default();
        let (gateway_done, gateway_receiver) = mpsc::channel();
        let (target_done, target_receiver) = mpsc::channel();
        info.gateway_job.receiver = Some(gateway_receiver);
        info.target_job.receiver = Some(target_receiver);
        info.set_probes_enabled(false);
        info.set_details_enabled(false);
        gateway_done.send(missing(ProbeResult::NoGateway)).unwrap();
        target_done.send(missing(ProbeResult::Unresolved)).unwrap();
        info.poll(HWND::default(), "example.test", true, false);
        assert!(info.probes().is_none());
        assert!(info.gateway_job.receiver.is_none());
        assert!(info.target_job.receiver.is_none());
        assert!(info.public_job.receiver.is_none());
    }

    #[test]
    fn clearing_private_ip_rejects_an_inflight_result_but_preserves_probes() {
        let mut info = NetworkInfo::default();
        let (sender, receiver) = mpsc::channel();
        info.public_job.receiver = Some(receiver);
        info.public = Some((Instant::now(), PublicIps { v4: None, v6: None }));
        info.probes_mut().gateway = missing(ProbeResult::NoGateway);
        info.clear_private();
        sender
            .send((
                Instant::now(),
                PublicIps {
                    v4: Some(Ipv4Addr::new(8, 8, 8, 8).into()),
                    v6: None,
                },
            ))
            .unwrap();
        info.on_done();
        assert!(info.public_ips().is_none());
        assert!(info.probes().is_some());
        assert!(!info.public_pending());
    }
}
