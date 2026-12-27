mod cards;
mod custom_services;
pub use cards::popup_cards;
pub use custom_services::*;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

use crate::alerts::{AlertKind, AlertPrefs};
use crate::monitor::network::{valid_target, SERVICES};

pub const MONITOR_KEYS: [&str; 5] = [
    "system:CPU",
    "system:MEM",
    "system:GPU",
    "system:DISK",
    "system:NET",
];

pub const MONITOR_TABS: [&str; 5] = ["CPU", "内存", "GPU", "磁盘", "网络"];

/// Zero keeps service checks on open and manual refresh only.
pub const SERVICE_INTERVALS: [u32; 5] = [0, 10, 30, 60, 300];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryPeriod {
    pub secs: u64,
    pub pill_label: &'static str,
    pub short_label: &'static str,
    pub axis_start: &'static str,
    pub resolution_hint: &'static str,
}

pub const DEFAULT_HISTORY_SECS: u64 = 300;

pub const HISTORY_PERIODS: [HistoryPeriod; 6] = [
    HistoryPeriod {
        secs: 30,
        pill_label: "近 30 秒",
        short_label: "30 秒",
        axis_start: "-30 秒",
        resolution_hint: "实时",
    },
    HistoryPeriod {
        secs: 60,
        pill_label: "近 1 分钟",
        short_label: "1 分",
        axis_start: "-1 分钟",
        resolution_hint: "实时",
    },
    HistoryPeriod {
        secs: 300,
        pill_label: "近 5 分钟",
        short_label: "5 分",
        axis_start: "-5 分钟",
        resolution_hint: "实时",
    },
    HistoryPeriod {
        secs: 900,
        pill_label: "近 15 分钟",
        short_label: "15 分",
        axis_start: "-15 分钟",
        resolution_hint: "10秒均值",
    },
    HistoryPeriod {
        secs: 1800,
        pill_label: "近 30 分钟",
        short_label: "30 分",
        axis_start: "-30 分钟",
        resolution_hint: "10秒均值",
    },
    HistoryPeriod {
        secs: 3600,
        pill_label: "近 1 小时",
        short_label: "1 时",
        axis_start: "-1 小时",
        resolution_hint: "10秒均值",
    },
];

pub fn history_period_spec(secs: u64) -> HistoryPeriod {
    HISTORY_PERIODS
        .iter()
        .copied()
        .find(|p| p.secs == secs)
        .unwrap_or(HISTORY_PERIODS[2])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeterKind {
    Ring = 0,
    Column = 1,
    Horizontal = 2,
    Pie = 3,
    Text = 4,
}

impl MeterKind {
    pub fn from_shape(shape: i32, bar: bool) -> Self {
        match shape {
            0 => Self::Ring,
            1 => Self::Column,
            2 => Self::Horizontal,
            3 => Self::Pie,
            4 => Self::Text,
            _ => {
                if bar {
                    Self::Column
                } else {
                    Self::Ring
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct GaugeDefaults {
    pub diameter: Option<i32>,
    pub column_width: Option<i32>,
    pub column_height: Option<i32>,
    pub horizontal_width: Option<i32>,
    pub horizontal_height: Option<i32>,
}

impl GaugeDefaults {
    fn migrate_legacy(&mut self, style: &mut StyleOverrides) {
        fn fill(dst: &mut Option<i32>, src: &mut Option<i32>) {
            *dst = dst.or(src.take());
        }
        fill(&mut self.diameter, &mut style.diameter);
        fill(&mut self.column_width, &mut style.column_width);
        fill(&mut self.column_height, &mut style.column_height);
        fill(&mut self.horizontal_width, &mut style.horizontal_width);
        fill(&mut self.horizontal_height, &mut style.horizontal_height);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MeterStyle {
    pub bar: bool,
    pub shape: i32,
    pub weight: i32,
    pub text_mode: i32,
    pub palette: i32,
    pub font_size: Option<i32>,
    pub diameter: Option<i32>,
    pub column_width: Option<i32>,
    pub column_height: Option<i32>,
    pub horizontal_width: Option<i32>,
    pub horizontal_height: Option<i32>,
}

impl Default for MeterStyle {
    fn default() -> Self {
        Self {
            bar: false,
            shape: -1,
            weight: 1,
            text_mode: 0,
            palette: 0,
            font_size: None,
            diameter: None,
            column_width: None,
            column_height: None,
            horizontal_width: None,
            horizontal_height: None,
        }
    }
}

pub const PALETTE_COLORS: [Option<&str>; 7] = [
    None,
    Some("#65C5FF"), // Blue
    Some("#5DE0B1"), // Mint
    Some("#FFC46B"), // Gold
    Some("#FF9380"), // Coral
    Some("#BB9AFF"), // Purple
    Some("#F4F6FB"), // White
];

impl MeterStyle {
    pub fn kind(&self) -> MeterKind {
        MeterKind::from_shape(self.shape, self.bar)
    }

    pub fn preset(&mut self, kind: MeterKind) {
        self.shape = kind as i32;
        self.bar = matches!(kind, MeterKind::Column | MeterKind::Horizontal);
        self.text_mode = 0;
    }

    pub fn thickness(&self) -> i32 {
        match self.weight {
            0 => 7,
            2 => 12,
            _ => 10,
        }
    }

    pub fn default_diameter(&self, defaults: &GaugeDefaults) -> i32 {
        if self.kind() == MeterKind::Pie {
            20
        } else {
            defaults.diameter.unwrap_or(20).clamp(10, 28)
        }
    }

    pub fn circle_size(&self, defaults: &GaugeDefaults) -> i32 {
        self.diameter
            .unwrap_or_else(|| self.default_diameter(defaults))
            .clamp(10, 28)
    }

    pub fn default_width(&self, defaults: &GaugeDefaults) -> i32 {
        if self.kind() == MeterKind::Column {
            defaults
                .column_width
                .unwrap_or_else(|| self.thickness())
                .clamp(6, 28)
        } else {
            defaults.horizontal_width.unwrap_or(25).clamp(12, 96)
        }
    }

    pub fn default_height(&self, defaults: &GaugeDefaults) -> i32 {
        if self.kind() == MeterKind::Column {
            defaults.column_height.unwrap_or(22).clamp(10, 28)
        } else {
            defaults
                .horizontal_height
                .unwrap_or_else(|| self.thickness())
                .clamp(6, 26)
        }
    }

    pub fn bar_width(&self, defaults: &GaugeDefaults) -> i32 {
        if self.kind() == MeterKind::Column {
            self.column_width
                .unwrap_or_else(|| self.default_width(defaults))
                .clamp(6, 28)
        } else {
            self.horizontal_width
                .unwrap_or_else(|| self.default_width(defaults))
                .clamp(12, 96)
        }
    }

    pub fn bar_height(&self, defaults: &GaugeDefaults) -> i32 {
        if self.kind() == MeterKind::Column {
            self.column_height
                .unwrap_or_else(|| self.default_height(defaults))
                .clamp(10, 28)
        } else {
            self.horizontal_height
                .unwrap_or_else(|| self.default_height(defaults))
                .clamp(6, 26)
        }
    }

    pub fn color<'a>(&self, fallback: &'a str) -> &'a str {
        if self.palette > 0 && (self.palette as usize) < PALETTE_COLORS.len() {
            PALETTE_COLORS[self.palette as usize].unwrap_or(fallback)
        } else {
            fallback
        }
    }
}

/// Stored style layers are sparse; `MeterStyle` is the resolved style used by renderers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct StyleOverrides {
    #[serde(skip_serializing_if = "Option::is_none")]
    bar: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shape: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_mode: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub palette: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diameter: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pie_diameter: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column_width: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column_height: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub horizontal_width: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub horizontal_height: Option<i32>,
}

impl StyleOverrides {
    fn overlay(&mut self, layer: &Self) {
        macro_rules! overlay {
            ($($field:ident),+) => { $(self.$field = layer.$field.or(self.$field);)+ };
        }
        overlay!(bar, shape, weight, text_mode, palette, font_size, diameter, pie_diameter,
            column_width, column_height, horizontal_width, horizontal_height);
    }

    fn resolve(&self, bar: bool) -> MeterStyle {
        let defaults = MeterStyle::default();
        let mut style = MeterStyle {
            bar: self.bar.unwrap_or(bar),
            shape: self.shape.unwrap_or(defaults.shape),
            weight: self.weight.unwrap_or(defaults.weight),
            text_mode: self.text_mode.unwrap_or(defaults.text_mode),
            palette: self.palette.unwrap_or(defaults.palette),
            font_size: self.font_size,
            diameter: self.diameter,
            column_width: self.column_width,
            column_height: self.column_height,
            horizontal_width: self.horizontal_width,
            horizontal_height: self.horizontal_height,
        };
        if style.kind() == MeterKind::Pie {
            style.diameter = self.pie_diameter;
        }
        style
    }

    fn migrate_pie_diameter(&mut self) {
        if self.resolve(false).kind() == MeterKind::Pie {
            self.pie_diameter = self.pie_diameter.or(self.diameter.take());
        }
    }
}

#[derive(Debug)]
struct LoadIssue {
    warning: String,
    // Cloned preferences share the recovery state; only a successful replacement clears it.
    recovery: Mutex<Option<Recovery>>,
}

#[derive(Debug)]
struct Recovery {
    path: PathBuf,
    canonical_dir: Option<PathBuf>,
    original: Option<Vec<u8>>,
    backup: Option<PathBuf>,
}

impl Recovery {
    fn backup_original(&mut self, dest: &Path) -> io::Result<fs::File> {
        let original = self.original.as_deref().ok_or_else(|| {
            io::Error::new(io::ErrorKind::PermissionDenied, format!(
                "无法备份此前读取失败的配置文件 {}，未覆盖原文件。请检查权限或移走该文件后重启。",
                dest.display(),
            ))
        })?;
        let unavailable = |error: io::Error| io::Error::new(error.kind(), format!(
            "无法确认配置文件 {} 是否被改动，未覆盖原文件：{error}", dest.display(),
        ));
        let mut file = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(dest)
            .map_err(unavailable)?;
        let mut current = Vec::new();
        (&mut file).take(original.len() as u64 + 1)
            .read_to_end(&mut current)
            .map_err(unavailable)?;
        if current != original {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!(
                "配置文件 {} 已被其他程序修改，未覆盖原文件。请重启以加载最新配置。", dest.display(),
            )));
        }
        let already_backed_up = self.backup.as_ref().is_some_and(|path| {
            fs::read(path).is_ok_and(|bytes| bytes == original)
        });
        if !already_backed_up {
            let backup = write_backup(dest, original).map_err(|error| io::Error::new(error.kind(), format!(
                "无法备份配置文件 {}，未覆盖原文件：{error}", dest.display(),
            )))?;
            self.backup = Some(backup);
        }
        Ok(file)
    }
}

fn write_backup(dest: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    for n in 0.. {
        let backup = dest.with_file_name(if n == 0 {
            "settings.json.bak".into()
        } else {
            format!("settings.json.bak.{n}")
        });
        match fs::OpenOptions::new().write(true).create_new(true).open(&backup) {
            Ok(mut file) => {
                let result = file.write_all(bytes).and_then(|()| file.sync_all());
                drop(file);
                if result.is_err() {
                    let _ = fs::remove_file(&backup);
                }
                return result.map(|()| backup);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    unreachable!()
}

#[derive(Default)]
struct InvalidFields {
    paths: Vec<String>,
    count: usize,
    paused_alert: bool,
}

impl InvalidFields {
    fn record(&mut self, path: String) {
        self.count += 1;
        if self.paths.len() < 5 {
            self.paths.push(path);
        }
    }

    fn summary(&self) -> String {
        let paths = self.paths.join("、");
        if self.count > self.paths.len() {
            format!("{paths} 等 {} 处", self.count)
        } else {
            paths
        }
    }
}

fn decode_settings(bytes: &[u8]) -> Result<(Prefs, InvalidFields), String> {
    let mut value: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let root = value.as_object_mut().ok_or("配置文件格式不正确")?;
    let mut invalid = InvalidFields::default();
    if root.get("ServiceIntervalSecs").is_some_and(|value| {
        value.as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .is_none_or(|secs| !SERVICE_INTERVALS.contains(&secs))
    }) {
        root.remove("ServiceIntervalSecs");
        invalid.record("ServiceIntervalSecs".into());
    }
    for field in ["NetworkServices", "ServiceOrder"] {
        let Some(value) = root.get_mut(field) else { continue };
        if let Some(ids) = value.as_array_mut() {
            let count = ids.len();
            ids.retain(Value::is_string);
            if ids.len() != count {
                invalid.record(field.into());
            }
        } else {
            root.remove(field);
            invalid.record(field.into());
        }
    }
    let malformed_services = custom_services::repair_entries(root);
    if malformed_services {
        invalid.record("CustomServices".into());
    }
    repair_alerts(root, &mut invalid);
    cards::repair_layouts(root, &mut invalid);
    // Keep the regular deserializer on the clean path, including its duplicate-field checks.
    let mut prefs: Prefs = if invalid.count == 0 {
        serde_json::from_slice(bytes)
    } else {
        serde_json::from_value(value)
    }.map_err(|e| e.to_string())?;
    // Preset IDs can retire between versions. Drop them without a repair warning.
    prefs.network_services.retain(|id| SERVICES.iter().any(|s| s.id == id.as_str()));
    if prefs.normalize_custom_services() && !malformed_services {
        invalid.record("CustomServices".into());
    }
    Ok((prefs, invalid))
}

fn repair_alerts(root: &mut Map<String, Value>, invalid: &mut InvalidFields) {
    let Some(alerts) = root.get_mut("Alerts") else {
        return;
    };
    let Some(alerts) = alerts.as_object_mut() else {
        root.remove("Alerts");
        invalid.record("Alerts".into());
        return;
    };
    alerts.retain(|name, value| {
        let Some(kind) = AlertKind::ALL.into_iter().find(|kind| kind.config_key() == name) else {
            return true;
        };
        let Some(rule) = value.as_object_mut() else {
            invalid.record(format!("Alerts.{name}"));
            return false;
        };
        let mut bad_parameter = false;
        rule.retain(|field, value| {
            let valid = value.is_null() || match field.as_str() {
                "Enabled" => value.is_boolean(),
                "Threshold" => value.as_f64().is_some_and(|n| {
                    kind.threshold().is_none_or(|spec| (spec.min..=spec.max).contains(&n))
                }),
                "DurationSecs" => value.as_u64().is_some_and(|n| n <= AlertPrefs::MAX_DURATION_SECS),
                "CooldownSecs" => value.as_u64().is_some_and(|n| n <= AlertPrefs::MAX_COOLDOWN_SECS),
                _ => true,
            };
            if !valid {
                invalid.record(format!("Alerts.{name}.{field}"));
                bad_parameter |= field != "Enabled";
            }
            valid
        });
        // Never let a substituted threshold or duration trigger an explicitly enabled rule.
        if bad_parameter && rule.get("Enabled").and_then(Value::as_bool) == Some(true) {
            rule.insert("Enabled".into(), Value::Bool(false));
            invalid.paused_alert = true;
        }
        true
    });
}

/// Application preferences stored in `%LOCALAPPDATA%\DockP\settings.json`.
/// Legacy plugin fields (`Disabled` and module-level `Order`) are intentionally removed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Prefs {
    pub item_order: Vec<String>,
    pub metrics: Vec<String>,
    pub interval: i32,
    pub weather_condition: bool,
    pub temperature_only: bool,
    pub hide_network_arrows: bool,
    pub network_arrow_weight: i32,
    pub network_arrow_color_mode: i32,
    pub network_up_palette: i32,
    pub network_down_palette: i32,
    pub weather_icon_mode: i32,
    pub weather_icon_size: Option<i32>,
    pub weather_icon_gap: Option<i32>,
    pub typeface: Option<String>,
    pub strip_weight: i32,
    pub uniform_strip_font: bool,
    pub theme_mode: i32,
    pub color_scheme: i32,
    pub dark_gauge_track: bool,
    pub network_mode: i32,
    pub network_all_interfaces: bool,
    pub service_interval_secs: u32,
    pub network_services: Vec<String>,
    pub custom_services: Vec<CustomService>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    service_order: Vec<String>,
    pub alerts: AlertPrefs,
    popup_layouts: HashMap<String, cards::PopupLayout>,
    pub taskbar_target: i32,
    pub history_seconds: HashMap<String, i32>,
    pub fixed_scale: Vec<String>,
    pub hidden_items: Vec<String>,
    styles: HashMap<String, StyleOverrides>,
    all_style: Option<StyleOverrides>,
    #[serde(default)]
    style_version: u32,
    pub gauges: GaugeDefaults,
    pub hidden_ai: Vec<String>,
    pub spacing: i32,
    pub battery_style: i32,
    pub gap: Option<i32>,
    pub font_size: i32,
    pub ui_font_size: i32,
    pub right_gaps: HashMap<String, i32>,
    pub hidden_batteries: Vec<String>,
    pub removed_batteries: Vec<String>,
    pub battery_names: HashMap<String, String>,
    pub low_battery_alert: bool,
    pub low_battery_threshold: i32,
    pub ai_pin: Option<String>,
    pub show_used_quota: bool,
    pub token_fallback: i32,
    pub city: String,
    pub latitude: f64,
    pub longitude: f64,
    pub auto_check_updates: bool,
    pub include_prerelease: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_version: Option<String>,
    #[serde(skip)]
    load_issue: Option<Arc<LoadIssue>>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            item_order: Vec::new(),
            metrics: vec!["CPU".into(), "内存".into(), "网络".into()],
            interval: 2,
            weather_condition: false,
            temperature_only: false,
            hide_network_arrows: false,
            network_arrow_weight: 1,
            network_arrow_color_mode: 0,
            network_up_palette: 0,
            network_down_palette: 0,
            weather_icon_mode: 2,
            weather_icon_size: None,
            weather_icon_gap: None,
            typeface: None,
            strip_weight: 1,
            uniform_strip_font: true,
            theme_mode: 0,
            color_scheme: 0,
            dark_gauge_track: true,
            network_mode: 0,
            network_all_interfaces: false,
            service_interval_secs: 0,
            network_services: Vec::new(),
            custom_services: Vec::new(),
            service_order: Vec::new(),
            alerts: Default::default(),
            popup_layouts: HashMap::new(),
            taskbar_target: 0,
            history_seconds: HashMap::new(),
            fixed_scale: Vec::new(),
            hidden_items: Vec::new(),
            styles: HashMap::new(),
            all_style: None,
            style_version: 1,
            gauges: GaugeDefaults::default(),
            hidden_ai: Vec::new(),
            spacing: 1,
            battery_style: Self::DEFAULT_BATTERY_STYLE,
            gap: None,
            font_size: 12,
            ui_font_size: 12,
            right_gaps: HashMap::new(),
            hidden_batteries: Vec::new(),
            removed_batteries: Vec::new(),
            battery_names: HashMap::new(),
            low_battery_alert: true,
            low_battery_threshold: 20,
            ai_pin: None,
            show_used_quota: false,
            token_fallback: 0,
            city: "上海".into(),
            latitude: 31.2304,
            longitude: 121.4737,
            auto_check_updates: true,
            include_prerelease: false,
            skipped_version: None,
            load_issue: None,
        }
    }
}

/// Snapshot only ordinary instrument fields; applying never touches gaps or global defaults.
#[derive(Clone, PartialEq, Eq)]
pub struct StyleSnapshot {
    styles: HashMap<String, StyleOverrides>,
    all_style: Option<StyleOverrides>,
    reset_fields: Option<(HashMap<String, i32>, GaugeDefaults, i32)>,
}

impl StyleSnapshot {
    pub fn capture(prefs: &Prefs, reset: bool) -> Self {
        Self {
            styles: prefs.styles.iter().filter(|(key, _)| !Prefs::is_readout(key))
                .map(|(key, style)| (key.clone(), style.clone())).collect(),
            all_style: prefs.all_style.clone(),
            reset_fields: reset.then(|| (
                prefs.right_gaps.iter().filter(|(key, _)| !Prefs::is_readout(key))
                    .map(|(key, gap)| (key.clone(), *gap)).collect(),
                prefs.gauges.clone(),
                prefs.battery_style,
            )),
        }
    }

    pub fn includes_reset_fields(&self) -> bool {
        self.reset_fields.is_some()
    }

    pub fn restore(&self, prefs: &mut Prefs) {
        prefs.styles.retain(|key, _| Prefs::is_readout(key));
        prefs.styles.extend(self.styles.clone());
        prefs.all_style = self.all_style.clone();
        if let Some((gaps, gauges, battery_style)) = &self.reset_fields {
            prefs.right_gaps.retain(|key, _| Prefs::is_readout(key));
            prefs.right_gaps.extend(gaps.clone());
            prefs.gauges = gauges.clone();
            prefs.battery_style = *battery_style;
        }
    }
}

impl Prefs {
    pub fn config_dir() -> PathBuf {
        if let Ok(custom) = std::env::var("STATBAR_CONFIG_DIR") {
            if !custom.trim().is_empty() {
                return PathBuf::from(custom);
            }
        }
        let base = std::env::var("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir());
        base.join("DockP")
    }

    pub fn load_from(dir: &Path) -> Self {
        let path = dir.join("settings.json");
        let (mut prefs, issue) = match fs::read(&path) {
            Ok(bytes) => {
                let backup_note = format!("首次保存前会在同目录备份原文件（settings.json.bak）；若备份失败则不会覆盖。\n{}", path.display());
                match decode_settings(&bytes) {
                    Ok((prefs, invalid)) if invalid.count == 0 => (prefs, None),
                    Ok((prefs, invalid)) => {
                        let paused = if invalid.paused_alert {
                            "受影响的提醒已暂停，请检查数值后重新开启。"
                        } else {
                            ""
                        };
                        let warning = format!("部分配置项无效，已恢复默认值或忽略：{}。{paused}\n{backup_note}", invalid.summary());
                        (prefs, Some((warning, Some(bytes))))
                    }
                    Err(error) => {
                        let warning = format!("配置文件格式有误，本次已使用默认设置：{error}。\n{backup_note}");
                        (Self::default(), Some((warning, Some(bytes))))
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound
                && fs::symlink_metadata(&path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) => (Self::default(), None),
            Err(error) => {
                let warning = format!("无法读取配置文件 {}：{error}。本次已使用默认设置且不会覆盖原文件，请检查文件或权限后重启。", path.display());
                (Self::default(), Some((warning, None)))
            }
        };
        if let Some((warning, original)) = issue {
            prefs.load_issue = Some(Arc::new(LoadIssue {
                warning,
                recovery: Mutex::new(Some(Recovery {
                    path,
                    canonical_dir: fs::canonicalize(dir).ok(),
                    original,
                    backup: None,
                })),
            }));
        }
        prefs.normalize();
        prefs
    }

    /// Diagnostic for this load, if settings were repaired or could not be read.
    /// Saves do not change this snapshot; reloading a clean file clears it.
    pub fn load_warning(&self) -> Option<&str> {
        self.load_issue.as_ref().map(|issue| issue.warning.as_str())
    }

    pub fn load() -> Self {
        Self::load_from(&Self::config_dir())
    }

    pub fn save_to(&self, dir: &Path) -> io::Result<()> {
        static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
        let json = serde_json::to_vec_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        fs::create_dir_all(dir)?;
        let dest = dir.join("settings.json");
        let mut recovery = self.load_issue.as_ref().map(|issue| {
            issue.recovery.lock().map_err(|_| io::Error::other("配置状态异常，未覆盖原文件。"))
        }).transpose()?;
        let pending = recovery.as_deref_mut().and_then(Option::as_mut).filter(|pending| {
            pending.path == dest || pending.canonical_dir.as_ref().is_some_and(|loaded_dir| {
                fs::canonicalize(dir).is_ok_and(|save_dir| save_dir == *loaded_dir)
            })
        });
        let (tmp, mut file) = loop {
            let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let tmp = dir.join(format!("settings.{}.{n}.tmp", std::process::id()));
            match fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
                Ok(file) => break (tmp, file),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        let written = file.write_all(&json).and_then(|()| file.sync_all());
        drop(file);
        let recovering = pending.is_some();
        let result = written.and_then(|()| {
            if let Some(pending) = pending {
                // Deny writes/replacement during backup, then release the handle just
                // before the rename (Windows cannot replace an open destination).
                let guard = pending.backup_original(&dest)?;
                drop(guard);
            }
            // A same-directory rename replaces the old file without removing it first.
            fs::rename(&tmp, &dest)
        });
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        } else if recovering {
            if let Some(mut recovery) = recovery {
                *recovery = None;
            }
        }
        result
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&Self::config_dir())
    }

    /// Commit the candidate to disk first; an error leaves both the live and saved prefs intact.
    pub fn update_and_save<T>(&mut self, update: impl FnOnce(&mut Self) -> T) -> io::Result<T> {
        self.update_and_save_to(&Self::config_dir(), update)
    }

    pub fn update_and_save_to<T>(
        &mut self,
        dir: &Path,
        update: impl FnOnce(&mut Self) -> T,
    ) -> io::Result<T> {
        let mut candidate = self.clone();
        let result = update(&mut candidate);
        candidate.save_to(dir)?;
        *self = candidate;
        Ok(result)
    }

    pub fn normalize(&mut self) {
        self.alerts.normalize();
        if !SERVICE_INTERVALS.contains(&self.service_interval_secs) {
            self.service_interval_secs = 0;
        }
        self.network_services.sort_unstable();
        self.network_services.dedup();
        let mut seen = Vec::new();
        for key in self.item_order.drain(..) {
            if !key.is_empty() && !seen.contains(&key) {
                seen.push(key);
            }
        }
        self.item_order = seen;

        if self.style_version == 0 {
            if let Some(all) = &mut self.all_style {
                all.migrate_pie_diameter();
                self.gauges.migrate_legacy(all);
            }
            for style in self.styles.values_mut() {
                style.migrate_pie_diameter();
            }
            self.style_version = 1;
        }
        self.font_size = self.font_size.clamp(8, 14);
        self.ui_font_size = self.ui_font_size.clamp(10, 14);
        self.low_battery_threshold = self.low_battery_threshold.clamp(10, 30);
        self.token_fallback = self.token_fallback.clamp(0, 2);
        if !(0..=2).contains(&self.weather_icon_mode) {
            self.weather_icon_mode = 2;
        }
        if !(0..=2).contains(&self.strip_weight) {
            self.strip_weight = 1;
        }
        if !(0..=2).contains(&self.theme_mode) {
            self.theme_mode = 0;
        }
        if !(0..=3).contains(&self.color_scheme) {
            self.color_scheme = 0;
        }
        if !(0..=2).contains(&self.network_mode) {
            self.network_mode = 0;
        }
        if !(0..=1).contains(&self.taskbar_target) {
            self.taskbar_target = 0;
        }
        if !(0..=2).contains(&self.network_arrow_weight) {
            self.network_arrow_weight = 1;
        }
        if !(0..=2).contains(&self.network_arrow_color_mode) {
            self.network_arrow_color_mode = 0;
        }
        let max_palette = PALETTE_COLORS.len() as i32 - 1;
        if !(0..=max_palette).contains(&self.network_up_palette) {
            self.network_up_palette = 0;
        }
        if !(0..=max_palette).contains(&self.network_down_palette) {
            self.network_down_palette = 0;
        }
        if !(0..=2).contains(&self.spacing) {
            self.spacing = 1;
        }
        if !(0..=2).contains(&self.battery_style) {
            self.battery_style = 2;
        }
        if !matches!(self.interval, 1 | 2 | 5) {
            self.interval = 2;
        }
        let current_ver = crate::update::version::current_version();
        self.skipped_version = self
            .skipped_version
            .as_deref()
            .and_then(crate::update::version::SemVer::parse)
            .filter(|v| *v > current_ver)
            .map(|v| v.to_string());
    }

    pub fn is_version_skipped(&self, version: &str) -> bool {
        let Some(skipped) = self.skipped_version.as_deref() else {
            return false;
        };
        match (
            crate::update::version::SemVer::parse(skipped),
            crate::update::version::SemVer::parse(version),
        ) {
            (Some(a), Some(b)) => a == b,
            _ => skipped.trim_start_matches(['v', 'V']) == version.trim_start_matches(['v', 'V']),
        }
    }

    pub fn default_weather_size(&self) -> i32 {
        let max_font = if self.temperature_only { 20 } else { 14 };
        (self.font_for("weather").min(max_font) + 9).clamp(17, 26)
    }

    pub fn weather_size(&self) -> i32 {
        self.weather_icon_size
            .unwrap_or_else(|| self.default_weather_size())
            .clamp(10, 28)
    }

    pub fn weather_gap(&self) -> i32 {
        self.weather_icon_gap.unwrap_or(2).clamp(0, 24)
    }

    pub fn is_token_count(key: &str) -> bool {
        key.starts_with("ai:") && key.ends_with(":tokens")
    }

    pub fn is_battery_removed(&self, id: &str) -> bool {
        self.removed_batteries.iter().any(|x| x == id)
    }

    pub fn remove_battery(&mut self, id: &str) {
        if id == "pc" || id.is_empty() {
            return;
        }
        if !self.removed_batteries.iter().any(|x| x == id) {
            self.removed_batteries.push(id.to_string());
        }
    }

    pub fn restore_removed_batteries(&mut self) {
        self.removed_batteries.clear();
    }

    pub fn is_readout(key: &str) -> bool {
        key == "weather" || key == "system:NET" || Self::is_token_count(key)
    }

    pub fn default_gap(&self) -> i32 {
        self.gap
            .unwrap_or(match self.spacing {
                0 => 2,
                2 => 12,
                _ => 6,
            })
            .clamp(0, 32)
    }

    pub fn gap_after(&self, key: &str) -> i32 {
        self.right_gaps
            .get(key)
            .copied()
            .unwrap_or_else(|| self.default_gap())
            .clamp(0, 32)
    }

    fn resolve_layers(&self, key: &str) -> StyleOverrides {
        let mut layers = StyleOverrides::default();
        if let Some(all) = self.all_style.as_ref().filter(|_| !Self::is_readout(key)) {
            layers.overlay(all);
        }
        if let Some(local) = self.styles.get(key) {
            layers.overlay(local);
        }
        layers
    }

    fn finish_style(&self, key: &str, layers: &StyleOverrides) -> MeterStyle {
        let mut style = layers.resolve(key.starts_with("power:") && self.battery_style == 1);
        if Self::is_token_count(key) {
            let text_mode = style.text_mode;
            style.preset(MeterKind::Text);
            style.text_mode = i32::from(text_mode == 1);
        } else if style.kind() == MeterKind::Text {
            style.text_mode = i32::from(style.text_mode == 1);
        }
        style
    }

    pub fn style_for(&self, key: &str) -> MeterStyle {
        let layers = self.resolve_layers(key);
        self.finish_style(key, &layers)
    }

    pub fn preview_style_for(&self, key: &str, kind: MeterKind) -> MeterStyle {
        let mut layers = self.resolve_layers(key);
        layers.shape = Some(kind as i32);
        layers.bar = Some(matches!(kind, MeterKind::Column | MeterKind::Horizontal));
        self.finish_style(key, &layers)
    }

    pub fn ui_font_scale(&self) -> f32 {
        self.ui_font_size as f32 / 12.0
    }

    pub fn font_for(&self, key: &str) -> i32 {
        self.strip_size(&self.style_for(key))
    }

    pub fn strip_size(&self, style: &MeterStyle) -> i32 {
        if self.uniform_strip_font {
            self.font_size
        } else {
            style.font_size.unwrap_or(self.font_size).clamp(8, 20)
        }
    }

    pub fn period_seconds(&self, key: &str) -> u64 {
        let Some(raw) = self.history_seconds.get(key).copied() else {
            return DEFAULT_HISTORY_SECS;
        };
        if raw <= 0 {
            return DEFAULT_HISTORY_SECS;
        }
        let val = raw as u64;
        if let Some(exact) = HISTORY_PERIODS.iter().find(|p| p.secs == val) {
            return exact.secs;
        }
        // Smoothly migrate legacy presets (120 -> 300, 6h/24h -> 1h) or custom values.
        match val {
            1..=30 => 30,
            31..=60 => 60,
            61..=300 => 300,
            301..=900 => 900,
            901..=1800 => 1800,
            _ => 3600,
        }
    }

    pub fn position(&self, key: &str) -> usize {
        self.item_order
            .iter()
            .position(|k| k == key)
            .unwrap_or(usize::MAX)
    }

    pub fn move_item(&mut self, available: &[&str], key: &str, target: &str, after: bool) -> bool {
        if key == target {
            return false;
        }
        let mut current: Vec<String> = Vec::new();
        for &item in available {
            if !current.iter().any(|s| s == item) {
                current.push(item.to_string());
            }
        }
        if !current.iter().any(|s| s == key) || !current.iter().any(|s| s == target) {
            return false;
        }
        let mut order: Vec<String> = self.item_order.clone();
        for item in &current {
            if !order.iter().any(|s| s == item) {
                order.push(item.clone());
            }
        }
        order.retain(|s| s != key);
        if let Some(idx) = order.iter().position(|s| s == target) {
            order.insert(idx + usize::from(after), key.to_string());
        } else {
            return false;
        }
        let filtered: Vec<&String> = order.iter().filter(|s| current.contains(*s)).collect();
        if filtered.iter().map(|s| s.as_str()).eq(current.iter().map(|s| s.as_str())) {
            return false;
        }
        self.item_order = order;
        true
    }

    pub fn service_enabled(&self, id: &str) -> bool {
        self.network_services.iter().any(|enabled| enabled == id)
    }

    pub fn toggle_service(&mut self, id: &str) {
        if SERVICES.iter().any(|service| service.id == id) {
            toggle_vec(&mut self.network_services, id);
        }
    }

    pub fn shown(&self, key: &str) -> bool {
        if let Some(idx) = MONITOR_KEYS.iter().position(|&k| k == key) {
            return self.metrics.iter().any(|m| m == MONITOR_TABS[idx]);
        }
        if let Some(id) = key.strip_prefix("power:") {
            return !self.hidden_batteries.iter().any(|b| b == id);
        }
        if key.starts_with("ai:") {
            return !self.hidden_ai.iter().any(|a| a == key);
        }
        !self.hidden_items.iter().any(|h| h == key)
    }

    pub fn toggle_item(&mut self, key: &str) {
        if let Some(idx) = MONITOR_KEYS.iter().position(|&k| k == key) {
            let tab = MONITOR_TABS[idx];
            if let Some(pos) = self.metrics.iter().position(|m| m == tab) {
                self.metrics.remove(pos);
            } else {
                self.metrics.push(tab.to_string());
            }
            return;
        }
        if let Some(id) = key.strip_prefix("power:") {
            toggle_vec(&mut self.hidden_batteries, id);
            return;
        }
        if key.starts_with("ai:") {
            toggle_vec(&mut self.hidden_ai, key);
            return;
        }
        toggle_vec(&mut self.hidden_items, key);
    }

    /// True when at least one system monitor metric is visible on the taskbar.
    /// Allows pausing background sampling when all monitor indicators are hidden.
    pub fn any_monitor_visible(&self) -> bool {
        MONITOR_KEYS.iter().any(|&k| self.shown(k))
    }

    pub fn set_meter_kind(&mut self, key: &str, kind: MeterKind) {
        let previous = self.style_for(key);
        self.edit_style(key, |style| {
            style.shape = Some(kind as i32);
            style.bar = Some(matches!(kind, MeterKind::Column | MeterKind::Horizontal));
            if kind == MeterKind::Text && previous.text_mode > 1 {
                style.text_mode = Some(0);
            }
        });
    }

    pub fn edit_style(&mut self, key: &str, edit: impl FnOnce(&mut StyleOverrides)) {
        let mut style = self.styles.remove(key).unwrap_or_default();
        edit(&mut style);
        if style != StyleOverrides::default() {
            self.styles.insert(key.to_string(), style);
        }
    }

    pub fn set_item_diameter(&mut self, key: &str, value: Option<i32>) {
        let pie = self.style_for(key).kind() == MeterKind::Pie;
        self.edit_style(key, |style| {
            if pie {
                style.pie_diameter = value;
            } else {
                style.diameter = value;
            }
        });
    }

    pub fn effective_global_gauges(&self) -> GaugeDefaults {
        let all = self.all_style.as_ref();
        GaugeDefaults {
            diameter: all.and_then(|s| s.diameter).or(self.gauges.diameter),
            column_width: all.and_then(|s| s.column_width).or(self.gauges.column_width),
            column_height: all.and_then(|s| s.column_height).or(self.gauges.column_height),
            horizontal_width: all.and_then(|s| s.horizontal_width).or(self.gauges.horizontal_width),
            horizontal_height: all.and_then(|s| s.horizontal_height).or(self.gauges.horizontal_height),
        }
    }

    pub fn set_global_diameter(&mut self, value: Option<i32>) {
        self.gauges.diameter = value;
        if let Some(all) = &mut self.all_style {
            all.diameter = None;
            if *all == StyleOverrides::default() {
                self.all_style = None;
            }
        }
    }

    pub fn set_global_col_w(&mut self, value: Option<i32>) {
        self.gauges.column_width = value;
        if let Some(all) = &mut self.all_style {
            all.column_width = None;
            if *all == StyleOverrides::default() {
                self.all_style = None;
            }
        }
    }

    pub fn set_global_col_h(&mut self, value: Option<i32>) {
        self.gauges.column_height = value;
        if let Some(all) = &mut self.all_style {
            all.column_height = None;
            if *all == StyleOverrides::default() {
                self.all_style = None;
            }
        }
    }

    pub fn set_global_horiz_w(&mut self, value: Option<i32>) {
        self.gauges.horizontal_width = value;
        if let Some(all) = &mut self.all_style {
            all.horizontal_width = None;
            if *all == StyleOverrides::default() {
                self.all_style = None;
            }
        }
    }

    pub fn set_global_horiz_h(&mut self, value: Option<i32>) {
        self.gauges.horizontal_height = value;
        if let Some(all) = &mut self.all_style {
            all.horizontal_height = None;
            if *all == StyleOverrides::default() {
                self.all_style = None;
            }
        }
    }

    pub fn restore_global_gauges(&mut self, before: &Self) {
        self.gauges = before.gauges.clone();
        self.all_style = before.all_style.clone();
    }

    pub fn restore_item_style(&mut self, key: &str, before: &Self) {
        self.edit_style(key, |style| *style = before.styles.get(key).cloned().unwrap_or_default());
    }

    /// Set only the selected appearance's fields. Latent sizes for other shapes and
    /// latent individual fonts (when not editable) remain in their original layers.
    pub fn apply_all_style(&mut self, key: &str) {
        if Self::is_readout(key) {
            return;
        }
        let selected = self.style_for(key);
        let kind = selected.kind();
        let editable_font = !self.uniform_strip_font && selected.text_mode != 2;
        let all = self.all_style.get_or_insert_with(StyleOverrides::default);
        all.shape = Some(kind as i32);
        all.bar = Some(matches!(kind, MeterKind::Column | MeterKind::Horizontal));
        all.weight = Some(selected.weight);
        all.text_mode = Some(selected.text_mode);
        all.palette = Some(selected.palette);
        if editable_font {
            let max = if selected.text_mode == 0 && kind != MeterKind::Horizontal { 14 } else { 20 };
            all.font_size = Some(selected.font_size.unwrap_or(self.font_size).clamp(8, max));
        }
        match kind {
            MeterKind::Ring => all.diameter = Some(selected.circle_size(&self.gauges)),
            MeterKind::Pie => all.pie_diameter = Some(selected.circle_size(&self.gauges)),
            MeterKind::Column => {
                all.column_width = Some(selected.bar_width(&self.gauges));
                all.column_height = Some(selected.bar_height(&self.gauges));
            }
            MeterKind::Horizontal => {
                all.horizontal_width = Some(selected.bar_width(&self.gauges));
                all.horizontal_height = Some(selected.bar_height(&self.gauges));
            }
            MeterKind::Text => {}
        }
        self.styles.retain(|key, local| {
            if Self::is_readout(key) {
                return true;
            }
            local.shape = None;
            local.bar = None;
            local.weight = None;
            local.text_mode = None;
            local.palette = None;
            if editable_font {
                local.font_size = None;
            }
            match kind {
                MeterKind::Ring => local.diameter = None,
                MeterKind::Pie => local.pie_diameter = None,
                MeterKind::Column => {
                    local.column_width = None;
                    local.column_height = None;
                }
                MeterKind::Horizontal => {
                    local.horizontal_width = None;
                    local.horizontal_height = None;
                }
                MeterKind::Text => {}
            }
            *local != StyleOverrides::default()
        });
    }

    const DEFAULT_BATTERY_STYLE: i32 = 2;

    pub fn can_reset_all_styles(&self) -> bool {
        self.all_style.is_some()
            || self.gauges != GaugeDefaults::default()
            || self.battery_style != Self::DEFAULT_BATTERY_STYLE
            || self.styles.keys().chain(self.right_gaps.keys()).any(|key| !Self::is_readout(key))
    }

    pub fn reset_all_styles(&mut self) {
        self.styles.retain(|key, _| Self::is_readout(key));
        self.right_gaps.retain(|key, _| Self::is_readout(key));
        self.all_style = None;
        self.gauges = GaugeDefaults::default();
        self.battery_style = Self::DEFAULT_BATTERY_STYLE;
    }

    /// Count distinct, currently known ordinary instruments with a changed effective
    /// appearance or changed local overrides (including those that are hidden).
    pub fn style_impact(&self, before: &Self, keys: &[String]) -> usize {
        keys.iter().map(String::as_str).collect::<HashSet<_>>().into_iter()
            .filter(|key| !Self::is_readout(key) && (
                self.styles.get(*key) != before.styles.get(*key)
                || self.right_gaps.get(*key) != before.right_gaps.get(*key)
                || self.appearance(key) != before.appearance(key)
            )).count()
    }

    fn appearance(&self, key: &str) -> MeterStyle {
        let mut style = self.style_for(key);
        let kind = style.kind();
        style.shape = kind as i32;
        style.bar = matches!(kind, MeterKind::Column | MeterKind::Horizontal);
        style.font_size = (style.text_mode != 2).then(|| {
            let max = if style.text_mode == 0 && kind != MeterKind::Horizontal { 14 } else { 20 };
            self.strip_size(&style).min(max)
        });
        style.diameter = matches!(kind, MeterKind::Ring | MeterKind::Pie)
            .then(|| style.circle_size(&self.gauges));
        style.column_width = (kind == MeterKind::Column).then(|| style.bar_width(&self.gauges));
        style.column_height = (kind == MeterKind::Column).then(|| style.bar_height(&self.gauges));
        style.horizontal_width = (kind == MeterKind::Horizontal).then(|| style.bar_width(&self.gauges));
        style.horizontal_height = (kind == MeterKind::Horizontal).then(|| style.bar_height(&self.gauges));
        style
    }

    pub fn can_revert_item(&self, key: &str) -> bool {
        if self.styles.contains_key(key) || self.right_gaps.contains_key(key) {
            return true;
        }
        if key != "system:NET" { return false; }
        let defaults = Self::default();
        self.network_arrow_weight != defaults.network_arrow_weight
            || self.network_arrow_color_mode != defaults.network_arrow_color_mode
            || self.network_up_palette != defaults.network_up_palette
            || self.network_down_palette != defaults.network_down_palette
    }

    pub fn revert_item(&mut self, key: &str) -> bool {
        if !self.can_revert_item(key) { return false; }
        self.styles.remove(key);
        self.right_gaps.remove(key);
        if key == "system:NET" {
            let defaults = Self::default();
            self.network_arrow_weight = defaults.network_arrow_weight;
            self.network_arrow_color_mode = defaults.network_arrow_color_mode;
            self.network_up_palette = defaults.network_up_palette;
            self.network_down_palette = defaults.network_down_palette;
        }
        true
    }
}

pub fn starts_on_login() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut buf = [0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            w!("StatBar"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    status.is_ok() && size > 2
}

pub fn set_starts_on_login(enable: bool) -> bool {
    use windows::core::{w, PCWSTR};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_SZ,
    };
    let mut key = HKEY::default();
    let open = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            0,
            KEY_SET_VALUE,
            &mut key,
        )
    };
    if open.is_err() {
        return false;
    }
    let ok = if enable {
        if let Ok(exe) = std::env::current_exe() {
            let quoted = format!("\"{}\"", exe.display());
            let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes =
                unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
            unsafe { RegSetValueExW(key, w!("StatBar"), 0, REG_SZ, Some(bytes)) }.is_ok()
        } else {
            false
        }
    } else {
        unsafe { RegDeleteValueW(key, PCWSTR(w!("StatBar").as_ptr())) }.is_ok()
    };
    unsafe {
        let _ = RegCloseKey(key);
    }
    ok
}

fn toggle_vec(list: &mut Vec<String>, id: &str) {
    if let Some(pos) = list.iter().position(|s| s == id) {
        list.remove(pos);
    } else {
        list.push(id.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_interval_defaults_off_and_round_trips_independently() {
        let (mut prefs, invalid) = decode_settings(
            br#"{"Interval":5,"NetworkAllInterfaces":true,"NetworkServices":["github"]}"#,
        ).unwrap();
        assert_eq!(invalid.count, 0);
        assert_eq!(prefs.service_interval_secs, 0);
        let dir = TestDir::new();
        for secs in SERVICE_INTERVALS {
            prefs.service_interval_secs = secs;
            prefs.save_to(&dir.0).unwrap();
            let saved = Prefs::load_from(&dir.0);
            assert!(saved.load_warning().is_none());
            assert_eq!(saved.service_interval_secs, secs);
            assert_eq!(saved.interval, 5);
            assert!(saved.network_all_interfaces);
            assert!(saved.service_enabled("github"));
        }
    }

    #[test]
    fn invalid_service_interval_only_disables_periodic_service_checks() {
        let bad_values = serde_json::json!([null, true, -1, 1, 10.5, 4_294_967_306_u64, "30"]);
        for value in bad_values.as_array().unwrap() {
            let raw = serde_json::json!({
                "ServiceIntervalSecs": value, "Interval": 1, "NetworkAllInterfaces": true,
                "NetworkServices": ["github"], "Alerts": {"CpuLoad": {"Enabled": true}}
            });
            let (prefs, invalid) = decode_settings(&serde_json::to_vec(&raw).unwrap()).unwrap();
            assert_eq!(invalid.summary(), "ServiceIntervalSecs");
            assert!(!invalid.paused_alert);
            assert_eq!(prefs.service_interval_secs, 0);
            assert_eq!(prefs.interval, 1);
            assert!(prefs.network_all_interfaces);
            assert!(prefs.service_enabled("github"));
            assert!(prefs.alerts.rule(AlertKind::CpuLoad).enabled);
        }
        let mut prefs = Prefs { service_interval_secs: 7, ..Prefs::default() };
        prefs.normalize();
        assert_eq!(prefs.service_interval_secs, 0);
    }

    #[test]
    fn service_checks_are_opt_in_and_independent_of_the_interval() {
        let mut prefs: Prefs = serde_json::from_str(r#"{"ServiceIntervalSecs":30}"#).unwrap();
        assert!(prefs.network_services.is_empty());
        prefs.toggle_service("google");
        prefs.toggle_service("github");
        prefs.toggle_service("google");
        prefs.toggle_service("other.example");
        assert_eq!(prefs.network_services, ["github"]);
        let (loaded, invalid) = decode_settings(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(invalid.count, 0);
        assert_eq!(loaded.service_interval_secs, 30);
        assert!(loaded.service_enabled("github"));
    }

    #[test]
    fn each_preset_can_be_enabled_and_disabled_independently() {
        let mut prefs = Prefs::default();
        for service in SERVICES {
            assert!(!prefs.service_enabled(service.id));
            prefs.toggle_service(service.id);
        }
        let (mut loaded, invalid) = decode_settings(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(invalid.count, 0);
        for service in SERVICES {
            assert!(loaded.service_enabled(service.id));
            loaded.toggle_service(service.id);
        }
        assert!(loaded.network_services.is_empty());
    }

    #[test]
    fn retired_presets_are_ignored_without_warning_or_reordering_other_services() {
        let dir = TestDir::new();
        let path = dir.0.join("settings.json");
        let raw = br#"{
            "NetworkServices":["retired","github"],
            "ServiceOrder":["jd","retired","https://one.test/","github"],
            "CustomServices":[{"Url":"https://one.test/","Enabled":true}],
            "ServiceIntervalSecs":30
        }"#;
        fs::write(&path, raw).unwrap();
        let prefs = Prefs::load_from(&dir.0);
        assert!(prefs.load_warning().is_none());
        assert_eq!(prefs.network_services, ["github"]);
        assert_eq!(prefs.service_order, ["jd", "https://one.test/", "github"]);
        assert_eq!(prefs.service_interval_secs, 30);
        let enabled: Vec<_> = prefs.ordered_services().into_iter()
            .filter(|s| s.enabled(&prefs)).map(|s| s.key()).collect();
        assert_eq!(enabled, ["https://one.test/", "github"]);
        assert_eq!(fs::read(path).unwrap(), raw);
    }

    #[test]
    fn malformed_service_entries_do_not_discard_other_settings() {
        let raw = br#"{"NetworkServices":["github","unknown",7,"github"],"ServiceIntervalSecs":30}"#;
        let (mut loaded, invalid) = decode_settings(raw).unwrap();
        loaded.normalize();
        assert_eq!(invalid.summary(), "NetworkServices");
        assert_eq!(loaded.network_services, ["github"]);
        assert_eq!(loaded.service_interval_secs, 30);
        let (loaded, invalid) = decode_settings(br#"{"NetworkServices":false,"Interval":1}"#).unwrap();
        assert_eq!(invalid.count, 1);
        assert!(loaded.network_services.is_empty());
        assert_eq!(loaded.interval, 1);
    }

    #[test]
    fn service_names_round_trip_without_changing_legacy_or_duplicate_labels() {
        let settings = r#"{"CustomServices":[
            {"Url":"https://legacy.test/","Enabled":false},
            {"Url":"https://home.test/","Name":"  家用网络  ","Enabled":true},
            {"Url":"https://other.test/","Name":"家用网络","Enabled":false}
        ]}"#;
        let (prefs, invalid) = decode_settings(settings.as_bytes()).unwrap();
        assert_eq!(invalid.count, 0);
        assert_eq!(prefs.custom_services.len(), 3);
        assert!(prefs.custom_services[0].name.is_empty());
        assert_eq!(prefs.custom_services[1].name, "家用网络");
        assert_eq!(prefs.custom_services[2].name, "家用网络");
        let saved = serde_json::to_value(&prefs).unwrap();
        assert!(saved["CustomServices"][0].get("Name").is_none());
        assert_eq!(saved["CustomServices"][1]["Name"], "家用网络");
        let (loaded, invalid) = decode_settings(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(invalid.count, 0);
        assert_eq!(loaded.custom_services, prefs.custom_services);
    }

    #[test]
    fn malformed_service_names_only_clear_the_label() {
        for name in [serde_json::json!(42), serde_json::json!("bad\nname"), serde_json::json!("x".repeat(65))] {
            let settings = serde_json::json!({"CustomServices":[
                {"Url":"https://example.test/","Name":name,"Enabled":true},
                {"Url":"https://other.test/","Name":"保留","Enabled":false}
            ]});
            let (prefs, invalid) = decode_settings(&serde_json::to_vec(&settings).unwrap()).unwrap();
            assert_eq!(invalid.summary(), "CustomServices");
            assert_eq!(prefs.custom_services, [
                CustomService { url: "https://example.test/".into(), name: String::new(), enabled: true },
                CustomService { url: "https://other.test/".into(), name: "保留".into(), enabled: false },
            ]);
        }
    }

    #[test]
    fn custom_services_survive_save_and_repair_without_affecting_diagnostics() {
        let dir = TestDir::new();
        let old = br#"{
            "ServiceIntervalSecs":30,"NetworkServices":["github"],
            "Alerts":{"CpuLoad":{"Enabled":true,"Threshold":85}},
            "CustomServices":[
                {"Url":"ExAmple.test:443","Enabled":false},
                {"Url":"https://example.test/","Enabled":true},
                {"Url":"github.com","Enabled":true},
                {"Url":"http://127.0.0.1:8000/Health","Enabled":true},
                {"Url":"bad host","Enabled":true},
                {"Url":"disabled.test"}, {"Url":"test","Enabled":"false"}, 42
            ]
        }"#;
        fs::write(dir.0.join("settings.json"), old).unwrap();
        let prefs = Prefs::load_from(&dir.0);
        assert!(prefs.load_warning().unwrap().contains("CustomServices"));
        assert_eq!(prefs.service_interval_secs, 30);
        assert_eq!(prefs.network_services, ["github"]);
        assert!(prefs.alerts.rule(AlertKind::CpuLoad).enabled);
        assert_eq!(prefs.custom_services, [
            CustomService { url: "https://example.test/".into(), name: String::new(), enabled: false },
            CustomService { url: "http://127.0.0.1:8000/Health".into(), name: String::new(), enabled: true },
        ]);
        prefs.save_to(&dir.0).unwrap();
        assert_eq!(fs::read(dir.0.join("settings.json.bak")).unwrap(), old);
        let loaded = Prefs::load_from(&dir.0);
        assert!(loaded.load_warning().is_none());
        assert_eq!(loaded.custom_services, prefs.custom_services);
        let (prefs, invalid) = decode_settings(br#"{"CustomServices":false,"Interval":1}"#).unwrap();
        assert_eq!(invalid.count, 1);
        assert_eq!(prefs.interval, 1);
        assert!(prefs.custom_services.is_empty());
    }

    #[test]
    fn ignores_legacy_disabled_and_order_fields() {
        let raw = r#"{
            "Disabled": ["weather"],
            "Order": ["system", "weather"],
            "ItemOrder": ["system:NET", "system:CPU"],
            "Metrics": ["CPU", "内存", "GPU"],
            "Interval": 1,
            "FontSize": 11
        }"#;
        let mut prefs: Prefs = serde_json::from_str(raw).unwrap();
        prefs.normalize();
        assert_eq!(prefs.interval, 1);
        assert_eq!(prefs.font_size, 11);
        assert!(prefs.shown("system:CPU"));
        assert!(prefs.shown("system:GPU"));
        assert!(!prefs.shown("system:NET"));

        let out = serde_json::to_string(&prefs).unwrap();
        assert!(!out.contains("\"Disabled\""));
        assert!(!out.contains("\"Order\""));
    }

    #[test]
    fn old_ai_source_flags_are_ignored_without_losing_display_preferences() {
        let old: Prefs = serde_json::from_str(r#"{"MagpieEnabled":false,"LocalAiEnabled":true,"CodexEnabled":true,"ClaudeEnabled":true,"ShowUsedQuota":true}"#).unwrap();
        assert!(old.show_used_quota);
        let saved = serde_json::to_string(&old).unwrap();
        for key in ["MagpieEnabled", "LocalAiEnabled", "ClaudeEnabled", "CodexEnabled"] {
            assert!(!saved.contains(key));
        }
    }

    #[test]
    fn ui_size_is_independent_of_existing_taskbar_settings() {
        let mut p: Prefs = serde_json::from_str(r#"{"FontSize":10}"#).unwrap();
        assert_eq!(p.ui_font_scale(), 1.0);
        p.ui_font_size = 14;
        let mut p: Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(p.font_for("system:CPU"), 10);
        p.font_size = 8;
        assert_eq!(p.ui_font_scale(), 14.0 / 12.0);
        p.ui_font_size = 0;
        p.normalize();
        assert_eq!(p.ui_font_size, 10);
        assert_eq!(p.font_for("weather"), 8);
    }

    #[test]
    fn uniform_size_preserves_individual_settings() {
        let mut prefs: Prefs = serde_json::from_str(r#"{"FontSize":10}"#).unwrap();
        for key in ["system:DISK", "system:NET", "weather", "ai:X:tokens", "power:pc"] {
            prefs.edit_style(key, |s| s.font_size = Some(11));
            assert_eq!(prefs.font_for(key), 10);
            prefs.uniform_strip_font = false;
            assert_eq!(prefs.font_for(key), 11);
            prefs.uniform_strip_font = true;
        }
    }

    #[test]
    fn global_gauge_sliders_clear_matching_all_style_dimension_lock() {
        let mut prefs = Prefs::default();
        prefs.set_meter_kind("system:CPU", MeterKind::Column);
        prefs.edit_style("system:CPU", |s| {
            s.column_width = Some(10);
            s.column_height = Some(22);
        });
        prefs.apply_all_style("system:CPU");
        assert_eq!(prefs.style_for("system:MEM").bar_width(&prefs.gauges), 10);
        assert_eq!(prefs.effective_global_gauges().column_width, Some(10));

        // Adjusting the global column width slider must immediately affect all non-overridden gauges.
        prefs.set_global_col_w(Some(16));
        assert_eq!(prefs.style_for("system:MEM").bar_width(&prefs.gauges), 16);
        assert_eq!(prefs.style_for("system:MEM").bar_height(&prefs.gauges), 22);
        assert_eq!(prefs.effective_global_gauges().column_width, Some(16));

        // Resetting restores default width while keeping shape from AllStyle.
        prefs.set_global_col_w(None);
        assert_eq!(prefs.style_for("system:MEM").kind(), MeterKind::Column);
        let default_col_w = MeterStyle { shape: MeterKind::Column as i32, ..Default::default() }
            .bar_width(&GaugeDefaults::default());
        assert_eq!(prefs.style_for("system:MEM").bar_width(&prefs.gauges), default_col_w);
    }

    #[test]
    fn move_item_reorders_cleanly() {
        let mut prefs = Prefs::default();
        let avail = ["system:CPU", "system:MEM", "system:NET"];
        assert!(prefs.move_item(&avail, "system:NET", "system:CPU", false));
        assert_eq!(
            prefs.item_order,
            vec!["system:NET", "system:CPU", "system:MEM"]
        );
    }

    #[test]
    fn pause_detection_when_all_monitor_metrics_hidden() {
        let mut prefs = Prefs::default();
        assert!(prefs.any_monitor_visible());
        prefs.metrics.clear();
        assert!(!prefs.any_monitor_visible());
    }

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .unwrap().as_nanos();
            let dir = std::env::temp_dir().join(format!("statbar-config-{}-{nanos}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn resolves_fields_independently_and_migrates_legacy_dimensions_once() {
        let mut p: Prefs = serde_json::from_str(r#"{
            "AllStyle":{"Shape":0,"Palette":3,"FontSize":16,"Diameter":25,"ColumnHeight":24},
            "Gauges":{"Diameter":20},
            "Styles":{"system:CPU":{"Palette":0},"system:MEM":{"Shape":3,"Diameter":27}},
            "UniformStripFont":false,"RightGaps":{"system:CPU":0},"Gap":12
        }"#).unwrap();
        p.normalize();
        let cpu = p.style_for("system:CPU");
        assert_eq!(cpu.palette, 0);
        assert_eq!(cpu.font_size, Some(16));
        assert_eq!(cpu.circle_size(&p.gauges), 20);
        assert_eq!(p.gauges.column_height, Some(24));
        assert_eq!(p.style_for("system:MEM").circle_size(&p.gauges), 27);
        assert_eq!(p.gap_after("system:CPU"), 0);
        p.normalize();
        assert_eq!(p.style_for("system:MEM").circle_size(&p.gauges), 27);
        assert_eq!(p.style_for("system:NET").palette, 0);
    }

    #[test]
    fn retired_theme_follows_system_without_resetting_color_scheme() {
        let dir = TestDir::new();
        let mut p = Prefs::default();
        p.theme_mode = 3;
        p.color_scheme = 3;
        p.save_to(&dir.0).unwrap();
        let loaded = Prefs::load_from(&dir.0);
        assert_eq!(loaded.theme_mode, 0);
        assert_eq!(loaded.color_scheme, 3);
    }

    #[test]
    fn bulk_application_overrides_existing_dimensions_and_survives_reload() {
        let dir = TestDir::new();
        let mut p = Prefs::default();
        p.theme_mode = 2;
        p.gauges.diameter = Some(20);
        p.set_item_diameter("system:CPU", Some(26));
        p.set_meter_kind("system:GPU", MeterKind::Pie);
        p.set_item_diameter("system:GPU", Some(22));
        p.edit_style("system:GPU", |s| s.font_size = Some(18));
        p.edit_style("system:NET", |s| s.font_size = Some(19));
        p.right_gaps.insert("system:GPU".into(), 0);
        let keys = ["system:CPU", "system:MEM", "system:GPU", "system:GPU", "system:NET"].map(String::from);
        let original = p.clone();
        p.apply_all_style("system:CPU");
        assert!(!p.shown("system:GPU"));
        assert_eq!(p.style_impact(&original, &keys), 3);
        assert_eq!(p.gauges.diameter, Some(20));
        p.save_to(&dir.0).unwrap();
        let mut p = Prefs::load_from(&dir.0);
        assert_eq!(p.theme_mode, 2);
        for key in &keys[..3] {
            assert_eq!(p.style_for(key).circle_size(&p.gauges), 26);
        }
        assert_eq!(p.style_for("system:NET").font_size, Some(19));
        assert_eq!(p.gap_after("system:GPU"), 0);
        p.set_meter_kind("system:GPU", MeterKind::Pie);
        assert_eq!(p.style_for("system:GPU").circle_size(&p.gauges), 22);
        p.uniform_strip_font = false;
        assert_eq!(p.font_for("system:GPU"), 18);
    }

    #[test]
    fn editable_font_uses_mode_limit_without_mutating_latent_font() {
        let mut p = Prefs::default();
        p.edit_style("system:CPU", |s| {
            s.font_size = Some(18);
            s.text_mode = Some(1);
        });
        assert_eq!(p.font_for("system:CPU"), 12);
        p.uniform_strip_font = false;
        assert_eq!(p.appearance("system:CPU").font_size, Some(18));
        p.edit_style("system:CPU", |s| s.text_mode = Some(0));
        assert_eq!(p.appearance("system:CPU").font_size, Some(14));
        assert_eq!(p.font_for("system:CPU"), 18);
        p.apply_all_style("system:CPU");
        assert_eq!(p.font_for("system:MEM"), 14);
    }

    #[test]
    fn undo_application_leaves_new_global_dimensions_and_readout_edits_alone() {
        let mut p = Prefs::default();
        p.set_meter_kind("system:CPU", MeterKind::Horizontal);
        p.edit_style("system:CPU", |s| s.horizontal_width = Some(90));
        let before = StyleSnapshot::capture(&p, false);
        p.apply_all_style("system:CPU");
        assert_eq!(p.style_for("system:GPU").bar_width(&p.gauges), 90);
        p.gauges.horizontal_width = Some(36);
        p.right_gaps.insert("system:CPU".into(), 0);
        p.edit_style("ai:X:tokens", |s| s.font_size = Some(15));
        before.restore(&mut p);
        assert!(StyleSnapshot::capture(&p, false) == before);
        assert_eq!(p.style_for("system:GPU").kind(), MeterKind::Ring);
        assert_eq!(p.style_for("system:CPU").bar_width(&p.gauges), 90);
        assert_eq!(p.gauges.horizontal_width, Some(36));
        assert_eq!(p.gap_after("system:CPU"), 0);
        assert_eq!(p.style_for("ai:X:tokens").font_size, Some(15));
    }

    #[test]
    fn reset_and_undo_preserve_unrelated_fields_and_single_revert_keeps_history() {
        let mut p = Prefs::default();
        let cpu = "system:CPU";
        p.gauges.column_width = Some(16);
        p.battery_style = 1;
        p.gap = Some(9);
        p.set_item_diameter(cpu, Some(28));
        p.right_gaps.insert(cpu.into(), 0);
        p.right_gaps.insert("weather".into(), 3);
        p.history_seconds.insert(cpu.into(), 300);
        p.fixed_scale.push(cpu.into());
        p.item_order.push(cpu.into());
        p.apply_all_style(cpu);
        let before = StyleSnapshot::capture(&p, true);
        p.reset_all_styles();
        assert!(p.all_style.is_none());
        assert_eq!(p.gauges, GaugeDefaults::default());
        assert_eq!(p.battery_style, 2);
        assert_eq!(p.gap_after(cpu), 9);
        assert_eq!(p.gap_after("weather"), 3);
        p.right_gaps.insert("weather".into(), 5);
        p.color_scheme = 3;
        before.restore(&mut p);
        assert!(StyleSnapshot::capture(&p, true) == before);
        assert_eq!(p.gap_after("weather"), 5);
        assert_eq!(p.color_scheme, 3);
        p.edit_style(cpu, |s| s.palette = Some(4));
        assert!(p.revert_item(cpu));
        assert_eq!(p.style_for(cpu).palette, 0);
        assert_eq!(p.gap_after(cpu), 9);
        assert_eq!(p.period_seconds(cpu), 300);
        assert_eq!(p.fixed_scale, [cpu]);
        assert_eq!(p.item_order, [cpu]);
    }

    #[test]
    fn invalid_alert_fields_keep_valid_preferences_and_pause_only_the_bad_rule() {
        let dir = TestDir::new();
        let path = dir.0.join("settings.json");
        let original = br#"{
            "ThemeMode":2,"City":"Oslo","ItemOrder":["system:CPU"],
            "AllStyle":{"Diameter":24},
            "PopupLayouts":{"system:CPU":{"Order":["hardware"],"ProcessCount":-1}},
            "Alerts":{
                "CpuLoad":{"Enabled":true,"Threshold":81,"DurationSecs":-1,"CooldownSecs":45},
                "MemoryLoad":{"Enabled":true,"Threshold":"80","DurationSecs":12},
                "GpuLoad":{"Enabled":"true","Threshold":72},
                "DiskFree":false,
                "AiGatewayUnavailable":{"Enabled":true,"DurationSecs":15}
            }
        }"#;
        fs::write(&path, original).unwrap();
        let mut prefs = Prefs::load_from(&dir.0);
        let warning = prefs.load_warning().unwrap();
        assert!(warning.contains("Alerts.CpuLoad.DurationSecs") && warning.contains("已暂停"));
        assert_eq!(prefs.theme_mode, 2);
        assert_eq!(prefs.city, "Oslo");
        assert_eq!(prefs.item_order, ["system:CPU"]);
        assert_eq!(prefs.gauges.diameter, Some(24));
        use crate::alerts::AlertKind::*;
        let cpu = prefs.alerts.rule(CpuLoad);
        assert!(!cpu.enabled);
        assert_eq!((cpu.threshold, cpu.duration_secs, cpu.cooldown_secs), (81.0, 60, 45));
        assert!(!prefs.alerts.rule(MemoryLoad).enabled);
        assert_eq!(prefs.alerts.rule(MemoryLoad).duration_secs, 12);
        assert!(!prefs.alerts.rule(GpuLoad).enabled);
        assert_eq!(prefs.alerts.rule(GpuLoad).threshold, 72.0);
        assert!(!prefs.alerts.rule(DiskFree).enabled);
        assert!(prefs.alerts.rule(AiGatewayUnavailable).enabled);
        assert_eq!(prefs.alerts.rule(AiGatewayUnavailable).duration_secs, 15);
        assert!(!prefs.alerts.needs_monitor());
        assert_eq!(fs::read(&path).unwrap(), original);

        prefs.update_and_save_to(&dir.0, |next| next.font_size = 10).unwrap();
        let saved = Prefs::load_from(&dir.0);
        assert!(saved.load_warning().is_none());
        assert_eq!(saved.font_size, 10);
        assert_eq!(saved.theme_mode, 2);
        assert_eq!(saved.city, "Oslo");
        assert_eq!(saved.item_order, ["system:CPU"]);
        assert_eq!(saved.gauges.diameter, Some(24));
        assert_eq!(saved.card_order("system:CPU"), ["trend", "hardware", "cores", "processes"]);
        assert_eq!(saved.process_count("system:CPU"), 6);
        assert_eq!(saved.alerts, prefs.alerts);
        assert_eq!(fs::read(dir.0.join("settings.json.bak")).unwrap(), original);
    }

    #[test]
    fn retired_ping_settings_are_ignored_without_enabling_services() {
        let dir = TestDir::new();
        let path = dir.0.join("settings.json");
        for raw in [
            r#"{"PingTarget":"www.google.com","Alerts":{"NetworkLatency":{"Enabled":true,"Threshold":500}}}"#,
            r#"{"PingTarget":"bad host","Alerts":{"NetworkLatency":{"Enabled":true,"Threshold":1500}}}"#,
            r#"{"PingTarget":7,"Alerts":{"NetworkLatency":false}}"#,
        ] {
            fs::write(&path, raw).unwrap();
            let prefs = Prefs::load_from(&dir.0);
            assert!(prefs.load_warning().is_none());
            assert_eq!(prefs.alerts, AlertPrefs::default());
            assert!(prefs.network_services.is_empty() && prefs.custom_services.is_empty());
            assert_eq!(prefs.service_interval_secs, 0);
            assert_eq!(fs::read_to_string(&path).unwrap(), raw);
            let saved = serde_json::to_value(&prefs).unwrap();
            assert!(saved.get("PingTarget").is_none());
            assert!(saved["Alerts"].get("NetworkLatency").is_none());
        }
    }

    #[test]
    fn out_of_range_threshold_cannot_trigger_an_alert() {
        let raw = br#"{"Alerts":{"GpuTemperature":{"Enabled":true,"Threshold":1500}}}"#;
        let (prefs, invalid) = decode_settings(raw).unwrap();
        assert!(invalid.paused_alert);
        assert_eq!(invalid.summary(), "Alerts.GpuTemperature.Threshold");
        let rule = prefs.alerts.rule(AlertKind::GpuTemperature);
        assert!(!rule.enabled);
        assert_eq!(rule.threshold, AlertPrefs::default().rule(AlertKind::GpuTemperature).threshold);
    }

    #[test]
    fn missing_file_is_clean_but_corrupt_file_is_backed_up_before_replacement() {
        let dir = TestDir::new();
        let path = dir.0.join("settings.json");
        let backup = dir.0.join("settings.json.bak");
        assert!(Prefs::load_from(&dir.0).load_warning().is_none());
        assert!(!path.exists());
        let original = b"{ invalid UTF-8: \xff";
        fs::write(&path, original).unwrap();
        fs::write(&backup, b"old backup").unwrap();
        let mut prefs = Prefs::load_from(&dir.0);
        assert!(prefs.load_warning().unwrap().contains("格式有误"));
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
        let guard = fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(&path).unwrap();
        assert!(prefs.save_to(&dir.0).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read(dir.0.join("settings.json.bak.1")).unwrap(), original);
        drop(guard);
        prefs.save_to(&dir.0).unwrap();
        prefs.font_size = 10;
        prefs.save_to(&dir.0).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), b"old backup");
        assert_eq!(fs::read(dir.0.join("settings.json.bak.1")).unwrap(), original);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 3);
        let saved = Prefs::load_from(&dir.0);
        assert!(saved.load_warning().is_none());
        assert_eq!(saved.font_size, 10);
    }

    #[test]
    fn unreadable_file_is_not_overwritten_even_if_read_access_returns() {
        let dir = TestDir::new();
        let path = dir.0.join("settings.json");
        let original = br#"{"ThemeMode":2}"#;
        fs::write(&path, original).unwrap();
        let guard = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let mut prefs = Prefs::load_from(&dir.0);
        assert!(prefs.load_warning().unwrap().contains("无法读取"));
        drop(guard);
        let error = prefs.update_and_save_to(&dir.0, |next| next.font_size = 10).unwrap_err();
        assert!(error.to_string().contains("无法备份"));
        assert_eq!(prefs.font_size, 12);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn recovery_leaves_original_and_live_preferences_when_backup_cannot_be_created() {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::{BOOLEAN, HANDLE};
        use windows::Win32::Storage::FileSystem::{
            FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_INFO,
            FILE_GENERIC_READ,
        };
        let dir = TestDir::new();
        let path = dir.0.join("settings.json");
        let backup_path = dir.0.join("settings.json.bak");
        let original = b"{";
        fs::write(&path, original).unwrap();
        let mut prefs = Prefs::load_from(&dir.0);
        // Hold a Windows delete-pending handle: the file name cannot be opened or
        // created until the handle closes, giving the backup a deterministic I/O error.
        fs::write(&backup_path, b"do not overwrite").unwrap();
        let backup = fs::OpenOptions::new().access_mode((FILE_GENERIC_READ | DELETE).0)
            .open(&backup_path).unwrap();
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: BOOLEAN(1) };
        unsafe {
            SetFileInformationByHandle(
                HANDLE(backup.as_raw_handle()),
                FileDispositionInfo,
                (&disposition as *const FILE_DISPOSITION_INFO).cast(),
                std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
            ).unwrap();
        }
        let error = prefs.update_and_save_to(&dir.0, |next| next.font_size = 10).unwrap_err();
        assert!(error.to_string().contains("无法备份"), "{error}");
        assert_eq!(prefs.font_size, 12);
        assert_eq!(fs::read(&path).unwrap(), original);
        drop(backup);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
        prefs.save_to(&dir.0).unwrap();
        assert_eq!(fs::read(&backup_path).unwrap(), original);
    }

    #[test]
    fn recovery_does_not_overwrite_externally_replaced_file() {
        let dir = TestDir::new();
        let path = dir.0.join("settings.json");
        fs::write(&path, b"{").unwrap();
        let prefs = Prefs::load_from(&dir.0);
        let replacement = br#"{"ThemeMode":2}"#;
        fs::write(&path, replacement).unwrap();
        assert!(prefs.save_to(&dir.0).unwrap_err().to_string().contains("已被其他程序修改"));
        assert_eq!(fs::read(&path).unwrap(), replacement);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn transactional_save_keeps_previous_prefs_when_replacement_fails() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = TestDir::new();
        let mut p = Prefs::default();
        p.save_to(&dir.0).unwrap();
        let path = dir.0.join("settings.json");
        let before = fs::read(&path).unwrap();
        // Deny delete sharing so renaming the temporary file over settings.json fails.
        let guard = fs::OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
        let failed = p.update_and_save_to(&dir.0, |next| next.font_size = 10);
        assert!(failed.is_err());
        assert_eq!(p.font_size, 12);
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
        drop(guard);
        assert_eq!(p.update_and_save_to(&dir.0, |next| { next.font_size = 10; 1 }).unwrap(), 1);
        assert_eq!(p.font_size, 10);
        assert_eq!(Prefs::load_from(&dir.0).font_size, 10);
    }

    #[test]
    fn style_reset_availability_matches_what_each_action_restores() {
        let mut prefs = Prefs::default();
        assert!(!prefs.can_reset_all_styles());
        assert!(!prefs.can_revert_item("system:CPU"));
        prefs.right_gaps.insert("weather".into(), 1);
        prefs.network_arrow_weight = 2;
        assert!(prefs.can_revert_item("weather"));
        assert!(prefs.can_revert_item("system:NET"));
        assert!(!prefs.can_reset_all_styles());
        prefs.set_meter_kind("system:CPU", MeterKind::Column);
        assert!(prefs.can_revert_item("system:CPU"));
        prefs.apply_all_style("system:CPU");
        assert!(!prefs.can_revert_item("system:CPU"));
        assert!(prefs.can_reset_all_styles());
        prefs.reset_all_styles();
        assert!(!prefs.can_reset_all_styles());
        assert!(prefs.can_revert_item("weather"));
        assert!(prefs.revert_item("system:NET"));
        assert!(!prefs.can_revert_item("system:NET"));
    }

    #[test]
    fn apply_all_style_preserves_readouts_and_reverts() {
        let mut prefs = Prefs::default();
        prefs.set_meter_kind("system:CPU", MeterKind::Column);
        prefs.edit_style("system:NET", |s| s.font_size = Some(14));
        prefs.apply_all_style("system:CPU");
        assert!(prefs.styles.contains_key("system:NET"));
        assert!(!prefs.styles.contains_key("system:CPU"));
        assert_eq!(prefs.style_for("system:MEM").kind(), MeterKind::Column);
        prefs.revert_item("system:NET");
        assert!(!prefs.styles.contains_key("system:NET"));
    }

    #[test]
    fn network_arrow_prefs_default_normalize_and_revert() {
        let mut legacy: Prefs = serde_json::from_str(r#"{"NetworkMode":0}"#).unwrap();
        legacy.normalize();
        assert_eq!(legacy.network_arrow_weight, 1);
        assert_eq!(legacy.network_arrow_color_mode, 0);
        assert_eq!(legacy.network_up_palette, 0);
        assert_eq!(legacy.network_down_palette, 0);

        legacy.network_arrow_weight = 9;
        legacy.network_arrow_color_mode = -1;
        legacy.network_up_palette = 99;
        legacy.network_down_palette = -3;
        legacy.normalize();
        assert_eq!(legacy.network_arrow_weight, 1);
        assert_eq!(legacy.network_arrow_color_mode, 0);
        assert_eq!(legacy.network_up_palette, 0);
        assert_eq!(legacy.network_down_palette, 0);

        assert!(!legacy.revert_item("system:NET"));
        legacy.network_arrow_weight = 0;
        legacy.network_arrow_color_mode = 2;
        legacy.network_up_palette = 4;
        legacy.network_down_palette = 1;
        legacy.network_mode = 1;
        assert!(legacy.revert_item("system:NET"));
        assert_eq!(legacy.network_arrow_weight, 1);
        assert_eq!(legacy.network_arrow_color_mode, 0);
        assert_eq!(legacy.network_up_palette, 0);
        assert_eq!(legacy.network_down_palette, 0);
        assert_eq!(legacy.network_mode, 1);
    }

    #[test]
    fn pie_follows_label_mode_and_preview_matches_set_meter_kind() {
        let mut prefs = Prefs::default();
        prefs.set_meter_kind("system:CPU", MeterKind::Horizontal);
        prefs.set_item_diameter("system:CPU", Some(26));
        for mode in 0..=3 {
            prefs.edit_style("system:CPU", |s| s.text_mode = Some(mode));
            for kind in [
                MeterKind::Text,
                MeterKind::Column,
                MeterKind::Horizontal,
                MeterKind::Ring,
                MeterKind::Pie,
            ] {
                let preview = prefs.preview_style_for("system:CPU", kind);
                let mut applied = prefs.clone();
                applied.set_meter_kind("system:CPU", kind);
                assert_eq!(
                    preview,
                    applied.style_for("system:CPU"),
                    "mode={mode} kind={kind:?}"
                );
                let expected_mode = if kind == MeterKind::Text {
                    i32::from(mode == 1)
                } else {
                    mode
                };
                assert_eq!(preview.text_mode, expected_mode);
            }
            assert_eq!(
                prefs.preview_style_for("system:CPU", MeterKind::Pie).diameter,
                None
            );
            assert_eq!(
                prefs.preview_style_for("system:CPU", MeterKind::Ring).diameter,
                Some(26)
            );
        }

        // Switching to Text from a graph-only mode normalizes text_mode instead of leaving a stale override.
        prefs.edit_style("system:CPU", |s| s.text_mode = Some(2));
        prefs.set_meter_kind("system:CPU", MeterKind::Text);
        assert_eq!(prefs.style_for("system:CPU").text_mode, 0);
        prefs.set_meter_kind("system:CPU", MeterKind::Pie);
        assert_eq!(prefs.style_for("system:CPU").text_mode, 0);
    }

    #[test]
    fn update_prefs_default_and_normalize_skipped_version() {
        let mut legacy: Prefs = serde_json::from_str(r#"{"Interval":2}"#).unwrap();
        legacy.normalize();
        assert!(legacy.auto_check_updates);
        assert!(!legacy.include_prerelease);
        assert_eq!(legacy.skipped_version, None);

        legacy.skipped_version = Some("v9.9.9".into());
        legacy.normalize();
        assert_eq!(legacy.skipped_version.as_deref(), Some("9.9.9"));
        assert!(legacy.is_version_skipped("9.9.9"));
        assert!(legacy.is_version_skipped("v9.9.9"));
        assert!(!legacy.is_version_skipped("9.9.8"));

        // Versions <= current or invalid are cleared on normalize.
        legacy.skipped_version = Some(env!("CARGO_PKG_VERSION").into());
        legacy.normalize();
        assert_eq!(legacy.skipped_version, None);

        legacy.skipped_version = Some("not-a-semver".into());
        legacy.normalize();
        assert_eq!(legacy.skipped_version, None);
    }

    #[test]
    fn history_period_supports_short_to_1h_presets_and_migrates_legacy_values() {
        let mut prefs = Prefs::default();
        assert_eq!(prefs.period_seconds("system:CPU"), DEFAULT_HISTORY_SECS);
        for spec in HISTORY_PERIODS {
            prefs.history_seconds.insert("system:CPU".into(), spec.secs as i32);
            assert_eq!(prefs.period_seconds("system:CPU"), spec.secs);
        }
        // Legacy 120s -> 300s, removed 6h/24h -> 3600s
        prefs.history_seconds.insert("system:CPU".into(), 120);
        assert_eq!(prefs.period_seconds("system:CPU"), 300);
        prefs.history_seconds.insert("system:CPU".into(), 86400);
        assert_eq!(prefs.period_seconds("system:CPU"), 3600);
        // Invalid non-positive -> default
        prefs.history_seconds.insert("system:CPU".into(), 0);
        assert_eq!(prefs.period_seconds("system:CPU"), DEFAULT_HISTORY_SECS);
    }
}
