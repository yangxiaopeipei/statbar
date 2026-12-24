pub mod receiver;

use std::collections::{HashMap, VecDeque};
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use windows::core::{implement, GUID, HSTRING};
use windows::Devices::Bluetooth::BluetoothLEDevice;
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind};
use windows::Devices::Power::Battery;
use windows::Foundation::Collections::{IIterable, IIterable_Impl, IIterator, IIterator_Impl};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
    SetupDiGetDevicePropertyW, DIGCF_ALLCLASSES, DIGCF_PRESENT, SP_DEVINFO_DATA,
};
use windows::Win32::Devices::Properties::{DEVPROPTYPE, DEVPROPKEY};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::config::Prefs;
use crate::theme::{CORAL, GOLD, MINT};
use receiver::{poll_receivers, ReceiverSample, KEYBOARD_RECEIVER, MOUSE_RECEIVER};

pub const WM_POWER_DONE: u32 = WM_APP + 13;

#[derive(Debug, Clone)]
pub struct Peripheral {
    pub id: String,
    pub name: String,
    pub receiver: Option<String>,
    pub level: Option<i32>,
    pub connected: Option<bool>,
    pub charging: bool,
    pub unavailable: bool,
    pub offline: bool,
    pub cached: bool,
}

impl Peripheral {
    pub fn state_text(&self) -> String {
        if let Some(ref r) = self.receiver {
            let link = if r == "USB" { "USB" } else { "2.4G" };
            let detail = if self.cached && self.level.is_some() {
                if self.offline {
                    "休眠 · 上次读数"
                } else {
                    "上次读数"
                }
            } else if self.level.is_some() {
                if self.charging {
                    "充电中"
                } else {
                    "已连接"
                }
            } else if self.unavailable {
                "未上报电量"
            } else if self.offline {
                "休眠或离线"
            } else {
                "暂未读到电量"
            };
            format!("{link} · {detail}")
        } else {
            match self.connected {
                Some(true) => "蓝牙 · 已连接".into(),
                Some(false) => "已断开".into(),
                None => "系统上报".into(),
            }
        }
    }

    pub fn link_badge(&self) -> &'static str {
        match self.receiver.as_deref() {
            Some("USB") => "USB",
            Some(_) => "2.4G",
            None => "蓝牙",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PowerInfo {
    pub valid: bool,
    pub scan_failed: bool,
    pub ac_line: u8,
    pub battery_flag: u8,
    pub battery_percent: u8,
    pub saver: u8,
    pub remaining_seconds: u32,
    pub design_mwh: Option<i32>,
    pub full_mwh: Option<i32>,
    pub remaining_mwh: Option<i32>,
    pub rate_mw: Option<i32>,
    pub devices: Vec<Peripheral>,
}

impl PowerInfo {
    pub fn no_battery(&self) -> bool {
        self.valid && self.battery_flag != 255 && (self.battery_flag & 128) != 0
    }

    pub fn level(&self) -> Option<i32> {
        if self.valid && !self.no_battery() && self.battery_percent <= 100 {
            Some(self.battery_percent as i32)
        } else {
            None
        }
    }

    pub fn charging(&self) -> bool {
        self.valid && !self.no_battery() && self.battery_flag != 255 && (self.battery_flag & 8) != 0
    }

    pub fn health(&self) -> Option<f64> {
        match (self.design_mwh, self.full_mwh) {
            (Some(d), Some(f)) if d > 0 && f > 0 => Some(f as f64 * 100.0 / d as f64),
            _ => None,
        }
    }

    pub fn supply_text(&self) -> &'static str {
        if !self.valid {
            "电源状态未知"
        } else if self.charging() {
            "充电中"
        } else if self.ac_line == 1 {
            "交流电源"
        } else if self.ac_line == 0 {
            "电池供电"
        } else {
            "电源状态未知"
        }
    }

    pub fn merge_radio(&mut self, states: &HashMap<String, bool>, radios: Vec<ReceiverSample>) {
        for d in &mut self.devices {
            if let Some(&online) = states.get(&d.id.to_ascii_lowercase()) {
                d.connected = Some(online);
            }
            if d.connected == Some(false) {
                d.level = None;
            }
        }
        for radio in radios {
            let match_idx = if radio.is_mouse {
                None
            } else {
                let paired: Vec<usize> = self
                    .devices
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| {
                        d.name.eq_ignore_ascii_case("Node 75 HP")
                            || d.name.to_ascii_lowercase().starts_with("node 75 hp-")
                    })
                    .map(|(i, _)| i)
                    .collect();
                if paired.len() == 1 {
                    Some(paired[0])
                } else {
                    None
                }
            };

            if let Some(idx) = match_idx {
                if self.devices[idx].connected == Some(true) && radio.level.is_none() {
                    continue;
                }
                let m = &mut self.devices[idx];
                m.receiver = Some(if radio.cable {
                    "USB".into()
                } else {
                    KEYBOARD_RECEIVER.into()
                });
                m.name = "Node 75 HP".into();
                m.unavailable = radio.unavailable;
                m.offline = radio.offline;
                m.level = radio.level;
                m.connected = if radio.level.is_some() { Some(true) } else { None };
                m.charging = radio.charging;
                m.cached = false;
            } else {
                self.devices.push(Peripheral {
                    id: if radio.is_mouse {
                        "vxe-3554-f58a".into()
                    } else {
                        "node75hp-19f5-2620".into()
                    },
                    name: if radio.is_mouse {
                        "VXE 鼠标".into()
                    } else {
                        "Node 75 HP".into()
                    },
                    receiver: Some(if radio.is_mouse {
                        MOUSE_RECEIVER.into()
                    } else if radio.cable {
                        "USB".into()
                    } else {
                        KEYBOARD_RECEIVER.into()
                    }),
                    level: radio.level,
                    connected: if radio.level.is_some() { Some(true) } else { None },
                    charging: radio.charging,
                    unavailable: radio.unavailable,
                    offline: radio.offline,
                    cached: false,
                });
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct PowerSource {
    pub id: String,
    pub key: String,
    pub name: String,
    pub label: String,
    pub reading: String,
    pub level: Option<i32>,
    pub status: String,
    pub accent: &'static str,
}

#[derive(Debug, Clone)]
pub struct PowerHistorySample {
    pub time: DateTime<Local>,
    pub level: i32,
    pub plugged: bool,
}

#[derive(Debug, Clone)]
pub struct PowerWattSample {
    pub time: DateTime<Local>,
    pub total_w: f64,
    pub cpu_w: Option<f64>,
    pub gpu_w: Option<f64>,
    pub battery_w: Option<f64>,
    pub charging: bool,
    pub on_ac: bool,
}

impl PowerWattSample {
    pub fn source_label(&self) -> &'static str {
        match self.battery_w {
            Some(w) if w < -0.2 => "电池放电",
            Some(w) if w > 0.2 => "电池充电",
            _ if self.cpu_w.is_some() && self.gpu_w.is_some() => "CPU+GPU",
            _ if self.cpu_w.is_some() => "CPU 封装",
            _ if self.gpu_w.is_some() => "GPU 功耗",
            _ => "电池功率",
        }
    }
}

pub fn shade_for(pct: Option<i32>) -> &'static str {
    match pct {
        Some(v) if v <= 15 => CORAL,
        Some(v) if v <= 30 => GOLD,
        _ => MINT,
    }
}

pub struct PowerModule {
    pub data: Option<PowerInfo>,
    pub sampled_at: Option<DateTime<Local>>,
    pub history: HashMap<String, VecDeque<PowerHistorySample>>,
    pub watt_history: VecDeque<PowerWattSample>,

    alerted: HashMap<String, i32>,
    // Cached values are display-only, not measurements for alerts or history.
    cached_levels: HashMap<String, (i32, DateTime<Local>)>,
    polling: bool,
    next_poll: Option<Instant>,
    pending: Arc<Mutex<Option<PowerInfo>>>,
}

impl PowerModule {
    pub fn new() -> Self {
        Self {
            data: None,
            sampled_at: None,
            history: HashMap::new(),
            watt_history: VecDeque::with_capacity(64),

            alerted: HashMap::new(),
            cached_levels: HashMap::new(),
            polling: false,
            next_poll: None,
            pending: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_loading(&self) -> bool {
        self.polling
    }

    pub fn last_device_reading_at(&self, id: &str) -> Option<&DateTime<Local>> {
        self.cached_levels.get(id).map(|(_, time)| time)
    }

    fn apply_sleep_cache(&mut self, info: &mut PowerInfo, now: DateTime<Local>) {
        for d in &mut info.devices {
            if let Some(lvl) = d.level {
                self.cached_levels.insert(d.id.clone(), (lvl, now));
                d.cached = false;
            } else if d.receiver.is_some() && !d.unavailable && d.connected != Some(false) {
                if let Some(&(lvl, ts)) = self.cached_levels.get(&d.id) {
                    if (now - ts).num_hours() < 12 {
                        d.level = Some(lvl);
                        d.charging = false;
                        d.cached = true;
                    }
                }
            }
        }
    }

    pub fn low_battery_active(&self, id: &str, prefs: &Prefs) -> bool {
        let Some(info) = &self.data else { return false };
        if !prefs.low_battery_alert || !self.alerted.contains_key(id) { return false; }
        let level = if id == "pc" {
            info.level()
        } else {
            info.devices.iter().find(|d| d.id == id && !d.cached && !d.offline
                && !d.unavailable && !prefs.is_battery_removed(id)).and_then(|d| d.level)
        };
        level.is_some_and(|v| v <= prefs.low_battery_threshold.clamp(10, 30))
    }

    /// Evaluates PC battery and connected peripherals against `prefs.low_battery_threshold`,
    /// returning `(device_key, title, body)` notifications with hysteresis to avoid repeat spam.
    pub fn check_low_battery_alerts(&mut self, prefs: &Prefs) -> Vec<(String, String, String)> {
        if !prefs.low_battery_alert {
            self.alerted.clear();
            return Vec::new();
        }
        let Some(ref info) = self.data else {
            return Vec::new();
        };
        let thresh = prefs.low_battery_threshold.clamp(10, 30);
        let reset_at = (thresh + 5).min(100);
        let mut out = Vec::new();

        // 1. PC internal battery (only when discharging on battery)
        if !info.no_battery() {
            if let Some(lvl) = info.level() {
                if info.ac_line == 1 || info.charging() || lvl >= reset_at {
                    self.alerted.remove("pc");
                } else if lvl <= thresh {
                    let prev = self.alerted.get("pc").copied();
                    let should_fire = match prev {
                        None => true,
                        Some(p) if p > 10 && lvl <= 10 => true,
                        _ => false,
                    };
                    if should_fire {
                        self.alerted.insert("pc".into(), lvl);

                        let title = if lvl <= 10 {
                            "本机电池电量极低"
                        } else {
                            "本机电池低电量提醒"
                        };
                        let rem = if info.remaining_seconds > 0 && info.remaining_seconds != u32::MAX {
                            format!(
                                "，预计可用 {} 小时 {} 分钟",
                                info.remaining_seconds / 3600,
                                (info.remaining_seconds % 3600) / 60
                            )
                        } else {
                            String::new()
                        };
                        out.push((
                            "power:pc".into(),
                            title.into(),
                            format!("当前剩余 {lvl}%{rem}，请及时连接电源。"),
                        ));
                    }
                }
            }
        }

        // 2. Connected peripherals (2.4G / Bluetooth / USB)
        for d in &info.devices {
            if d.cached || d.offline || prefs.is_battery_removed(&d.id) {
                continue;
            }
            let Some(lvl) = d.level else {
                continue;
            };
            if d.connected == Some(false) || d.charging || lvl >= reset_at {
                self.alerted.remove(&d.id);
                continue;
            }
            if lvl <= thresh {
                let prev = self.alerted.get(&d.id).copied();
                let should_fire = match prev {
                    None => true,
                    Some(p) if p > 10 && lvl <= 10 => true,
                    _ => false,
                };
                if should_fire {
                    self.alerted.insert(d.id.clone(), lvl);
                    let key = format!("power:{}", d.id);

                    let title = if lvl <= 10 {
                        format!("{} 电量极低", d.name)
                    } else {
                        format!("{} 低电量提醒", d.name)
                    };
                    out.push((
                        key,
                        title,
                        format!(
                            "{}（{}）剩余 {lvl}%，请及时充电。",
                            d.name,
                            d.link_badge()
                        ),
                    ));
                }
            }
        }
        out
    }

    /// Records live system power draw every monitor tick (1s-2s) for the Power popup's
    /// live wattage KPI and Power History chart.
    pub fn record_watt_sample(&mut self, cpu_w: Option<f64>, gpu_w: Option<f64>) {
        // Keep power mode in sync between slower device scans.
        let mut status = SYSTEM_POWER_STATUS::default();
        let mut on_ac = false;
        let mut charging = false;
        if unsafe { GetSystemPowerStatus(&mut status) }.is_ok() {
            on_ac = status.ACLineStatus == 1;
            charging = status.BatteryFlag != 255 && (status.BatteryFlag & 8) != 0;
            if let Some(ref mut d) = self.data {
                if d.ac_line != status.ACLineStatus || d.charging() != charging {
                    d.rate_mw = None;
                    self.next_poll = None;
                }
                d.ac_line = status.ACLineStatus;
                d.battery_flag = status.BatteryFlag;
                d.battery_percent = status.BatteryLifePercent;
                d.saver = status.SystemStatusFlag;
                d.remaining_seconds = status.BatteryLifeTime;
            }
        }
        let battery_w = self
            .data
            .as_ref()
            .and_then(|d| d.rate_mw)
            .map(|mw| mw as f64 / 1000.0);

        let comp_sum = cpu_w.unwrap_or(0.0) + gpu_w.unwrap_or(0.0);
        let has_comp = cpu_w.is_some() || gpu_w.is_some();

        let total_w = match battery_w {
            Some(w) if w.abs() > 0.2 || !has_comp => w.abs(),
            _ => comp_sum,
        };

        if !has_comp && battery_w.is_none() {
            return;
        }
        let now = Local::now();
        let sample = PowerWattSample {
            time: now,
            total_w,
            cpu_w,
            gpu_w,
            battery_w,
            charging,
            on_ac,
        };
        if self.watt_history.back().is_some_and(|last| {
            (now - last.time).num_seconds() > 30 || last.source_label() != sample.source_label()
        }) {
            self.watt_history.clear();
        }
        self.watt_history.push_back(sample);
        while self.watt_history.len() > 60 {
            self.watt_history.pop_front();
        }
    }

    pub fn interval_secs(&self) -> u64 {
        let retry_fast = self.data.as_ref().map_or(false, |d| {
            d.devices.iter().any(|dev| {
                dev.receiver.is_some() && !dev.unavailable && (dev.level.is_none() || dev.cached)
            })
        });
        if retry_fast { 12 } else { 30 }
    }

    pub fn sources(&self, prefs: &Prefs) -> Vec<PowerSource> {
        let mut list = Vec::new();
        let has_online_periph = self.data.as_ref().map_or(false, |d| {
            d.devices
                .iter()
                .any(|dev| !prefs.is_battery_removed(&dev.id) && dev.connected != Some(false))
        });
        let no_bat = self.data.as_ref().map_or(false, |d| d.no_battery());

        if self.data.is_none() || !no_bat || !has_online_periph {
            let level = self.data.as_ref().and_then(|d| d.level());
            let ac = self.data.as_ref().map_or(0, |d| d.ac_line);
            let reading = match level {
                Some(v) => format!("{v}%"),
                None if ac == 1 => "AC".into(),
                None => "—".into(),
            };
            let name = if no_bat { "电源" } else { "电源 · 电脑电池" }.to_string();
            let label = prefs
                .battery_names
                .get("pc")
                .cloned()
                .unwrap_or_else(|| "电源".into());
            list.push(PowerSource {
                id: "pc".into(),
                key: "power:pc".into(),
                name,
                label,
                reading,
                level,
                status: self
                    .data
                    .as_ref()
                    .map(|d| d.supply_text().to_string())
                    .unwrap_or_else(|| "正在读取".into()),
                accent: shade_for(level),
            });
        }

        if let Some(ref info) = self.data {
            let mut devs: Vec<&Peripheral> = info
                .devices
                .iter()
                .filter(|d| !prefs.is_battery_removed(&d.id) && d.connected != Some(false))
                .collect();
            devs.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
            for d in devs {
                let reading = d
                    .level
                    .map(|v| format!("{v}%"))
                    .unwrap_or_else(|| "—".into());
                let label = short_device_label(&d.id, &d.name, prefs);
                list.push(PowerSource {
                    id: d.id.clone(),
                    key: format!("power:{}", d.id),
                    name: d.name.clone(),
                    label,
                    reading,
                    level: d.level,
                    status: d.state_text(),
                    accent: shade_for(d.level),
                });
            }
        }
        list
    }

    pub fn any_visible(&self, prefs: &Prefs) -> bool {
        self.sources(prefs).iter().any(|s| prefs.shown(&s.key))
    }

    pub fn poll_if_due(&mut self, host_hwnd: HWND, force: bool) {
        if self.polling {
            return;
        }
        let due = force || self.next_poll.map_or(true, |t| Instant::now() >= t);
        if !due {
            return;
        }
        self.polling = true;
        let pending = Arc::clone(&self.pending);
        let raw_hwnd = host_hwnd.0 as isize;
        std::thread::spawn(move || {
            let info = read_power_info();
            if let Ok(mut g) = pending.lock() {
                *g = Some(info);
            }
            unsafe {
                let _ = PostMessageW(
                    HWND(raw_hwnd as *mut c_void),
                    WM_POWER_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    pub fn on_poll_done(&mut self, prefs: &Prefs) {
        self.polling = false;
        let info = self.pending.lock().ok().and_then(|mut g| g.take());
        if let Some(result) = info {
            let now = Local::now();
            self.data = Some(result);
            self.sampled_at = Some(now);
            let sources = self.sources(prefs);
            for src in sources {
                let Some(lvl) = src.level else {
                    continue;
                };
                let plugged = if src.id == "pc" {
                    self.data.as_ref().map_or(false, |d| d.ac_line == 1)
                } else {
                    self.data
                        .as_ref()
                        .map_or(false, |d| d.devices.iter().any(|x| x.id == src.id && x.charging))
                };
                let series = self.history.entry(src.id).or_default();
                if let Some(last) = series.back() {
                    if (now - last.time).num_seconds() > 90 {
                        series.clear();
                    }
                }
                series.push_back(PowerHistorySample {
                    time: now,
                    level: lvl,
                    plugged,
                });
                while series.len() > 60 {
                    series.pop_front();
                }
            }
            // Restore display-only values after recording genuine measurements.
            if let Some(mut info) = self.data.take() {
                self.apply_sleep_cache(&mut info, now);
                self.data = Some(info);
            }
            self.next_poll = Some(Instant::now() + Duration::from_secs(self.interval_secs()));
        }
    }
}

fn short_device_label(id: &str, name: &str, prefs: &Prefs) -> String {
    if let Some(alias) = prefs.battery_names.get(id) {
        if !alias.trim().is_empty() {
            return alias.clone();
        }
    }
    if id == "vxe-3554-f58a" {
        return "VXE".into();
    }
    let words: Vec<&str> = name.split([' ', '-']).filter(|w| !w.is_empty()).collect();
    if name.chars().count() <= 6 || words.is_empty() {
        return name.to_string();
    }
    let mut label = words[0].to_string();
    if words.len() > 1 && label.chars().count() + words[1].chars().count() <= 6 {
        label.push_str(words[1]);
    }
    label
}

fn read_power_info() -> PowerInfo {
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let info = read_power_info_inner();
    if com_ok {
        unsafe { CoUninitialize() };
    }
    info
}

fn read_power_info_inner() -> PowerInfo {
    let mut status = SYSTEM_POWER_STATUS::default();
    let valid = unsafe { GetSystemPowerStatus(&mut status) }.is_ok();
    let mut info = PowerInfo {
        valid,
        scan_failed: false,
        ac_line: status.ACLineStatus,
        battery_flag: status.BatteryFlag,
        battery_percent: status.BatteryLifePercent,
        saver: status.SystemStatusFlag,
        remaining_seconds: status.BatteryLifeTime,
        design_mwh: None,
        full_mwh: None,
        remaining_mwh: None,
        rate_mw: None,
        devices: Vec::new(),
    };

    if info.valid && !info.no_battery() {
        if let Ok(bat) = Battery::AggregateBattery() {
            if let Ok(rep) = bat.GetReport() {
                info.design_mwh = rep
                    .DesignCapacityInMilliwattHours()
                    .ok()
                    .and_then(|r| r.GetInt32().ok());
                info.full_mwh = rep
                    .FullChargeCapacityInMilliwattHours()
                    .ok()
                    .and_then(|r| r.GetInt32().ok());
                info.remaining_mwh = rep
                    .RemainingCapacityInMilliwattHours()
                    .ok()
                    .and_then(|r| r.GetInt32().ok());
                info.rate_mw = rep
                    .ChargeRateInMilliwatts()
                    .ok()
                    .and_then(|r| r.GetInt32().ok());
            }
        }
    }

    // Enumerate present PnP devices with battery percentage property.
    let key_level = DEVPROPKEY {
        fmtid: GUID::from_u128(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5),
        pid: 2,
    };
    let key_container = DEVPROPKEY {
        fmtid: GUID::from_u128(0x8C7ED206_3F8A_4827_B3AB_AE9E1FAEFC6C),
        pid: 2,
    };
    let key_connected = DEVPROPKEY {
        fmtid: GUID::from_u128(0x78C34FC8_104A_4ACA_9EA4_524D52996E57),
        pid: 55,
    };
    let key_friendly = DEVPROPKEY {
        fmtid: GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0),
        pid: 14,
    };
    let key_desc = DEVPROPKEY {
        fmtid: GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0),
        pid: 2,
    };

    match unsafe { SetupDiGetClassDevsW(None, None, None, DIGCF_PRESENT | DIGCF_ALLCLASSES) } {
        Err(_) => info.scan_failed = true,
        Ok(dev_set) => {
            let mut dev = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            let mut buf = [0u8; 1024];
            let mut idx = 0u32;
            while unsafe { SetupDiEnumDeviceInfo(dev_set, idx, &mut dev) }.is_ok() {
                idx += 1;
                if let Some(len) = get_dev_prop(dev_set, &dev, &key_level, &mut buf) {
                    if len != 1 || buf[0] > 100 {
                        continue;
                    }
                    let pct = buf[0] as i32;
                    let online = get_dev_prop(dev_set, &dev, &key_connected, &mut buf)
                        .map(|_| buf[0] != 0);
                    let name = get_dev_string(dev_set, &dev, &key_friendly, &mut buf)
                        .or_else(|| get_dev_string(dev_set, &dev, &key_desc, &mut buf))
                        .unwrap_or_else(|| "蓝牙外设".into());
                    let id = get_dev_prop(dev_set, &dev, &key_container, &mut buf)
                        .filter(|&n| n == 16)
                        .map(|_| format_guid_bytes(&buf[..16]))
                        .filter(|s| s != "00000000-0000-0000-0000-000000000000")
                        .unwrap_or_else(|| name.clone());

                    let device = Peripheral {
                        id,
                        name,
                        receiver: None,
                        level: Some(pct),
                        connected: online,
                        charging: false,
                        unavailable: false,
                        offline: false,
                        cached: false,
                    };
                    if let Some(existing) = info.devices.iter_mut().find(|d| d.id == device.id) {
                        if online == Some(true) {
                            *existing = device;
                        }
                    } else {
                        info.devices.push(device);
                    }
                }
            }
            unsafe {
                let _ = SetupDiDestroyDeviceInfoList(dev_set);
            }
        }
    }

    let ble_states = if !info.devices.is_empty() {
        read_bluetooth_states()
    } else {
        HashMap::new()
    };
    let radios = poll_receivers();
    info.merge_radio(&ble_states, radios);
    info
}

fn get_dev_prop(
    set: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
    dev: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
    buf: &mut [u8],
) -> Option<usize> {
    let mut prop_type = DEVPROPTYPE::default();
    let mut req = 0u32;
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            set,
            dev,
            key,
            &mut prop_type,
            Some(buf),
            Some(&mut req),
            0,
        )
    };
    if ok.is_ok() {
        Some(req as usize)
    } else {
        None
    }
}

fn get_dev_string(
    set: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
    dev: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
    buf: &mut [u8],
) -> Option<String> {
    let len = get_dev_prop(set, dev, key, buf)?;
    if len <= 2 {
        return None;
    }
    let words: Vec<u16> = buf[..len]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let end = words.iter().position(|&c| c == 0).unwrap_or(words.len());
    let s = OsString::from_wide(&words[..end])
        .to_string_lossy()
        .trim()
        .to_string();
    if s.is_empty() { None } else { Some(s) }
}

fn format_guid_bytes(b: &[u8]) -> String {
    let d1 = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let d2 = u16::from_le_bytes([b[4], b[5]]);
    let d3 = u16::from_le_bytes([b[6], b[7]]);
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        d1, d2, d3, b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

#[implement(IIterable<HSTRING>)]
struct HStringList(Vec<HSTRING>);

#[implement(IIterator<HSTRING>)]
struct HStringIter {
    items: Vec<HSTRING>,
    idx: std::sync::atomic::AtomicUsize,
}

impl IIterable_Impl<HSTRING> for HStringList_Impl {
    fn First(&self) -> windows::core::Result<IIterator<HSTRING>> {
        Ok(HStringIter {
            items: self.0.clone(),
            idx: std::sync::atomic::AtomicUsize::new(0),
        }
        .into())
    }
}

impl IIterator_Impl<HSTRING> for HStringIter_Impl {
    fn Current(&self) -> windows::core::Result<HSTRING> {
        let i = self.idx.load(std::sync::atomic::Ordering::Relaxed);
        self.items
            .get(i)
            .cloned()
            .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_BOUNDS))
    }

    fn HasCurrent(&self) -> windows::core::Result<bool> {
        let i = self.idx.load(std::sync::atomic::Ordering::Relaxed);
        Ok(i < self.items.len())
    }

    fn MoveNext(&self) -> windows::core::Result<bool> {
        let next = self.idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        Ok(next < self.items.len())
    }

    fn GetMany(&self, items: &mut [HSTRING]) -> windows::core::Result<u32> {
        let mut count = 0usize;
        while count < items.len() {
            let i = self.idx.load(std::sync::atomic::Ordering::Relaxed);
            if i >= self.items.len() {
                break;
            }
            items[count] = self.items[i].clone();
            self.idx.store(i + 1, std::sync::atomic::Ordering::Relaxed);
            count += 1;
        }
        Ok(count as u32)
    }
}

fn read_bluetooth_states() -> HashMap<String, bool> {
    let mut states = HashMap::new();
    let Ok(selector) = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true) else {
        return states;
    };
    let props: IIterable<HSTRING> = HStringList(vec![
        HSTRING::from("System.Devices.Aep.ContainerId"),
        HSTRING::from("System.Devices.Aep.IsConnected"),
    ])
    .into();
    let Ok(op) = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        &selector,
        &props,
        DeviceInformationKind::AssociationEndpoint,
    ) else {
        return states;
    };
    let Ok(col) = op.get() else {
        return states;
    };
    let k_container = HSTRING::from("System.Devices.Aep.ContainerId");
    let k_online = HSTRING::from("System.Devices.Aep.IsConnected");
    for item in col {
        let Ok(map) = item.Properties() else {
            continue;
        };
        let Ok(cid_obj) = map.Lookup(&k_container) else {
            continue;
        };
        let Ok(online_obj) = map.Lookup(&k_online) else {
            continue;
        };
        if let (Ok(pv_cid), Ok(pv_on)) = (
            windows::core::Interface::cast::<windows::Foundation::IPropertyValue>(&cid_obj),
            windows::core::Interface::cast::<windows::Foundation::IPropertyValue>(&online_obj),
        ) {
            if let (Ok(guid), Ok(connected)) = (pv_cid.GetGuid(), pv_on.GetBoolean()) {
                let s = format!("{:?}", guid).to_ascii_lowercase();
                if s != "00000000-0000-0000-0000-000000000000" {
                    states.insert(s, connected);
                }
            }
        }
    }
    states
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_paired_bluetooth_node_and_receiver_without_duplicating() {
        let mut info = PowerInfo {
            valid: true,
            scan_failed: false,
            ac_line: 1,
            battery_flag: 128,
            battery_percent: 255,
            saver: 0,
            remaining_seconds: u32::MAX,
            design_mwh: None,
            full_mwh: None,
            remaining_mwh: None,
            rate_mw: None,
            devices: vec![Peripheral {
                id: "11111111-2222-3333-4444-555555555555".into(),
                name: "Node 75 HP-1".into(),
                receiver: None,
                level: Some(80),
                connected: Some(false),
                charging: false,
                unavailable: false,
                offline: false,
                cached: false,
            }],
        };
        let mut states = HashMap::new();
        states.insert("11111111-2222-3333-4444-555555555555".into(), false);
        let mut sample = ReceiverSample::new(false, false);
        sample.level = Some(65);
        sample.charging = true;
        info.merge_radio(&states, vec![sample]);
        assert_eq!(info.devices.len(), 1);
        assert_eq!(info.devices[0].id, "11111111-2222-3333-4444-555555555555");
        assert_eq!(info.devices[0].level, Some(65));
        assert!(info.devices[0].charging);
    }

    #[test]
    fn health_calculates_percentage() {
        let info = PowerInfo {
            valid: true,
            scan_failed: false,
            ac_line: 1,
            battery_flag: 1,
            battery_percent: 90,
            saver: 0,
            remaining_seconds: 0,
            design_mwh: Some(50_000),
            full_mwh: Some(45_000),
            remaining_mwh: Some(40_500),
            rate_mw: Some(-8_000),
            devices: Vec::new(),
        };
        assert_eq!(info.health(), Some(90.0));
        assert_eq!(info.level(), Some(90));
    }

    #[test]
    fn low_battery_alert_respects_threshold_hysteresis_and_charging() {
        let mut module = PowerModule::new();
        let mut prefs = Prefs::default();
        prefs.low_battery_alert = true;
        prefs.low_battery_threshold = 20;

        module.data = Some(PowerInfo {
            valid: true,
            scan_failed: false,
            ac_line: 0,
            battery_flag: 1,
            battery_percent: 18,
            saver: 0,
            remaining_seconds: 3600,
            design_mwh: None,
            full_mwh: None,
            remaining_mwh: None,
            rate_mw: None,
            devices: vec![Peripheral {
                id: "vxe".into(),
                name: "VXE 鼠标".into(),
                receiver: Some(MOUSE_RECEIVER.into()),
                level: Some(15),
                connected: Some(true),
                charging: false,
                unavailable: false,
                offline: false,
                cached: false,
            }],
        });

        let first = module.check_low_battery_alerts(&prefs);
        assert_eq!(first.len(), 2);
        // Same readings must NOT fire again (anti-spam)
        assert!(module.check_low_battery_alerts(&prefs).is_empty());

        // Dropping to <= 10% triggers one critical follow-up
        module.data.as_mut().unwrap().devices[0].level = Some(9);
        let crit = module.check_low_battery_alerts(&prefs);
        assert_eq!(crit.len(), 1);
        assert_eq!(crit[0].0, "power:vxe");
        assert!(module.low_battery_active("vxe", &prefs));
        module.data.as_mut().unwrap().devices[0].offline = true;
        assert!(!module.low_battery_active("vxe", &prefs));
        module.data.as_mut().unwrap().devices[0].offline = false;

        // Charging resets alert state; unplugging while low alerts cleanly again
        module.data.as_mut().unwrap().devices[0].charging = true;
        assert!(module.check_low_battery_alerts(&prefs).is_empty());
        assert!(!module.low_battery_active("vxe", &prefs));
        module.data.as_mut().unwrap().devices[0].charging = false;
        module.data.as_mut().unwrap().devices[0].level = Some(19);
        assert_eq!(module.check_low_battery_alerts(&prefs).len(), 1);
    }

    #[test]
    fn wireless_mouse_retains_cached_battery_during_idle_sleep() {
        let mut module = PowerModule::new();
        let now = Local::now();
        let mut awake = PowerInfo {
            valid: true,
            scan_failed: false,
            ac_line: 1,
            battery_flag: 1,
            battery_percent: 80,
            saver: 0,
            remaining_seconds: 0,
            design_mwh: None,
            full_mwh: None,
            remaining_mwh: None,
            rate_mw: None,
            devices: vec![Peripheral {
                id: "vxe-3554-f58a".into(),
                name: "VXE 鼠标".into(),
                receiver: Some(MOUSE_RECEIVER.into()),
                level: Some(95),
                connected: Some(true),
                charging: false,
                unavailable: false,
                offline: false,
                cached: false,
            }],
        };
        module.apply_sleep_cache(&mut awake, now);
        assert_eq!(awake.devices[0].level, Some(95));
        assert!(!awake.devices[0].cached);

        // Mouse enters 2.4G idle sleep (offline=true, level=None)
        let mut sleeping = awake.clone();
        sleeping.devices[0].level = None;
        sleeping.devices[0].offline = true;
        sleeping.devices[0].connected = None;
        module.apply_sleep_cache(&mut sleeping, now + chrono::Duration::minutes(5));
        assert_eq!(sleeping.devices[0].level, Some(95));
        assert!(sleeping.devices[0].cached);
        assert_eq!(module.last_device_reading_at(&awake.devices[0].id), Some(&now));
        assert_ne!(sleeping.devices[0].connected, Some(true));
        let mut low = sleeping.clone();
        low.devices[0].level = Some(5);
        module.data = Some(low);
        assert!(module.check_low_battery_alerts(&Prefs::default()).is_empty());
        assert!(sleeping.devices[0].state_text().contains("休眠"));
        let mut missed = awake.clone();
        missed.devices[0].level = None;
        missed.devices[0].connected = None;
        *module.pending.lock().unwrap() = Some(awake);
        module.on_poll_done(&Prefs::default());
        *module.pending.lock().unwrap() = Some(missed);
        module.on_poll_done(&Prefs::default());
        assert_eq!(module.history["vxe-3554-f58a"].len(), 1);
        assert!(module.data.unwrap().devices[0].cached);
    }
}
