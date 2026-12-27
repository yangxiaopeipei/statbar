use std::collections::HashMap;
use std::mem::{offset_of, size_of};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6};
use std::ptr::{addr_of, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{w, GUID, HSTRING, PCWSTR, PWSTR};
use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
use windows::Security::Authorization::AppCapabilityAccess::{
    AppCapability, AppCapabilityAccessStatus,
};
use windows::Win32::Foundation::{
    ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, HANDLE, HWND,
    LPARAM, WPARAM,
};
use windows::Win32::NetworkManagement::Ndis::{
    IfOperStatusDormant as IF_DORMANT, IfOperStatusDown as IF_DOWN,
    IfOperStatusLowerLayerDown as IF_LOWER_LAYER_DOWN, IfOperStatusNotPresent as IF_NOT_PRESENT,
    IfOperStatusTesting as IF_TESTING, IfOperStatusUp as IF_UP, NET_IF_ADMIN_STATUS_DOWN,
};
use windows::Win32::NetworkManagement::{IpHelper::*, WiFi::*};
use windows::Win32::Networking::WinSock::{
    IpDadStatePreferred, AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN,
    SOCKADDR_IN6, SOCKET_ADDRESS,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::config::{CustomService, MAX_CUSTOM_SERVICES};

pub const WM_NETWORK_DONE: u32 = WM_APP + 17;
const DETAIL_INTERVAL: Duration = Duration::from_secs(10);
const SAMPLE_TTL: Duration = Duration::from_secs(30);
const PUBLIC_TTL: Duration = Duration::from_secs(300);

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpEndpoint {
    pub ip: IpAddr,
    pub country_code: Option<String>,
    pub location: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PublicIps {
    pub direct: Option<IpEndpoint>,
    pub v4: Option<IpEndpoint>,
    pub v6: Option<IpAddr>,
}

#[derive(Clone, Copy)]
pub struct Service {
    pub id: &'static str,
    pub name: &'static str,
    pub host: &'static str,
}

pub const SERVICES: [Service; 9] = [
    Service { id: "google", name: "Google", host: "www.google.com" },
    Service { id: "github", name: "GitHub", host: "github.com" },
    Service { id: "chatgpt", name: "ChatGPT", host: "chatgpt.com" },
    Service { id: "claude", name: "Claude", host: "claude.ai" },
    Service { id: "gemini", name: "Gemini", host: "gemini.google.com" },
    Service { id: "bilibili", name: "哔哩哔哩", host: "www.bilibili.com" },
    Service { id: "baidu", name: "百度", host: "www.baidu.com" },
    Service { id: "taobao", name: "淘宝", host: "www.taobao.com" },
    Service { id: "jd", name: "京东", host: "www.jd.com" },
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ServiceStatus {
    #[default]
    Pending,
    Response { ms: u32, code: u32 },
    Failed,
}

#[derive(Default)]
struct ServiceCheck {
    // A preset ID or a normalized custom URL. An empty key means the slot is free.
    key: String,
    job: Job<ServiceStatus>,
    status: ServiceStatus,
    last_started: Option<Instant>,
}

impl ServiceCheck {
    fn clear(&mut self) {
        self.job.cancel();
        self.key.clear();
        self.status = ServiceStatus::Pending;
        self.last_started = None;
    }

    fn begin_if_due(&mut self, now: Instant, interval_secs: u32) -> bool {
        if self.key.is_empty() || self.job.receiver.is_some() {
            return false;
        }
        let due = interval_secs != 0 && self.last_started.is_some_and(|at| {
            now.saturating_duration_since(at) >= Duration::from_secs(u64::from(interval_secs))
        });
        if self.status != ServiceStatus::Pending && !due {
            return false;
        }
        // Keep the previous reading visible while the scheduled refresh runs.
        self.last_started = Some(now);
        true
    }

    fn poll(&mut self, host: HWND, now: Instant, interval_secs: u32) {
        if let Some(result) = self.job.take() {
            self.status = result;
        }
        if !self.begin_if_due(now, interval_secs) {
            return;
        }
        let url = SERVICES.iter().find(|s| s.id == self.key)
            .map_or_else(|| self.key.clone(), |s| format!("https://{}/", s.host));
        if !self.job.start(host, move |canceled| {
            if canceled.load(Ordering::Relaxed) {
                return ServiceStatus::Failed;
            }
            match crate::http::probe_service(&url) {
                Some((ms, code)) => ServiceStatus::Response { ms, code },
                None => ServiceStatus::Failed,
            }
        }) {
            self.status = ServiceStatus::Failed;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyMode {
    Direct,
    SystemProxy,
    Tun,
    TunAndSystemProxy,
}

impl ProxyMode {
    fn resolve(tun_up: bool, system_proxy: bool) -> Self {
        match (tun_up, system_proxy) {
            (true, true) => Self::TunAndSystemProxy,
            (true, false) => Self::Tun,
            (false, true) => Self::SystemProxy,
            (false, false) => Self::Direct,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Direct => "直连",
            Self::SystemProxy => "系统代理",
            Self::Tun => "TUN 模式",
            Self::TunAndSystemProxy => "TUN + 代理",
        }
    }

    pub fn is_proxied(self) -> bool {
        !matches!(self, Self::Direct)
    }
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
    host: Option<HWND>,
    details_disabled: bool,
    pub active_adapter: Option<u64>,
    pub show_all_addresses: bool,
    pub show_disconnected: bool,
    details_job: Job<Timed<Option<Vec<Adapter>>>>,
    public_job: Job<Timed<PublicIps>>,
    services: [ServiceCheck; SERVICES.len() + MAX_CUSTOM_SERVICES],
    next_details: Option<Instant>,
    public_requested: bool,
    public_auto_queried: bool,
    details: Option<Timed<Option<Vec<Adapter>>>>,
    public: Option<Timed<PublicIps>>,
}

impl NetworkInfo {
    /// Zero disables periodic checks but still measures on open and manual refresh.
    pub fn sync_services(
        &mut self,
        host: HWND,
        enabled: &[String],
        custom: &[CustomService],
        force: bool,
        interval_secs: u32,
    ) {
        self.host = Some(host);
        let now = Instant::now();
        let active = SERVICES.iter()
            .filter(|s| enabled.iter().any(|id| id == s.id))
            .map(|s| s.id)
            .chain(custom.iter().take(MAX_CUSTOM_SERVICES).filter(|s| s.enabled).map(|s| s.url.as_str()));
        // Keep slots by destination, even if an earlier custom row was removed.
        for check in &mut self.services {
            if !check.key.is_empty() && (force || !active.clone().any(|key| key == check.key)) {
                check.clear();
            }
        }
        for key in active {
            if let Some(check) = self.service_slot(key) {
                check.poll(host, now, interval_secs);
            }
        }
    }

    fn service_slot(&mut self, key: &str) -> Option<&mut ServiceCheck> {
        let i = self.services.iter().position(|s| s.key == key)
            .or_else(|| self.services.iter().position(|s| s.key.is_empty()))?;
        let check = &mut self.services[i];
        if check.key.is_empty() {
            check.key.push_str(key);
        }
        Some(check)
    }

    pub fn service_status(&self, key: &str) -> ServiceStatus {
        self.services.iter().find(|s| s.key == key)
            .map(|s| s.status)
            .unwrap_or(ServiceStatus::Pending)
    }

    #[cfg(test)]
    pub fn set_service_preview(&mut self, key: &str, status: ServiceStatus) {
        self.service_slot(key).unwrap().status = status;
    }

    pub fn poll(&mut self, host: HWND, force: bool, public_ip: bool) {
        self.on_done();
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
        }
        if !self.details_disabled
            && self.next_details.is_none_or(|at| now >= at)
            && self
                .details_job
                .start(host, |canceled| (Instant::now(), adapters(canceled)))
        {
            self.next_details = Some(now + DETAIL_INTERVAL);
        }
        if public_ip && !self.public_job.pending() {
            // Keep previously fetched IPs visible while refreshing so they don't vanish on click.
            self.public_requested = true;
            self.public_auto_queried = true;
        }
        if self.public_requested
            && self.public_job.start(host, |canceled| {
                let (direct, v4, v6) = std::thread::scope(|scope| {
                    let direct = scope.spawn(|| {
                        (!canceled.load(Ordering::Relaxed))
                            .then(direct_lookup)
                            .flatten()
                    });
                    let v4 = scope.spawn(|| {
                        (!canceled.load(Ordering::Relaxed))
                            .then(egress_v4_lookup)
                            .flatten()
                    });
                    let v6 = scope.spawn(|| {
                        (!canceled.load(Ordering::Relaxed))
                            .then(|| public_lookup("https://api6.ipify.org/", false))
                            .flatten()
                    });
                    (
                        direct.join().ok().flatten(),
                        v4.join().ok().flatten(),
                        v6.join().ok().flatten(),
                    )
                });
                (Instant::now(), PublicIps { direct, v4, v6 })
            })
        {
            self.public_requested = false;
        }
    }

    pub fn on_done(&mut self) {
        if let Some(host) = self.host {
            // Completion messages can unblock a replacement, but only sync_services
            // knows whether the diagnostics card is still open for periodic checks.
            let now = Instant::now();
            for check in &mut self.services {
                check.poll(host, now, 0);
            }
        }
        if let Some(value) = self.details_job.take() {
            self.details = Some(value);
        }
        if let Some((at, next)) = self.public_job.take() {
            // Preserve the last known endpoint if a refresh briefly fails on one provider.
            if let Some((_, prev)) = self.public.take() {
                self.public = Some((
                    at,
                    PublicIps {
                        direct: next.direct.or(prev.direct),
                        v4: next.v4.or(prev.v4),
                        v6: next.v6.or(prev.v6),
                    },
                ));
            } else {
                self.public = Some((at, next));
            }
        }
    }

    pub fn adapters(&self) -> Option<&[Adapter]> {
        fresh(&self.details, SAMPLE_TTL)?.as_deref()
    }

    pub fn details_failed(&self) -> bool {
        matches!(fresh(&self.details, SAMPLE_TTL), Some(None))
    }

    pub fn public_ips(&self) -> Option<&PublicIps> {
        fresh(&self.public, PUBLIC_TTL)
    }

    pub fn public_pending(&self) -> bool {
        self.public_requested || self.public_job.pending()
    }

    pub fn proxy_mode(&self) -> ProxyMode {
        let tun_up = self.adapters().is_some_and(|list| {
            list.iter()
                .any(|a| a.up && matches!(a.kind, "隧道" | "虚拟网卡"))
        });
        ProxyMode::resolve(tun_up, system_proxy_enabled())
    }

    pub fn set_details_enabled(&mut self, enabled: bool) {
        if !enabled {
            self.details = None;
            self.details_job.cancel();
            self.next_details = None;
            self.active_adapter = None;
            self.show_all_addresses = false;
            self.show_disconnected = false;
        }
        self.details_disabled = !enabled;
    }

    pub fn needs_auto_public(&self) -> bool {
        !self.public_auto_queried && self.public_ips().is_none() && !self.public_pending()
    }

    #[cfg(test)]
    pub fn set_preview_adapters(&mut self, adapters: Vec<Adapter>) {
        self.details = Some((Instant::now(), Some(adapters)));
    }

    #[cfg(test)]
    pub fn set_preview_data(&mut self, public: PublicIps) {
        self.public = Some((Instant::now(), public));
        self.public_auto_queried = true;
    }

    pub fn clear_private(&mut self) {
        for check in &mut self.services {
            check.clear();
        }
        self.public = None;
        self.public_requested = false;
        self.public_auto_queried = false;
        self.public_job.cancel();
    }

    pub fn clear(&mut self) {
        self.clear_private();
        self.details = None;
        self.details_job.cancel();
        self.next_details = None;
        self.active_adapter = None;
        self.show_all_addresses = false;
        self.show_disconnected = false;
    }
}

fn system_proxy_enabled() -> bool {
    let subkey = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings");
    let mut enable = 0u32;
    let mut size = size_of::<u32>() as u32;
    let proxy_on = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey,
            w!("ProxyEnable"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut enable).cast()),
            Some(&mut size),
        ) == ERROR_SUCCESS
            && enable != 0
    };
    if proxy_on {
        return true;
    }
    let mut buf = [0u16; 256];
    let mut bytes = (buf.len() * size_of::<u16>()) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey,
            w!("AutoConfigURL"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        ) == ERROR_SUCCESS
            && buf.iter().take_while(|&&c| c != 0).any(|&c| c > b' ' as u16)
    }
}

fn direct_lookup() -> Option<IpEndpoint> {
    // Bypass Windows system proxy and query CN-routed services so split-tunnel rules send it DIRECT.
    let ipip = crate::http::get_text_direct("https://myip.ipip.net/json", 2600, 1024)
        .ok()
        .and_then(|body| parse_ipip_json(&body));
    if let Some(ep) = ipip.as_ref().filter(|e| e.ip.is_ipv4()) {
        return Some(ep.clone());
    }
    // On dual-stack connections myip.ipip.net may return IPv6; prefer IPv4 from oray while keeping
    // ipip's richer region/ISP metadata when available.
    let oray_v4 = crate::http::get_text_direct("https://ddns.oray.com/checkip", 2600, 256)
        .ok()
        .and_then(|body| parse_oray_checkip(&body));
    merge_direct_prefer_v4(ipip, oray_v4)
}

fn merge_direct_prefer_v4(
    ipip: Option<IpEndpoint>,
    oray_v4: Option<IpEndpoint>,
) -> Option<IpEndpoint> {
    match (ipip, oray_v4) {
        (Some(ep), _) if ep.ip.is_ipv4() => Some(ep),
        (Some(meta), Some(v4)) => Some(IpEndpoint {
            ip: v4.ip,
            country_code: meta.country_code,
            location: meta.location,
        }),
        (Some(v6), None) => Some(v6),
        (None, Some(v4)) => Some(v4),
        (None, None) => None,
    }
}

fn parse_oray_checkip(body: &str) -> Option<IpEndpoint> {
    let raw = body
        .split_once(':')
        .map_or(body.trim(), |(_, rest)| rest.trim());
    let ip = parse_public_ip(raw, true)?;
    Some(IpEndpoint {
        ip,
        country_code: None,
        location: None,
    })
}

fn egress_v4_lookup() -> Option<IpEndpoint> {
    if let Ok(body) = crate::http::get_text("https://api-ipv4.ip.sb/geoip", 2600, 2048) {
        if let Some(endpoint) = parse_ipsb_geoip(&body) {
            return Some(endpoint);
        }
    }
    public_lookup("https://api.ipify.org/", true).map(|ip| IpEndpoint {
        ip,
        country_code: None,
        location: None,
    })
}

fn cn_region_code(name: &str) -> Option<&'static str> {
    match name.trim() {
        "中国" => Some("CN"),
        "香港" | "中国香港" => Some("HK"),
        "台湾" | "中国台湾" => Some("TW"),
        "澳门" | "中国澳门" => Some("MO"),
        "美国" => Some("US"),
        "日本" => Some("JP"),
        "新加坡" => Some("SG"),
        "韩国" => Some("KR"),
        "英国" => Some("GB"),
        "德国" => Some("DE"),
        "法国" => Some("FR"),
        "荷兰" => Some("NL"),
        "加拿大" => Some("CA"),
        "澳大利亚" => Some("AU"),
        "俄罗斯" => Some("RU"),
        "越南" => Some("VN"),
        "泰国" => Some("TH"),
        "马来西亚" => Some("MY"),
        "印度" => Some("IN"),
        _ => None,
    }
}

fn parse_ipip_json(body: &str) -> Option<IpEndpoint> {
    let val: serde_json::Value = serde_json::from_str(body).ok()?;
    if val.get("ret").and_then(|v| v.as_str()) != Some("ok") {
        return None;
    }
    let data = val.get("data")?;
    // Accept both IPv4 and IPv6 because dual-stack networks may reach myip.ipip.net over IPv6.
    let ip = parse_global_ip(data.get("ip")?.as_str()?)?;
    let (country_code, location) =
        data.get("location")
            .and_then(|v| v.as_array())
            .map_or((None, None), |arr| {
                let first_country = arr
                    .first()
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .unwrap_or("");
                let sub_region = arr
                    .get(1)
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .unwrap_or("");
                let code = if first_country == "中国" {
                    cn_region_code(sub_region)
                        .filter(|c| matches!(*c, "HK" | "TW" | "MO"))
                        .or(Some("CN"))
                } else {
                    cn_region_code(first_country)
                }
                .map(str::to_string);

                let mut region = Vec::new();
                let mut isp = None;
                for (idx, item) in arr.iter().enumerate() {
                    let text = item.as_str().map(str::trim).unwrap_or("");
                    if text.is_empty() {
                        continue;
                    }
                    if idx == 4 {
                        isp = Some(text);
                    } else if idx == 0 && code.as_deref() == Some("CN") && text == "中国" {
                        continue;
                    } else if region.last().copied() != Some(text) {
                        region.push(text);
                    }
                }
                if region.is_empty() && !first_country.is_empty() && isp.is_none() {
                    region.push(first_country);
                }
                let region_text = region.join(" ");
                let loc = match (region_text.is_empty(), isp) {
                    (false, Some(isp)) => Some(format!("{region_text} · {isp}")),
                    (false, None) => Some(region_text),
                    (true, Some(isp)) => Some(isp.to_string()),
                    (true, None) => (!first_country.is_empty()).then(|| first_country.to_string()),
                };
                (code, loc)
            });
    Some(IpEndpoint {
        ip,
        country_code,
        location,
    })
}

fn parse_ipsb_geoip(body: &str) -> Option<IpEndpoint> {
    let val: serde_json::Value = serde_json::from_str(body).ok()?;
    let ip = parse_public_ip(val.get("ip")?.as_str()?, true)?;
    let city = val
        .get("city")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let raw_code = val
        .get("country_code")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_alphabetic()))
        .map(str::to_ascii_uppercase);
    let country = val
        .get("country")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let org = val
        .get("isp")
        .or_else(|| val.get("organization"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let place = match (city, &raw_code, country) {
        (Some(c), Some(_), _) => Some(c.to_string()),
        (Some(c), None, Some(co)) => Some(format!("{c}, {co}")),
        (Some(c), None, None) => Some(c.to_string()),
        (None, Some(_), Some(co)) => Some(co.to_string()),
        (None, Some(cc), None) => Some(cc.clone()),
        (None, None, Some(co)) => Some(co.to_string()),
        (None, None, None) => None,
    };
    let location = match (place, org) {
        (Some(p), Some(o)) => Some(format!("{p} · {o}")),
        (Some(p), None) => Some(p),
        (None, Some(o)) => Some(o.to_string()),
        (None, None) => None,
    };
    Some(IpEndpoint {
        ip,
        country_code: raw_code,
        location,
    })
}

fn public_lookup(url: &str, v4: bool) -> Option<IpAddr> {
    // This is the egress address as seen by the service, including any system proxy.
    let body = crate::http::get_text(url, 2600, 128).ok()?;
    parse_public_ip(&body, v4)
}

fn parse_public_ip(body: &str, v4: bool) -> Option<IpAddr> {
    let address = parse_global_ip(body)?;
    (address.is_ipv4() == v4).then_some(address)
}

fn parse_global_ip(body: &str) -> Option<IpAddr> {
    let address = body.trim().parse::<IpAddr>().ok()?;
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

const NCF_HIDDEN: u32 = 0x0000_0008;

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn format_guid(guid: &GUID) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        guid.data1,
        guid.data2,
        guid.data3,
        guid.data4[0],
        guid.data4[1],
        guid.data4[2],
        guid.data4[3],
        guid.data4[4],
        guid.data4[5],
        guid.data4[6],
        guid.data4[7],
    )
}

/// Reads Net class registry entries (`NetCfgInstanceId` -> `Characteristics`) so we can hide
/// NCF_HIDDEN adapters and disconnected WDI/Wi-Fi Direct auxiliary ports that Windows hides.
fn read_net_class_characteristics() -> HashMap<String, u32> {
    let mut map = HashMap::new();
    let mut hkey = HKEY::default();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!("SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e972-e325-11ce-bfc1-08002be10318}"),
            0,
            KEY_READ,
            &mut hkey,
        )
    };
    if status != ERROR_SUCCESS {
        return map;
    }
    let key = RegKey(hkey);
    let mut name_buf = [0u16; 64];
    let mut id_buf = [0u16; 64];
    let mut index = 0u32;
    loop {
        let mut name_len = name_buf.len() as u32;
        let rc = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                PWSTR(name_buf.as_mut_ptr()),
                &mut name_len,
                None,
                PWSTR::null(),
                None,
                None,
            )
        };
        index += 1;
        if rc == ERROR_NO_MORE_ITEMS {
            break;
        }
        if rc != ERROR_SUCCESS || name_len == 0 {
            continue;
        }
        let subkey = PCWSTR(name_buf.as_ptr());
        let mut id_bytes = (id_buf.len() * size_of::<u16>()) as u32;
        let id_ok = unsafe {
            RegGetValueW(
                key.0,
                subkey,
                w!("NetCfgInstanceId"),
                RRF_RT_REG_SZ,
                None,
                Some(id_buf.as_mut_ptr().cast()),
                Some(&mut id_bytes),
            ) == ERROR_SUCCESS
        };
        if !id_ok {
            continue;
        }
        let chars_len = (id_bytes as usize / size_of::<u16>()).min(id_buf.len());
        let end = id_buf[..chars_len]
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(chars_len);
        let id = String::from_utf16_lossy(&id_buf[..end])
            .trim()
            .to_ascii_uppercase();
        if id.is_empty() {
            continue;
        }
        let mut characteristics = 0u32;
        let mut dword_size = size_of::<u32>() as u32;
        unsafe {
            let _ = RegGetValueW(
                key.0,
                subkey,
                w!("Characteristics"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut characteristics).cast()),
                Some(&mut dword_size),
            );
        }
        map.insert(id, characteristics);
    }
    map
}

fn is_hidden_adapter(
    guid: &GUID,
    hardware: bool,
    up: bool,
    class_chars: &HashMap<String, u32>,
) -> bool {
    if class_chars.is_empty() {
        return false;
    }
    match class_chars.get(&format_guid(guid)) {
        Some(&chars) => chars & NCF_HIDDEN != 0,
        // Disconnected hardware-flagged adapters absent from the Net device class are internal
        // WDI/Wi-Fi Direct/MLO auxiliary ports (e.g. WLAN 3/4) that Windows marks Hidden=True.
        None => hardware && !up,
    }
}

/// Filters out Windows' obsolete RFC 3879 site-local stateless DNS placeholder addresses
/// (`fec0:0:0:ffff::1` .. `::3`) returned by `GetAdaptersAddresses` when no IPv6 DNS is set.
fn is_placeholder_dns(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V6(v6) => {
            let [a, b, c, d, e, f, g, h] = v6.segments();
            a == 0xfec0
                && b == 0
                && c == 0
                && d == 0xffff
                && e == 0
                && f == 0
                && g == 0
                && (1..=3).contains(&h)
        }
        IpAddr::V4(_) => false,
    }
}

fn valid_link_bps(bps: u64) -> u64 {
    if bps == u64::MAX {
        0
    } else {
        bps
    }
}

fn adapter_kind(if_type: u32) -> &'static str {
    match if_type {
        IF_TYPE_IEEE80211 => "Wi-Fi",
        IF_TYPE_ETHERNET_CSMACD => "以太网",
        IF_TYPE_WWANPP | IF_TYPE_WWANPP2 => "移动网络",
        IF_TYPE_PPP => "PPP",
        IF_TYPE_TUNNEL => "隧道",
        IF_TYPE_PROP_VIRTUAL => "虚拟网卡",
        _ => "其他",
    }
}

fn adapters(canceled: &AtomicBool) -> Option<Vec<Adapter>> {
    let mut size = 15 * 1024u32;
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_INCLUDE_GATEWAYS;
    let class_chars = read_net_class_characteristics();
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
            // Disconnected adapters carry tentative APIPA / deprecated link-local IPs and stale DNS.
            let addresses = if up {
                unsafe { collect_unicast_addresses(raw.FirstUnicastAddress) }
            } else {
                Vec::new()
            };
            let Some(hardware) =
                network_interface_kind(raw.IfType, flags, up, !addresses.is_empty())
            else {
                continue;
            };
            if row_ok && is_hidden_adapter(&row.InterfaceGuid, hardware, up, &class_chars) {
                continue;
            }
            let name = (!raw.FriendlyName.is_null())
                .then(|| unsafe { raw.FriendlyName.to_string().ok() })
                .flatten()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "未知网卡".into());
            let is_wifi = raw.IfType == IF_TYPE_IEEE80211;
            let dns = if up {
                unsafe {
                    collect_addresses(raw.FirstDnsServerAddress, |a| (a.Address, a.Next))
                        .into_iter()
                        .filter(|a| !is_placeholder_dns(a.ip()))
                        .collect()
                }
            } else {
                Vec::new()
            };
            let gateways = if up {
                unsafe { collect_addresses(raw.FirstGatewayAddress, |a| (a.Address, a.Next)) }
            } else {
                Vec::new()
            };
            results.push(Adapter {
                luid: unsafe { raw.Luid.Value },
                name,
                kind: adapter_kind(raw.IfType),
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
                rx_link_bps: if up { valid_link_bps(raw.ReceiveLinkSpeed) } else { 0 },
                tx_link_bps: if up { valid_link_bps(raw.TransmitLinkSpeed) } else { 0 },
                dns,
                gateways,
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

unsafe fn collect_unicast_addresses(
    mut next: *const IP_ADAPTER_UNICAST_ADDRESS_LH,
) -> Vec<SocketAddr> {
    let mut addresses = Vec::new();
    while let Some(node) = next.as_ref() {
        if node.DadState == IpDadStatePreferred {
            if let Some(address) = socket_address(node.Address).filter(|a| !a.ip().is_unspecified())
            {
                if !addresses.contains(&address) {
                    addresses.push(address);
                }
            }
        }
        next = node.Next;
    }
    addresses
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_placeholder_dns_hidden_adapters_and_unknown_link_speeds() {
        assert!(is_placeholder_dns("fec0:0:0:ffff::1".parse().unwrap()));
        assert!(is_placeholder_dns("fec0:0:0:ffff::2".parse().unwrap()));
        assert!(is_placeholder_dns("fec0:0:0:ffff::3".parse().unwrap()));
        assert!(!is_placeholder_dns("fec0:0:0:ffff::4".parse().unwrap()));
        assert!(!is_placeholder_dns("fe80::1".parse().unwrap()));
        assert!(!is_placeholder_dns("192.168.31.1".parse().unwrap()));

        assert_eq!(valid_link_bps(u64::MAX), 0);
        assert_eq!(valid_link_bps(1_000_000_000), 1_000_000_000);
        assert_eq!(adapter_kind(IF_TYPE_PROP_VIRTUAL), "虚拟网卡");

        let real_wifi = GUID::from_u128(0x45258a1d_ea27_4725_8759_1b959216ae52);
        let hidden_vswitch = GUID::from_u128(0x6385c4fb_ef7e_4922_a685_514956ba0349);
        let aux_wdi = GUID::from_u128(0x02c08ef3_8e4b_4289_96e7_1b763339ad84);
        assert_eq!(
            format_guid(&real_wifi),
            "{45258A1D-EA27-4725-8759-1B959216AE52}"
        );

        let mut class_chars = HashMap::new();
        assert!(!is_hidden_adapter(&aux_wdi, true, false, &class_chars));

        class_chars.insert(format_guid(&real_wifi), 0x84);
        class_chars.insert(format_guid(&hidden_vswitch), 0x29);
        assert!(!is_hidden_adapter(&real_wifi, true, false, &class_chars));
        assert!(!is_hidden_adapter(&real_wifi, true, true, &class_chars));
        assert!(is_hidden_adapter(&hidden_vswitch, false, true, &class_chars));
        assert!(is_hidden_adapter(&aux_wdi, true, false, &class_chars));
        assert!(!is_hidden_adapter(&aux_wdi, true, true, &class_chars));
        assert!(!is_hidden_adapter(&aux_wdi, false, true, &class_chars));

        if let Some(live) = adapters(&AtomicBool::new(false)) {
            for a in &live {
                assert_ne!(a.rx_link_bps, u64::MAX);
                assert_ne!(a.tx_link_bps, u64::MAX);
                for dns in &a.dns {
                    assert!(!is_placeholder_dns(dns.ip()), "placeholder DNS on {}", a.name);
                }
                if !a.up {
                    assert!(a.addresses.is_empty(), "disconnected {} had addresses", a.name);
                    assert!(a.dns.is_empty(), "disconnected {} had dns", a.name);
                    assert!(a.gateways.is_empty(), "disconnected {} had gateways", a.name);
                }
            }
        }
    }

    #[test]
    fn validates_plain_hosts_not_urls_ports_or_unusable_addresses() {
        for target in [
            "gateway",
            "example.test.",
            " xn--fiqs8s.test ",
            "192.168.0.1",
            "2001:db8::1",
        ] {
            assert!(valid_target(target), "{target:?}");
        }
        for target in [
            "",
            "  ",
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
            parse_ipip_json(r#"{"ret":"ok","data":{"ip":"36.251.238.10","location":["中国","福建","厦门","","联通"]}}"#),
            Some(IpEndpoint {
                ip: Ipv4Addr::new(36, 251, 238, 10).into(),
                country_code: Some("CN".into()),
                location: Some("福建 厦门 · 联通".into()),
            })
        );
        assert_eq!(
            parse_ipip_json(r#"{"ret":"ok","data":{"ip":"1.1.1.1","location":["中国","香港","","",""]}}"#)
                .and_then(|e| e.country_code),
            Some("HK".into())
        );
        assert_eq!(
            parse_ipip_json(r#"{"ret":"ok","data":{"ip":"2001:4860::1","location":["中国","福建","厦门","","联通"]}}"#),
            Some(IpEndpoint {
                ip: "2001:4860::1".parse().unwrap(),
                country_code: Some("CN".into()),
                location: Some("福建 厦门 · 联通".into()),
            })
        );
        assert_eq!(
            parse_oray_checkip("Current IP Address: 36.251.238.10"),
            Some(IpEndpoint {
                ip: Ipv4Addr::new(36, 251, 238, 10).into(),
                country_code: None,
                location: None,
            })
        );
        let meta_v6 = IpEndpoint {
            ip: "2001:4860::1".parse().unwrap(),
            country_code: Some("CN".into()),
            location: Some("福建 厦门 · 联通".into()),
        };
        let oray_v4 = IpEndpoint {
            ip: Ipv4Addr::new(36, 251, 238, 10).into(),
            country_code: None,
            location: None,
        };
        assert_eq!(
            merge_direct_prefer_v4(Some(meta_v6.clone()), Some(oray_v4.clone())),
            Some(IpEndpoint {
                ip: Ipv4Addr::new(36, 251, 238, 10).into(),
                country_code: Some("CN".into()),
                location: Some("福建 厦门 · 联通".into()),
            })
        );
        assert_eq!(merge_direct_prefer_v4(Some(meta_v6.clone()), None), Some(meta_v6));
        assert_eq!(merge_direct_prefer_v4(None, Some(oray_v4.clone())), Some(oray_v4));
        assert_eq!(merge_direct_prefer_v4(None, None), None);
        assert!(parse_ipip_json(r#"{"ret":"err","data":{"ip":"36.251.238.10"}}"#).is_none());
        assert!(parse_ipip_json(r#"{"ret":"ok","data":{"ip":"192.168.1.1","location":[]}}"#).is_none());
        assert_eq!(
            parse_ipsb_geoip(r#"{"ip":"1.1.1.1","city":"Los Angeles","country_code":"us","isp":"DMIT"}"#),
            Some(IpEndpoint {
                ip: Ipv4Addr::new(1, 1, 1, 1).into(),
                country_code: Some("US".into()),
                location: Some("Los Angeles · DMIT".into()),
            })
        );
        assert_eq!(
            parse_ipsb_geoip(r#"{"ip":"2001:4860::1","country_code":"US"}"#),
            None
        );
        assert_eq!(ProxyMode::resolve(false, false).label(), "直连");
        assert_eq!(ProxyMode::resolve(false, true).label(), "系统代理");
        assert_eq!(ProxyMode::resolve(true, false).label(), "TUN 模式");
        assert_eq!(ProxyMode::resolve(true, true).label(), "TUN + 代理");
        assert_eq!(
            address_text("[fe80::1%19]:0".parse().unwrap()),
            "fe80::1%19"
        );
        assert_eq!(wifi_band(2_412_000), Some("2.4 GHz"));
        assert_eq!(wifi_band(5_955_000), Some("6 GHz"));
        assert_eq!(wifi_band(0), None);
    }

    #[test]
    fn service_interval_follows_each_start_and_preserves_the_last_reading() {
        let mut info = NetworkInfo::default();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let reading = ServiceStatus::Response { ms: 35, code: 200 };
        let google = info.service_slot("google").unwrap();
        assert!(google.begin_if_due(start, 0));
        google.status = reading;
        assert!(!google.begin_if_due(at(9), 10));
        assert!(google.begin_if_due(at(10), 10));
        assert_eq!(google.status, reading);
        assert!(!google.begin_if_due(at(20), 30));
        assert!(!google.begin_if_due(at(40), 0));
        assert!(google.begin_if_due(at(40), 30));

        let custom = info.service_slot("https://example.test/").unwrap();
        assert!(custom.begin_if_due(at(42), 30));
        custom.status = ServiceStatus::Failed;
        assert!(!custom.begin_if_due(at(51), 10));
        assert!(custom.begin_if_due(at(52), 10));
        assert_eq!(custom.status, ServiceStatus::Failed);
        assert_eq!(info.services[0].last_started, Some(at(40)));
    }

    #[test]
    fn service_interval_does_not_cancel_slow_jobs_or_restart_after_close() {
        let mut info = NetworkInfo::default();
        let host = HWND::default();
        let start = Instant::now();
        let due = start + Duration::from_secs(30);
        let check = info.service_slot("google").unwrap();
        assert!(check.begin_if_due(start, 30));
        let (sender, receiver) = mpsc::channel();
        check.job.receiver = Some(receiver);
        assert!(!check.begin_if_due(due, 30));
        assert!(check.job.pending());
        assert_eq!(check.last_started, Some(start));

        info.host = Some(host);
        sender.send(ServiceStatus::Failed).unwrap();
        info.on_done();
        assert_eq!(info.services[0].status, ServiceStatus::Failed);
        assert!(info.services[0].job.receiver.is_none());
        assert!(info.services[0].begin_if_due(due, 30));
        let (sender, receiver) = mpsc::channel();
        info.services[0].job.receiver = Some(receiver);
        info.clear_private();
        sender.send(ServiceStatus::Response { ms: 42, code: 200 }).unwrap();
        info.on_done();
        let closed = &mut info.services[0];
        assert!(closed.key.is_empty());
        assert!(closed.last_started.is_none());
        assert!(!closed.begin_if_due(due + Duration::from_secs(30), 30));
        assert_eq!(closed.status, ServiceStatus::Pending);
    }

    #[test]
    fn services_complete_independently_and_retain_results_until_refresh() {
        let mut info = NetworkInfo::default();
        let enabled = ["github".into(), "unknown".into(), "google".into(), "google".into()];
        let (google, first) = mpsc::channel();
        let (github, second) = mpsc::channel();
        info.services[0].job.receiver = Some(first);
        info.services[1].job.receiver = Some(second);
        info.sync_services(HWND::default(), &enabled, &[], false, 0);
        assert!(info.services[2..].iter().all(|s| s.key.is_empty()));

        github.send(ServiceStatus::Failed).unwrap();
        info.on_done();
        assert_eq!(info.service_status("github"), ServiceStatus::Failed);
        assert_eq!(info.service_status("google"), ServiceStatus::Pending);
        let reply = ServiceStatus::Response { ms: 120, code: 403 };
        google.send(reply).unwrap();
        info.on_done();
        info.sync_services(HWND::default(), &enabled, &[], false, 0);
        assert_eq!(info.service_status("google"), reply);
        assert_eq!(info.service_status("github"), ServiceStatus::Failed);
        assert!(info.services.iter().all(|s| !s.job.pending()));

        info.sync_services(HWND::default(), &["github".into()], &[], false, 0);
        assert_eq!(info.service_status("github"), ServiceStatus::Failed);
        assert!(info.services[0].key.is_empty());
    }

    #[test]
    fn custom_checks_follow_the_full_url_across_reordering_and_removal() {
        let mut info = NetworkInfo::default();
        let host = HWND::default();
        let mut custom = [
            CustomService { url: "http://127.0.0.1:8100/health".into(), name: "本机".into(), enabled: true },
            CustomService { url: "http://127.0.0.1:8100/Health".into(), name: "本机".into(), enabled: true },
            CustomService { url: "http://127.0.0.1:8101/health".into(), name: String::new(), enabled: false },
        ];
        let (late, first) = mpsc::channel();
        let (quick, second) = mpsc::channel();
        info.services[0].job.receiver = Some(first);
        info.services[1].job.receiver = Some(second);
        info.sync_services(host, &[], &custom, false, 0);
        assert_eq!(info.services.iter().filter(|s| !s.key.is_empty()).count(), 2);
        let result = ServiceStatus::Response { ms: 55, code: 204 };
        quick.send(result).unwrap();
        info.on_done();
        custom[1].name = "应用状态".into();
        info.sync_services(host, &[], &custom, false, 0);
        assert_eq!(info.service_status(&custom[1].url), result);
        assert!(!info.services[1].job.pending());
        custom.swap(0, 1);
        info.sync_services(host, &[], &custom, false, 0);
        assert_eq!(info.service_status(&custom[0].url), result);
        assert_eq!(info.service_status(&custom[1].url), ServiceStatus::Pending);

        info.sync_services(host, &[], &custom[..1], false, 0);
        late.send(ServiceStatus::Failed).unwrap();
        info.on_done();
        assert_eq!(info.service_status(&custom[0].url), result);
        assert!(info.services.iter().all(|s| s.key != custom[1].url));
        assert!(info.services.iter().all(|s| s.job.receiver.is_none()));
        custom[0].enabled = false;
        info.sync_services(host, &[], &custom[..1], false, 0);
        assert!(info.services.iter().all(|s| s.key.is_empty()));
    }

    #[test]
    fn service_refresh_reuses_the_busy_slot_and_close_discards_late_results() {
        let mut info = NetworkInfo::default();
        let enabled = ["google".into()];
        let (sender, receiver) = mpsc::channel();
        info.services[0].job.receiver = Some(receiver);
        info.sync_services(HWND::default(), &enabled, &[], false, 0);
        info.sync_services(HWND::default(), &enabled, &[], true, 0);
        assert!(info.services[0].job.canceled.load(Ordering::Relaxed));
        assert!(info.services[0].job.receiver.is_some());
        assert_eq!(info.service_status("google"), ServiceStatus::Pending);

        info.clear_private();
        sender.send(ServiceStatus::Response { ms: 81, code: 200 }).unwrap();
        info.on_done();
        assert!(info.services[0].key.is_empty());
        assert!(info.services[0].job.receiver.is_none());
        info.set_service_preview("google", ServiceStatus::Failed);
        info.clear();
        assert!(info.services[0].key.is_empty());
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
    fn clearing_private_ip_rejects_an_inflight_result_but_preserves_adapter_details() {
        let mut info = NetworkInfo::default();
        let (sender, receiver) = mpsc::channel();
        info.public_job.receiver = Some(receiver);
        info.public = Some((Instant::now(), PublicIps::default()));
        info.details = Some((Instant::now(), Some(Vec::new())));
        info.clear_private();
        sender
            .send((
                Instant::now(),
                PublicIps {
                    direct: None,
                    v4: Some(IpEndpoint {
                        ip: Ipv4Addr::new(8, 8, 8, 8).into(),
                        country_code: None,
                        location: None,
                    }),
                    v6: None,
                },
            ))
            .unwrap();
        info.on_done();
        assert!(info.public_ips().is_none());
        assert!(info.adapters().is_some());
        assert!(!info.public_pending());
        assert!(info.needs_auto_public());
        info.public_auto_queried = true;
        assert!(!info.needs_auto_public());
        info.clear_private();
        assert!(info.needs_auto_public());

        // Re-querying keeps old endpoints visible and fills gaps when one provider fails.
        let prev = IpEndpoint {
            ip: Ipv4Addr::new(36, 251, 238, 10).into(),
            country_code: Some("CN".into()),
            location: Some("福建 厦门 · 联通".into()),
        };
        info.public = Some((
            Instant::now(),
            PublicIps {
                direct: Some(prev.clone()),
                v4: None,
                v6: None,
            },
        ));
        // Simulate an active lookup so this test never contacts the public providers.
        let (send2, recv2) = mpsc::channel();
        info.public_job = Job { receiver: Some(recv2), ..Job::default() };
        info.next_details = Some(Instant::now() + DETAIL_INTERVAL);
        info.poll(HWND::default(), false, true);
        assert!(info.public_pending());
        assert_eq!(info.public_ips().and_then(|p| p.direct.as_ref()), Some(&prev));
        let egress = IpEndpoint {
            ip: Ipv4Addr::new(8, 8, 8, 8).into(),
            country_code: Some("US".into()),
            location: None,
        };
        send2
            .send((
                Instant::now(),
                PublicIps {
                    direct: None,
                    v4: Some(egress.clone()),
                    v6: None,
                },
            ))
            .unwrap();
        info.on_done();
        assert_eq!(info.public_ips().and_then(|p| p.direct.as_ref()), Some(&prev));
        assert_eq!(info.public_ips().and_then(|p| p.v4.as_ref()), Some(&egress));
    }
}
