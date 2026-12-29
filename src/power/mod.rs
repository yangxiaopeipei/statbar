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
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiEnumDeviceInterfaces,
    SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW, SetupDiGetDevicePropertyW,
    DIGCF_ALLCLASSES, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SP_DEVICE_INTERFACE_DATA,
    SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA,
};
use windows::Win32::Devices::Properties::{DEVPROPTYPE, DEVPROPKEY};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, HWND, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Power::{
    BatteryInformation, BatteryTemperature, CallNtPowerInformation, GetSystemPowerStatus,
    SystemBatteryState, BATTERY_CAPACITY_RELATIVE, BATTERY_INFORMATION, BATTERY_IS_SHORT_TERM,
    BATTERY_QUERY_INFORMATION, BATTERY_STATUS, BATTERY_SYSTEM_BATTERY, BATTERY_UNKNOWN_CAPACITY, BATTERY_UNKNOWN_RATE,
    BATTERY_UNKNOWN_VOLTAGE, BATTERY_WAIT_STATUS, IOCTL_BATTERY_QUERY_INFORMATION,
    IOCTL_BATTERY_QUERY_STATUS, IOCTL_BATTERY_QUERY_TAG, SYSTEM_BATTERY_STATE, SYSTEM_POWER_STATUS,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::config::Prefs;
use crate::theme::{CORAL, GOLD, MINT};
use receiver::{poll_receivers, ReceiverSample, KEYBOARD_RECEIVER, MOUSE_RECEIVER};

pub const WM_POWER_DONE: u32 = WM_APP + 13;
pub const BATTERY_TITLE: &str = "电池";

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
    fn is_node_keyboard(&self) -> bool {
        self.name.eq_ignore_ascii_case("Node 75 HP")
            || self.name.rsplit_once('-').is_some_and(|(model, slot)| {
                model.eq_ignore_ascii_case("Node 75 HP") && matches!(slot, "1" | "2" | "3")
            })
    }

    pub fn state_text(&self) -> String {
        if let Some(ref r) = self.receiver {
            let link = if r == "USB" { "USB" } else { "2.4G" };
            let detail = if self.cached && self.level.is_some() {
                if self.offline {
                    "休眠 · 上次记录"
                } else {
                    "上次记录"
                }
            } else if self.level.is_some() {
                if self.charging {
                    "充电中"
                } else {
                    "已连接"
                }
            } else if self.unavailable {
                "未提供电量"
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
                None => "系统读取".into(),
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BatteryState {
    #[default]
    Unknown,
    Absent,
    Charging,
    Discharging,
    Idle,
    Full,
}

impl BatteryState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "未知",
            Self::Absent => "无电池",
            Self::Charging => "充电中",
            Self::Discharging => "放电中",
            Self::Idle => "电量保持中",
            Self::Full => "已充满",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PowerInfo {
    pub valid: bool,
    pub scan_failed: bool,
    pub ac_line: u8,
    pub reported_state: BatteryState,
    pub battery_percent: u8,
    pub saver: u8,
    pub remaining_seconds: u32,
    pub design_mwh: Option<i32>,
    pub full_mwh: Option<i32>,
    pub remaining_mwh: Option<i32>,
    pub rate_mw: Option<i32>,
    pub(crate) rate_from_scan: bool,
    pub cycle_count: Option<u32>,
    pub voltage_mv: Option<u32>,
    pub temperature_c: Option<f32>,
    pub devices: Vec<Peripheral>,
}

impl PowerInfo {
    pub fn visible_devices<'a>(
        &'a self,
        prefs: &'a Prefs,
    ) -> impl Iterator<Item = &'a Peripheral> + 'a {
        let online = self.devices.iter().filter(|d| !d.offline && d.connected != Some(false));
        // Only suppress unconfirmed Node slots if a live link or its receiver is present.
        // Without either, separate Bluetooth IDs may belong to different keyboards.
        let node = online
            .clone()
            .filter(|d| d.is_node_keyboard() && (d.connected == Some(true) || d.receiver.is_some()))
            .max_by_key(|d| d.connected == Some(true));
        // Apply preferences last so removing the receiver cannot reveal its duplicate slots.
        online.filter(move |d| {
            (d.connected == Some(true) || !d.is_node_keyboard() || node.is_none_or(|n| n.id == d.id))
                && !prefs.is_battery_removed(&d.id)
        })
    }

    pub fn ordered_devices<'a>(&'a self, prefs: &'a Prefs) -> Vec<&'a Peripheral> {
        let mut devices: Vec<_> = self.visible_devices(prefs).collect();
        devices.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        devices
    }

    fn refresh_status(&mut self) -> bool {
        let mut status = SYSTEM_POWER_STATUS::default();
        if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
            self.valid = false;
            self.ac_line = 255;
            self.rate_mw = None;
            return false;
        }
        let mut battery = SYSTEM_BATTERY_STATE::default();
        let present = status.BatteryFlag == 255 || status.BatteryFlag & 128 == 0;
        let available = present
            && unsafe {
                CallNtPowerInformation(
                    SystemBatteryState,
                    None,
                    0,
                    Some(std::ptr::addr_of_mut!(battery).cast()),
                    std::mem::size_of_val(&battery) as u32,
                )
            }
            .is_ok();
        self.apply_status(status, available.then_some(battery))
    }

    fn apply_status(
        &mut self,
        status: SYSTEM_POWER_STATUS,
        battery: Option<SYSTEM_BATTERY_STATE>,
    ) -> bool {
        use BatteryState::*;
        let flags = status.BatteryFlag;
        // The two calls can straddle a plug/unplug event. Never mix opposite power sources.
        let received_report = battery.is_some();
        let battery = battery.filter(|b| {
            b.BatteryPresent.as_bool()
                && (status.ACLineStatus == 255 || b.AcOnLine.as_bool() == (status.ACLineStatus == 1))
        });
        let ac = battery.map_or(status.ACLineStatus, |b| u8::from(b.AcOnLine.as_bool()));
        let reported = if flags != 255 && flags & 128 != 0 {
            Absent
        } else if ac == 0 || battery.is_some_and(|b| b.Discharging.as_bool()) {
            Discharging
        } else if (flags != 255 && flags & 8 != 0) || battery.is_some_and(|b| b.Charging.as_bool()) {
            Charging
        } else if ac == 1 && (flags != 255 || battery.is_some()) {
            Idle
        } else {
            Unknown
        };
        let changed = !self.valid || self.ac_line != ac || self.reported_state != reported;
        // The DWORD holds a signed LONG. Only a slower WinRT/driver fallback can span ticks.
        let rate = battery.map(|b| b.Rate as i32).filter(|&mw| valid_rate(ac, mw));
        if changed || rate.is_some() || !self.rate_from_scan || (received_report && battery.is_none()) {
            self.rate_mw = rate;
            self.rate_from_scan = false;
        }
        self.valid = true;
        self.ac_line = ac;
        self.reported_state = reported;
        self.battery_percent = status.BatteryLifePercent;
        self.saver = status.SystemStatusFlag;
        self.remaining_seconds = status.BatteryLifeTime;
        changed
    }

    fn apply_battery_readings(&mut self, battery: &BATTERY_INFORMATION, status: Option<BATTERY_STATUS>) {
        self.cycle_count = (battery.CycleCount > 0).then_some(battery.CycleCount);
        self.voltage_mv = status.map(|s| s.Voltage).filter(|&v| v > 0 && v != BATTERY_UNKNOWN_VOLTAGE);
        // Relative units cannot fill gaps in the aggregate mWh/mW report.
        if battery.Capabilities & BATTERY_CAPACITY_RELATIVE != 0 {
            return;
        }
        let capacity = |value| i32::try_from(value).ok().filter(|&n| n > 0);
        self.design_mwh = self.design_mwh.or_else(|| capacity(battery.DesignedCapacity));
        self.full_mwh = self.full_mwh.or_else(|| capacity(battery.FullChargedCapacity));
        if let Some(s) = status {
            if self.remaining_mwh.is_none() && s.Capacity != BATTERY_UNKNOWN_CAPACITY {
                self.remaining_mwh = i32::try_from(s.Capacity).ok();
            }
            if self.rate_mw.is_none() && valid_rate(self.ac_line, s.Rate) {
                self.rate_mw = Some(s.Rate);
            }
        }
    }

    pub fn no_battery(&self) -> bool {
        self.valid && self.reported_state == BatteryState::Absent
    }

    pub fn level(&self) -> Option<i32> {
        if self.valid && !self.no_battery() && self.battery_percent <= 100 {
            Some(self.battery_percent as i32)
        } else {
            None
        }
    }

    pub fn charging(&self) -> bool {
        self.charge_state() == BatteryState::Charging
    }

    pub fn charge_state(&self) -> BatteryState {
        use BatteryState::*;
        if !self.valid {
            return Unknown;
        }
        if self.reported_state == Absent {
            return Absent;
        }
        // A signed rate can reveal charging even when BatteryFlag lacks the charging bit.
        match self.rate_mw {
            _ if self.ac_line == 0 => Discharging,
            Some(mw) if mw < 0 => Discharging,
            Some(mw) if mw > 0 => Charging,
            _ if self.reported_state == Idle && self.ac_line == 1 && self.battery_percent == 100 => Full,
            _ => self.reported_state,
        }
    }

    pub fn health(&self) -> Option<f64> {
        match (self.design_mwh, self.full_mwh) {
            (Some(d), Some(f)) if d > 0 && f > 0 => Some(f as f64 * 100.0 / d as f64),
            _ => None,
        }
    }

    pub fn current_ma(&self) -> Option<i32> {
        let mw = self.rate_mw?;
        let mv = self.voltage_mv.filter(|&v| v > 0)?;
        Some((mw as i64 * 1000 / mv as i64) as i32)
    }

    // BatteryLifeTime estimates runtime, never time to full.
    pub fn runtime(&self) -> Option<(u32, u32)> {
        let seconds = self.remaining_seconds;
        (self.ac_line == 0 && self.charge_state() == BatteryState::Discharging
            && (1..u32::MAX).contains(&seconds))
            .then_some((seconds / 3600, seconds % 3600 / 60))
    }

    pub fn charge_status_text(&self) -> String {
        if let Some((h, m)) = self.runtime() {
            return format!("约 {h}h {m}m");
        }
        match self.charge_state() {
            BatteryState::Discharging if self.ac_line == 0 => "电池供电".into(),
            BatteryState::Idle | BatteryState::Unknown if self.ac_line == 1 => "已接通电源".into(),
            state => state.label().into(),
        }
    }

    pub fn supply_text(&self) -> &'static str {
        match (self.valid, self.ac_line) {
            (true, 1) => "交流电源",
            (true, 0) => "电池供电",
            _ => "电源状态未知",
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
        // USB and the dongle share one receiver ID. Pick the usable reading before merging.
        for is_mouse in [true, false] {
            let Some(radio) = radios
                .iter()
                .filter(|r| r.is_mouse == is_mouse)
                .max_by_key(|r| (!r.offline, r.level.is_some(), r.cable))
            else {
                continue;
            };
            let (id, name, link) = if is_mouse {
                ("vxe-3554-f58a", "VXE 鼠标", MOUSE_RECEIVER)
            } else {
                let link = if radio.cable { "USB" } else { KEYBOARD_RECEIVER };
                ("node75hp-19f5-2620", "Node 75 HP", link)
            };
            let mut device = Peripheral {
                id: id.into(),
                name: name.into(),
                receiver: Some(link.into()),
                level: radio.level,
                connected: radio.level.map(|_| true),
                charging: radio.charging,
                unavailable: radio.unavailable,
                offline: radio.offline,
                cached: false,
            };
            if !is_mouse {
                let mut paired = self.devices.iter_mut().filter(|d| d.is_node_keyboard());
                if let (Some(slot), None) = (paired.next(), paired.next()) {
                    if slot.connected == Some(true) && radio.level.is_none() {
                        continue;
                    }
                    device.id = std::mem::take(&mut slot.id);
                    *slot = device;
                    continue;
                }
            }
            self.devices.push(device);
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
            _ if self.cpu_w.is_some() => "CPU 功耗",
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

pub const WATT_HISTORY_LEN: usize = 60;
pub const LEVEL_HISTORY_LEN: usize = 48;

pub struct PowerModule {
    pub data: Option<PowerInfo>,
    pub sampled_at: Option<DateTime<Local>>,
    pub watt_history: VecDeque<PowerWattSample>,
    pub level_history: VecDeque<(DateTime<Local>, u8, BatteryState)>,

    alerted: HashMap<String, i32>,
    // Cached readings are for display only and never trigger alerts.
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
            watt_history: VecDeque::with_capacity(WATT_HISTORY_LEN + 1),
            level_history: VecDeque::with_capacity(LEVEL_HISTORY_LEN + 1),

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
            info.visible_devices(prefs)
                .find(|d| d.id == id && !d.cached && !d.unavailable && !d.charging)
                .and_then(|d| d.level)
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
                        let rem = if let Some((h, m)) = info.runtime() {
                            format!("，预计可用 {h} 小时 {m} 分钟")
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
        for d in info.visible_devices(prefs) {
            if d.cached || d.unavailable {
                continue;
            }
            let Some(lvl) = d.level else {
                continue;
            };
            if d.charging || lvl >= reset_at {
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
        // Keep live battery readings independent of the slower peripheral scan.
        let mut initial = PowerInfo::default();
        let info = self.data.as_mut().unwrap_or(&mut initial);
        if info.refresh_status() {
            self.next_poll = None;
        }
        let now = Local::now();
        let state = info.charge_state();
        if let Some(level) = info.level() {
            let level = level as u8;
            let should_push = self.level_history.back().is_none_or(|(last, pct, previous)| {
                *pct != level || *previous != state || (now - *last).num_seconds() >= 60
            });
            if should_push {
                self.level_history.push_back((now, level, state));
                while self.level_history.len() > LEVEL_HISTORY_LEN {
                    self.level_history.pop_front();
                }
            }
        }
        let battery_w = info.rate_mw.map(|mw| mw as f64 / 1000.0);

        let comp_sum = cpu_w.unwrap_or(0.0) + gpu_w.unwrap_or(0.0);
        let has_comp = cpu_w.is_some() || gpu_w.is_some();

        let total_w = match battery_w {
            Some(w) if w.abs() > 0.2 || !has_comp => w.abs(),
            _ => comp_sum,
        };

        if !has_comp && battery_w.is_none() {
            return;
        }
        let sample = PowerWattSample {
            time: now,
            total_w,
            cpu_w,
            gpu_w,
            battery_w,
            charging: state == BatteryState::Charging,
            on_ac: info.ac_line == 1,
        };
        if self.watt_history.back().is_some_and(|last| {
            (now - last.time).num_seconds() > 30 || last.source_label() != sample.source_label()
        }) {
            self.watt_history.clear();
        }
        self.watt_history.push_back(sample);
        while self.watt_history.len() > WATT_HISTORY_LEN {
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
        let devs = self.data.as_ref().map(|info| info.ordered_devices(prefs)).unwrap_or_default();
        let no_bat = self.data.as_ref().map_or(false, |d| d.no_battery());

        if !no_bat || devs.is_empty() {
            let level = self.data.as_ref().and_then(|d| d.level());
            let ac = self.data.as_ref().map_or(0, |d| d.ac_line);
            let reading = match level {
                Some(v) => format!("{v}%"),
                None if ac == 1 => "AC".into(),
                None => "—".into(),
            };
            let name = if no_bat { "电源" } else { BATTERY_TITLE };
            let label = prefs.battery_names.get("pc").cloned().unwrap_or_else(|| name.into());
            list.push(PowerSource {
                id: "pc".into(),
                key: "power:pc".into(),
                name: name.into(),
                label,
                reading,
                level,
                status: self
                    .data
                    .as_ref()
                    .map(|d| if d.charging() { "充电中" } else { d.supply_text() }.to_string())
                    .unwrap_or_else(|| "正在读取".into()),
                accent: shade_for(level),
            });
        }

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
        list
    }

    pub fn any_visible(&self, prefs: &Prefs) -> bool {
        // Keep polling enabled taskbar devices while disconnected so they can reappear.
        let Some(info) = &self.data else {
            return prefs.shown("power:pc");
        };
        info.devices.iter().any(|d| {
            !prefs.is_battery_removed(&d.id) && prefs.shown(&format!("power:{}", d.id))
        }) || (prefs.shown("power:pc")
            && (!info.no_battery() || info.visible_devices(prefs).next().is_none()))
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

    pub fn on_poll_done(&mut self) {
        self.polling = false;
        let info = self.pending.lock().ok().and_then(|mut g| g.take());
        if let Some(mut result) = info {
            let now = Local::now();
            self.apply_sleep_cache(&mut result, now);
            self.data = Some(result);
            self.sampled_at = Some(now);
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

fn valid_rate(ac_line: u8, mw: i32) -> bool {
    mw != BATTERY_UNKNOWN_RATE as i32 && (ac_line != 0 || mw <= 0)
}

fn read_power_info_inner() -> PowerInfo {
    let mut info = PowerInfo::default();
    read_peripherals(&mut info);
    info.refresh_status();

    if info.valid && !info.no_battery() {
        let needs_rate = info.rate_mw.is_none();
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
                if needs_rate {
                    info.rate_mw = rep
                        .ChargeRateInMilliwatts()
                        .ok()
                        .and_then(|r| r.GetInt32().ok());
                }
            }
        }
        read_battery_ioctl(&mut info);
        info.rate_mw = info.rate_mw.filter(|&mw| valid_rate(info.ac_line, mw));
        info.rate_from_scan = needs_rate && info.rate_mw.is_some();
    }
    info
}

fn read_peripherals(info: &mut PowerInfo) {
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

fn read_battery_ioctl(info: &mut PowerInfo) {
    // GUID_DEVINTERFACE_BATTERY = {72631E54-78A4-11D0-BCF7-00AA00B7B32A}
    const GUID_DEVINTERFACE_BATTERY: GUID = GUID::from_u128(0x72631E54_78A4_11D0_BCF7_00AA00B7B32A);
    let Ok(dev_set) = (unsafe {
        SetupDiGetClassDevsW(
            Some(&GUID_DEVINTERFACE_BATTERY),
            None,
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    }) else {
        return;
    };
    let mut iface = SP_DEVICE_INTERFACE_DATA {
        cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
        ..Default::default()
    };
    let mut idx = 0u32;
    while unsafe {
        SetupDiEnumDeviceInterfaces(dev_set, None, &GUID_DEVINTERFACE_BATTERY, idx, &mut iface)
    }
    .is_ok()
    {
        idx += 1;
        let mut req_bytes = 0u32;
        let _ = unsafe {
            SetupDiGetDeviceInterfaceDetailW(dev_set, &iface, None, 0, Some(&mut req_bytes), None)
        };
        if req_bytes < std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32
            || req_bytes > 4096
        {
            continue;
        }
        let mut buf = vec![0u32; (req_bytes as usize).div_ceil(std::mem::size_of::<u32>())];
        let detail = buf.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        unsafe {
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(
                dev_set,
                &iface,
                Some(detail),
                req_bytes,
                None,
                None,
            )
            .is_err()
            {
                continue;
            }
            let path = windows::core::PCWSTR((*detail).DevicePath.as_ptr());
            let Ok(handle) = CreateFileW(
                path,
                GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            ) else {
                continue;
            };
            let wait_timeout = 0u32;
            let mut tag = 0u32;
            let mut returned = 0u32;
            let got_tag = DeviceIoControl(
                handle,
                IOCTL_BATTERY_QUERY_TAG,
                Some((&wait_timeout as *const u32).cast()),
                std::mem::size_of::<u32>() as u32,
                Some((&mut tag as *mut u32).cast()),
                std::mem::size_of::<u32>() as u32,
                Some(&mut returned),
                None,
            )
            .is_ok()
                && returned == std::mem::size_of_val(&tag) as u32 && tag != 0;

            if got_tag {
                let mut bi = BATTERY_INFORMATION::default();
                let bqi = BATTERY_QUERY_INFORMATION {
                    BatteryTag: tag,
                    InformationLevel: BatteryInformation,
                    AtRate: 0,
                };
                if DeviceIoControl(
                    handle,
                    IOCTL_BATTERY_QUERY_INFORMATION,
                    Some((&bqi as *const BATTERY_QUERY_INFORMATION).cast()),
                    std::mem::size_of::<BATTERY_QUERY_INFORMATION>() as u32,
                    Some((&mut bi as *mut BATTERY_INFORMATION).cast()),
                    std::mem::size_of::<BATTERY_INFORMATION>() as u32,
                    Some(&mut returned),
                    None,
                )
                .is_err()
                    || returned != std::mem::size_of_val(&bi) as u32
                    || bi.Capabilities & (BATTERY_SYSTEM_BATTERY | BATTERY_IS_SHORT_TERM) != BATTERY_SYSTEM_BATTERY
                {
                    let _ = CloseHandle(handle);
                    continue;
                }

                let mut temp_dk = 0u32;
                let tqi = BATTERY_QUERY_INFORMATION {
                    BatteryTag: tag,
                    InformationLevel: BatteryTemperature,
                    AtRate: 0,
                };
                if DeviceIoControl(
                    handle,
                    IOCTL_BATTERY_QUERY_INFORMATION,
                    Some((&tqi as *const BATTERY_QUERY_INFORMATION).cast()),
                    std::mem::size_of::<BATTERY_QUERY_INFORMATION>() as u32,
                    Some((&mut temp_dk as *mut u32).cast()),
                    std::mem::size_of::<u32>() as u32,
                    Some(&mut returned),
                    None,
                )
                .is_ok()
                    && returned == std::mem::size_of_val(&temp_dk) as u32
                    && (2500..=3800).contains(&temp_dk)
                {
                    info.temperature_c = Some(temp_dk as f32 / 10.0 - 273.15);
                }

                let bws = BATTERY_WAIT_STATUS {
                    BatteryTag: tag,
                    ..Default::default()
                };
                let mut bs = BATTERY_STATUS::default();
                let got_status = DeviceIoControl(
                    handle,
                    IOCTL_BATTERY_QUERY_STATUS,
                    Some((&bws as *const BATTERY_WAIT_STATUS).cast()),
                    std::mem::size_of::<BATTERY_WAIT_STATUS>() as u32,
                    Some((&mut bs as *mut BATTERY_STATUS).cast()),
                    std::mem::size_of::<BATTERY_STATUS>() as u32,
                    Some(&mut returned),
                    None,
                )
                .is_ok() && returned == std::mem::size_of_val(&bs) as u32;
                info.apply_battery_readings(&bi, got_status.then_some(bs));
            }
            let _ = CloseHandle(handle);
            if got_tag {
                break;
            }
        }
    }
    unsafe {
        let _ = SetupDiDestroyDeviceInfoList(dev_set);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paired_node() -> PowerInfo {
        PowerInfo {
            valid: true,
            ac_line: 1,
            reported_state: BatteryState::Absent,
            battery_percent: 255,
            remaining_seconds: u32::MAX,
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
            ..Default::default()
        }
    }

    #[test]
    fn merges_paired_bluetooth_node_and_receiver_without_duplicating() {
        let mut info = paired_node();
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
    fn node_slots_and_usb_share_one_live_receiver_reading() {
        let mut info = paired_node();
        let mut second = info.devices[0].clone();
        second.id = "bt2".into();
        second.name = "Node 75 HP-2".into();
        info.devices.push(second);
        let mut prefs = Prefs::default();
        let mut dongle = ReceiverSample::new(false, false);
        dongle.unavailable = true;
        let mut idle = info.clone();
        idle.merge_radio(&HashMap::new(), vec![dongle.clone()]);
        let visible: Vec<_> = idle.visible_devices(&prefs).collect();
        assert_eq!(visible.len(), 1);
        assert!(visible[0].unavailable);

        let mut bluetooth = info.clone();
        bluetooth.merge_radio(&HashMap::from([("bt2".into(), true)]), vec![dongle.clone()]);
        let visible: Vec<_> = bluetooth.visible_devices(&prefs).collect();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id, "bt2");
        assert_eq!(visible[0].level, Some(80));

        let mut cable = ReceiverSample::new(false, true);
        let mut wireless = info.clone();
        let mut live = ReceiverSample::new(false, false);
        live.level = Some(73);
        wireless.merge_radio(&HashMap::new(), vec![cable.clone(), live]);
        let visible: Vec<_> = wireless.visible_devices(&prefs).collect();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].level, Some(73));
        assert_eq!(visible[0].link_badge(), "2.4G");

        cable.level = Some(12);
        info.merge_radio(&HashMap::new(), vec![cable, dongle]);
        let mut module = PowerModule::new();
        module.data = Some(info);
        let id = "node75hp-19f5-2620";
        prefs.battery_names.insert(id.into(), "键盘".into());
        let sources = module.sources(&prefs);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].label, "键盘");
        assert_eq!(sources[0].level, Some(12));
        assert!(sources[0].status.starts_with("USB"));
        assert_eq!(module.check_low_battery_alerts(&prefs).len(), 1);
        assert!(module.low_battery_active(id, &prefs));
        prefs.remove_battery(id);
        assert!(!module.low_battery_active(id, &prefs));
        assert_eq!(module.sources(&prefs)[0].id, "pc");
    }

    #[test]
    fn distinct_online_keyboards_keep_their_ids_even_with_identical_names() {
        let mut info = paired_node();
        info.devices[0].connected = Some(true);
        let mut second = info.devices[0].clone();
        second.id = "another".into();
        info.devices.push(second);
        info.merge_radio(&HashMap::new(), vec![ReceiverSample::new(false, false)]);
        let prefs = Prefs::default();
        let ids: Vec<_> = info.visible_devices(&prefs).map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["11111111-2222-3333-4444-555555555555", "another"]);
    }

    #[test]
    fn unknown_bluetooth_connections_need_evidence_before_hiding_a_slot() {
        let mut info = paired_node();
        info.devices[0].connected = None;
        let mut second = info.devices[0].clone();
        second.id = "bt2".into();
        second.name = "Node 75 HP-2".into();
        info.devices.push(second);
        let mut prefs = Prefs::default();
        assert_eq!(info.visible_devices(&prefs).count(), 2);
        info.merge_radio(&HashMap::new(), vec![ReceiverSample::new(false, false)]);
        let visible: Vec<_> = info.visible_devices(&prefs).collect();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].link_badge(), "2.4G");
        let id = visible[0].id.clone();
        prefs.remove_battery(&id);
        assert_eq!(info.visible_devices(&prefs).count(), 0);
    }

    #[test]
    fn driver_readings_preserve_aggregate_data_and_respect_relative_units() {
        let mut info = PowerInfo { full_mwh: Some(45_000), ..Default::default() };
        let mut battery = BATTERY_INFORMATION {
            Capabilities: BATTERY_SYSTEM_BATTERY | BATTERY_CAPACITY_RELATIVE,
            CycleCount: 12, DesignedCapacity: 50_000, FullChargedCapacity: 44_000,
            ..Default::default()
        };
        let status = BATTERY_STATUS { Voltage: 16_000, Capacity: 0, Rate: -8_000, ..Default::default() };
        info.apply_battery_readings(&battery, Some(status));
        assert_eq!((info.cycle_count, info.voltage_mv), (Some(12), Some(16_000)));
        assert_eq!((info.design_mwh, info.remaining_mwh, info.rate_mw), (None, None, None));
        battery.Capabilities = BATTERY_SYSTEM_BATTERY;
        info.apply_battery_readings(&battery, Some(status));
        assert_eq!((info.design_mwh, info.full_mwh), (Some(50_000), Some(45_000)));
        assert_eq!((info.remaining_mwh, info.current_ma()), (Some(0), Some(-500)));
    }

    #[test]
    fn live_system_battery_driver_reports_supported_fields() {
        let mut info = PowerInfo::default();
        read_battery_ioctl(&mut info);
        println!("Battery driver fields: cycles={}, voltage={}, temperature={}, capacity={}",
            info.cycle_count.is_some(), info.voltage_mv.is_some(), info.temperature_c.is_some(),
            info.design_mwh.is_some());
        assert!(info.voltage_mv.is_none_or(|mv| mv > 0 && mv != BATTERY_UNKNOWN_VOLTAGE));
        assert!(info.design_mwh.is_none_or(|n| n > 0));
        assert!(info.full_mwh.is_none_or(|n| n > 0));
    }

    #[test]
    fn plugged_in_at_78_percent_is_idle_without_evidence_of_charging() {
        let mut info = PowerInfo::default();
        let status = SYSTEM_POWER_STATUS {
            ACLineStatus: 1,
            BatteryFlag: 1,
            BatteryLifePercent: 78,
            BatteryLifeTime: u32::MAX,
            ..Default::default()
        };
        let mut battery = SYSTEM_BATTERY_STATE {
            BatteryPresent: true.into(),
            AcOnLine: true.into(),
            ..Default::default()
        };
        info.apply_status(status, Some(battery));
        assert_eq!(info.supply_text(), "交流电源");
        assert_eq!(info.charge_status_text(), "已接通电源");
        assert_eq!(info.charge_state().label(), "电量保持中");
        assert!(!info.charging());

        battery.Rate = 12_000;
        info.apply_status(status, Some(battery));
        assert!(info.charging());
        assert_eq!(info.supply_text(), "交流电源");
        assert_eq!(info.charge_status_text(), "充电中");
        assert_eq!(info.charge_state().label(), "充电中");
        battery.Rate = (-3_000i32) as u32;
        info.apply_status(status, Some(battery));
        assert!(!info.charging());
        assert_eq!(info.charge_status_text(), "放电中");
        assert_eq!(info.charge_state().label(), "放电中");
        battery.Rate = BATTERY_UNKNOWN_RATE;
        info.apply_status(status, Some(battery));
        assert_eq!(info.rate_mw, None);
        assert_eq!(info.charge_state(), BatteryState::Idle);
        // A device with no live rate can still have an independent WinRT reading.
        info.rate_mw = Some(9_000);
        info.rate_from_scan = true;
        info.apply_status(status, Some(battery));
        assert!(info.charging());
        battery.Rate = 7_000;
        info.apply_status(status, Some(battery));
        assert_eq!(info.rate_mw, Some(7_000));
        info.apply_status(status, None);
        assert_eq!(info.rate_mw, None);
        assert!(!info.charging());
    }

    #[test]
    fn charging_flags_and_unplug_events_do_not_reuse_stale_power_or_runtime() {
        let mut info = PowerInfo::default();
        let mut status = SYSTEM_POWER_STATUS {
            ACLineStatus: 1,
            BatteryFlag: 9,
            BatteryLifePercent: 78,
            BatteryLifeTime: 5_400,
            ..Default::default()
        };
        info.apply_status(status, None);
        assert_eq!(info.charge_status_text(), "充电中");
        let mut battery = SYSTEM_BATTERY_STATE {
            BatteryPresent: true.into(),
            AcOnLine: true.into(),
            Charging: true.into(),
            Rate: BATTERY_UNKNOWN_RATE,
            ..Default::default()
        };
        status.BatteryFlag = 1;
        info.apply_status(status, Some(battery));
        assert!(info.charging());
        assert_eq!(info.rate_mw, None);
        battery.Rate = 0;
        info.apply_status(status, Some(battery));
        assert_eq!(info.charge_status_text(), "充电中");
        battery.Rate = 8_000;
        info.apply_status(status, Some(battery));
        assert_eq!(info.rate_mw, Some(8_000));

        status.ACLineStatus = 0;
        status.BatteryFlag = 9;
        assert!(info.apply_status(status, Some(battery)));
        assert_eq!(info.rate_mw, None);
        assert_eq!(info.charge_state(), BatteryState::Discharging);
        assert_eq!(info.charge_status_text(), "约 1h 30m");
        status.ACLineStatus = 1;
        status.BatteryFlag = 1;
        battery.AcOnLine = false.into();
        battery.Rate = (-10_000i32) as u32;
        assert!(info.apply_status(status, Some(battery)));
        assert_eq!(info.rate_mw, None);
        assert_eq!(info.charge_state(), BatteryState::Idle);
    }

    #[test]
    fn only_a_known_full_idle_battery_is_full() {
        use BatteryState::*;
        let mut info = PowerInfo::default();
        for (ac, flags, percent, expected) in [
            (1, 1, 99, Idle),
            (1, 1, 100, Full),
            (1, 1, 255, Idle),
            (1, 255, 255, Unknown),
            (1, 128, 255, Absent),
            (255, 1, 78, Unknown),
            (0, 1, 100, Discharging),
        ] {
            let status = SYSTEM_POWER_STATUS {
                ACLineStatus: ac,
                BatteryFlag: flags,
                BatteryLifePercent: percent,
                ..Default::default()
            };
            info.apply_status(status, None);
            assert_eq!(info.charge_state(), expected, "{status:?}");
            assert!(!info.charging());
            if expected == Unknown {
                assert_eq!(info.charge_status_text(), if ac == 1 { "已接通电源" } else { "未知" });
            }
        }
    }

    #[test]
    fn health_calculates_percentage() {
        let info = PowerInfo {
            valid: true,
            scan_failed: false,
            ac_line: 1,
            reported_state: BatteryState::Idle,
            battery_percent: 90,
            saver: 0,
            remaining_seconds: 0,
            design_mwh: Some(50_000),
            full_mwh: Some(45_000),
            remaining_mwh: Some(40_500),
            rate_mw: Some(-8_000),
            cycle_count: Some(23),
            voltage_mv: Some(16_000),
            ..Default::default()
        };
        assert_eq!(info.health(), Some(90.0));
        assert_eq!(info.level(), Some(90));
        assert_eq!(info.current_ma(), Some(-500));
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
            reported_state: BatteryState::Discharging,
            battery_percent: 18,
            remaining_seconds: 3600,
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
            ..Default::default()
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
            reported_state: BatteryState::Idle,
            battery_percent: 80,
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
            ..Default::default()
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
        let mut prefs = Prefs::default();
        prefs.toggle_item("power:pc");
        assert!(module.check_low_battery_alerts(&prefs).is_empty());
        assert_eq!(module.sources(&prefs).len(), 1);
        assert_eq!(module.sources(&prefs)[0].id, "pc");
        assert!(module.any_visible(&prefs));
        assert_eq!(module.interval_secs(), 12);
        assert!(sleeping.devices[0].state_text().contains("休眠"));
        let mut missed = awake.clone();
        missed.devices[0].level = None;
        missed.devices[0].connected = None;
        *module.pending.lock().unwrap() = Some(awake);
        module.on_poll_done();
        assert_eq!(module.sources(&prefs)[1].level, Some(95));
        *module.pending.lock().unwrap() = Some(missed);
        module.on_poll_done();
        assert!(module.data.unwrap().devices[0].cached);
    }
}
