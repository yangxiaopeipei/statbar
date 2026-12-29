pub mod icon;

use std::ffi::c_void;
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{Datelike, Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::config::Prefs;
use crate::http::{get_text, percent_encode, DEFAULT_MAX_BYTES};

pub const WM_WEATHER_DONE: u32 = WM_APP + 11;
pub const WM_CITY_SEARCH_DONE: u32 = WM_APP + 12;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct City {
    pub name: String,
    #[serde(default)]
    pub admin1: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    pub latitude: f64,
    pub longitude: f64,
}

impl City {
    pub fn display_label(&self) -> String {
        let mut parts = vec![self.name.as_str()];
        if let Some(ref a) = self.admin1 {
            if !a.trim().is_empty() && !parts.contains(&a.as_str()) {
                parts.push(a.as_str());
            }
        }
        if let Some(ref c) = self.country {
            if !c.trim().is_empty() && !parts.contains(&c.as_str()) {
                parts.push(c.as_str());
            }
        }
        parts.join(" · ")
    }
}

#[derive(Debug, Deserialize)]
struct CityResult {
    #[serde(default)]
    results: Vec<City>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conditions {
    pub time: String,
    pub temperature_2m: f64,
    pub apparent_temperature: f64,
    pub relative_humidity_2m: i32,
    pub weather_code: i32,
    pub is_day: i32,
    pub wind_speed_10m: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Daily {
    pub time: Vec<String>,
    pub weather_code: Vec<i32>,
    pub temperature_2m_max: Vec<f64>,
    pub temperature_2m_min: Vec<f64>,
    #[serde(default)]
    pub precipitation_probability_max: Vec<Option<i32>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hourly {
    pub time: Vec<String>,
    pub weather_code: Vec<i32>,
    pub is_day: Vec<i32>,
    pub temperature_2m: Vec<f64>,
    #[serde(default)]
    pub precipitation_probability: Vec<Option<i32>>,
    #[serde(default)]
    pub uv_index: Vec<Option<f64>>,
    #[serde(default)]
    pub dew_point_2m: Vec<Option<f64>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Forecast {
    pub current: Conditions,
    pub daily: Daily,
    pub hourly: Hourly,
    #[serde(default)]
    pub lat: f64,
    #[serde(default)]
    pub lon: f64,
    #[serde(default)]
    pub updated: i64,
}

impl Forecast {
    pub fn matches(&self, lat: f64, lon: f64) -> bool {
        (self.lat - lat).abs() < 1e-6 && (self.lon - lon).abs() < 1e-6
    }

    pub fn complete(&self) -> bool {
        let days = self.daily.time.len();
        let hours = self.hourly.time.len();
        self.current.time.len() >= 16
            && days >= 5
            && hours >= 30
            && self.daily.weather_code.len() == days
            && self.daily.temperature_2m_min.len() == days
            && self.daily.temperature_2m_max.len() == days
            && self.hourly.weather_code.len() == hours
            && self.hourly.is_day.len() == hours
            && self.hourly.precipitation_probability.len() == hours
            && self.hourly.temperature_2m.len() == hours
            && self
                .daily
                .time
                .iter()
                .all(|t| NaiveDate::parse_from_str(t, "%Y-%m-%d").is_ok())
            && self.hourly.time.iter().all(|t| t.len() >= 16)
    }

    pub fn current_hour_index(&self) -> Option<usize> {
        self.hourly
            .time
            .iter()
            .rposition(|t| t.as_str() <= self.current.time.as_str())
    }

    #[allow(dead_code)]
    pub fn updated_hhmm(&self) -> String {
        if self.updated <= 0 {
            return "等待更新".into();
        }
        let today = Local::now().date_naive();
        Local
            .timestamp_opt(self.updated, 0)
            .single()
            .map(|dt| {
                if dt.date_naive() == today {
                    format!("{} 更新", dt.format("%H:%M"))
                } else {
                    format!("{} 更新", dt.format("%m/%d %H:%M"))
                }
            })
            .unwrap_or_else(|| "已更新".into())
    }
}

pub fn describe_code(code: i32) -> &'static str {
    match code {
        0 => "晴",
        1 => "晴间多云",
        2 => "多云",
        3 => "阴",
        45 | 48 => "雾",
        51..=57 => "毛毛雨",
        61 => "小雨",
        63 => "中雨",
        65 => "大雨",
        66 | 67 => "冻雨",
        71..=77 => "雪",
        80..=82 => "阵雨",
        85 | 86 => "阵雪",
        95 => "雷雨",
        96 | 99 => "雷暴冰雹",
        _ => "未知",
    }
}

pub fn weekday_zh(date_str: &str, index: usize) -> String {
    if let Ok(d) = NaiveDate::parse_from_str(date_str, "%Y-%m-%d") {
        let today = Local::now().date_naive();
        let diff = (d - today).num_days();
        if diff == 0 {
            return "今天".into();
        }
        if diff == 1 {
            return "明天".into();
        }
        if diff == -1 {
            return "昨天".into();
        }
        let name = match d.weekday() {
            chrono::Weekday::Mon => "周一",
            chrono::Weekday::Tue => "周二",
            chrono::Weekday::Wed => "周三",
            chrono::Weekday::Thu => "周四",
            chrono::Weekday::Fri => "周五",
            chrono::Weekday::Sat => "周六",
            chrono::Weekday::Sun => "周日",
        };
        if diff < -1 || diff > 6 {
            return d.format("%m/%d").to_string();
        }
        return name.into();
    }
    if index == 0 {
        return "今天".into();
    }
    if index == 1 {
        return "明天".into();
    }
    date_str.to_string()
}

pub fn fetch_forecast(lat: f64, lon: f64) -> Result<Forecast, String> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&timezone=auto&forecast_days=5\
        &current=temperature_2m,weather_code,apparent_temperature,relative_humidity_2m,is_day,wind_speed_10m\
        &wind_speed_unit=ms&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max\
        &hourly=weather_code,temperature_2m,precipitation_probability,is_day,uv_index,dew_point_2m"
    );
    let raw = get_text(&url, 10_000, DEFAULT_MAX_BYTES).map_err(|e| e.0)?;
    let mut f: Forecast = serde_json::from_str(&raw).map_err(|e| format!("解析失败: {e}"))?;
    if !f.complete() {
        return Err("天气数据不完整".into());
    }
    f.lat = lat;
    f.lon = lon;
    f.updated = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Ok(f)
}

pub fn search_cities(query: &str) -> Result<Vec<City>, String> {
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?count=6&language=zh&name={}",
        percent_encode(query)
    );
    let raw = get_text(&url, 10_000, DEFAULT_MAX_BYTES).map_err(|e| e.0)?;
    let res: CityResult = serde_json::from_str(&raw).map_err(|e| format!("解析失败: {e}"))?;
    Ok(res.results)
}

struct FetchOutcome {
    lat: f64,
    lon: f64,
    result: Result<Forecast, String>,
}

pub struct WeatherModule {
    pub data: Option<Forecast>,
    pub failed: bool,
    pub loading: bool,
    refresh_pending: bool,
    next_poll: Option<Instant>,
    pending_fetch: Arc<Mutex<Option<FetchOutcome>>>,
    pub search_results: Vec<City>,
    pub search_status: Option<String>,
    pub searching: bool,
    search_seq: u64,
    pending_search: Arc<Mutex<Option<(u64, Result<Vec<City>, String>)>>>,
}

impl WeatherModule {
    pub fn new(prefs: &Prefs) -> Self {
        let mut module = Self {
            data: None,
            failed: false,
            loading: false,
            refresh_pending: false,
            next_poll: None,
            pending_fetch: Arc::new(Mutex::new(None)),
            search_results: Vec::new(),
            search_status: None,
            searching: false,
            search_seq: 0,
            pending_search: Arc::new(Mutex::new(None)),
        };
        if let Some(cached) = load_cache() {
            if cached.complete() && cached.matches(prefs.latitude, prefs.longitude) {
                module.data = Some(cached);
            }
        }
        module
    }

    pub fn interval(&self) -> Duration {
        Duration::from_secs(if self.failed { 180 } else { 900 })
    }

    pub fn poll_if_due(&mut self, host_hwnd: HWND, prefs: &Prefs, force: bool) {
        if self.loading {
            if force {
                self.refresh_pending = true;
            }
            return;
        }
        let due = force || self.next_poll.map_or(true, |t| Instant::now() >= t);
        if !due {
            return;
        }
        self.loading = true;
        let lat = prefs.latitude;
        let lon = prefs.longitude;
        let pending = Arc::clone(&self.pending_fetch);
        let raw_hwnd = host_hwnd.0 as isize;
        std::thread::spawn(move || {
            let result = fetch_forecast(lat, lon);
            if let Ok(mut g) = pending.lock() {
                *g = Some(FetchOutcome { lat, lon, result });
            }
            unsafe {
                let _ = PostMessageW(
                    HWND(raw_hwnd as *mut c_void),
                    WM_WEATHER_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    pub fn on_fetch_done(&mut self, prefs: &Prefs, host_hwnd: HWND) {
        self.loading = false;
        let outcome = self.pending_fetch.lock().ok().and_then(|mut g| g.take());
        if std::mem::take(&mut self.refresh_pending) {
            self.poll_if_due(host_hwnd, prefs, true);
            return;
        }
        if let Some(out) = outcome {
            if (out.lat - prefs.latitude).abs() > 1e-6 || (out.lon - prefs.longitude).abs() > 1e-6 {
                self.poll_if_due(host_hwnd, prefs, true);
                return;
            }
            match out.result {
                Ok(forecast) => {
                    save_cache(&forecast);
                    self.data = Some(forecast);
                    self.failed = false;
                }
                Err(_) => {
                    self.failed = true;
                }
            }
            self.next_poll = Some(Instant::now() + self.interval());
        }
    }

    pub fn start_city_search(&mut self, host_hwnd: HWND, query: &str) {
        let trimmed = query.trim();
        if trimmed.chars().count() < 2 {
            self.search_seq = self.search_seq.wrapping_add(1);
            self.searching = false;
            self.search_results.clear();
            self.search_status = Some("请至少输入 2 个字。".into());
            return;
        }
        self.search_seq = self.search_seq.wrapping_add(1);
        let seq = self.search_seq;
        self.searching = true;
        self.search_results.clear();
        self.search_status = Some("正在搜索…".into());
        let q = trimmed.to_string();
        let pending = Arc::clone(&self.pending_search);
        let raw_hwnd = host_hwnd.0 as isize;
        std::thread::spawn(move || {
            let res = search_cities(&q);
            if let Ok(mut g) = pending.lock() {
                *g = Some((seq, res));
            }
            unsafe {
                let _ = PostMessageW(
                    HWND(raw_hwnd as *mut c_void),
                    WM_CITY_SEARCH_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    pub fn on_city_search_done(&mut self) {
        let res = self.pending_search.lock().ok().and_then(|mut g| g.take());
        let Some((seq, outcome)) = res else {
            return;
        };
        if seq != self.search_seq {
            return;
        }
        self.searching = false;
        match outcome {
            Ok(cities) => {
                if cities.is_empty() {
                    self.search_status = Some("没找到对应城市，试试拼音或英文名。".into());
                } else {
                    self.search_status = None;
                }
                self.search_results = cities;
            }
            Err(_) => {
                self.search_results.clear();
                self.search_status = Some("搜索城市失败，请检查网络后重试。".into());
            }
        }
    }

    pub fn select_city(&mut self, prefs: &mut Prefs, city: &City, host_hwnd: HWND) -> std::io::Result<()> {
        prefs.update_and_save(|next| {
            next.city = city.name.clone();
            next.latitude = city.latitude;
            next.longitude = city.longitude;
        })?;
        self.data = None;
        self.failed = false;
        self.search_results.clear();
        self.search_status = None;
        self.searching = false;
        self.next_poll = None;
        self.poll_if_due(host_hwnd, prefs, true);
        Ok(())
    }
}

fn load_cache() -> Option<Forecast> {
    let path = Prefs::config_dir().join("weather.json");
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_cache(forecast: &Forecast) {
    let dir = Prefs::config_dir();
    let _ = fs::create_dir_all(&dir);
    let dest = dir.join("weather.json");
    let tmp = dir.join(format!("weather.{}.tmp", std::process::id()));
    if let Ok(json) = serde_json::to_string(forecast) {
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::remove_file(&dest);
            let _ = fs::rename(&tmp, &dest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weather_codes_describe_correctly() {
        assert_eq!(describe_code(0), "晴");
        assert_eq!(describe_code(45), "雾");
        assert_eq!(describe_code(63), "中雨");
        assert_eq!(describe_code(95), "雷雨");
        assert_eq!(describe_code(999), "未知");
    }

    #[test]
    fn validates_complete_forecast_json() {
        let mut h_time = Vec::new();
        let mut h_code = Vec::new();
        let mut h_day = Vec::new();
        let mut h_temp = Vec::new();
        let mut h_prob = Vec::new();
        for i in 0..36 {
            h_time.push(format!("2026-12-19T{:02}:00", i % 24));
            h_code.push(1);
            h_day.push(1);
            h_temp.push(12.5);
            h_prob.push(Some(10));
        }
        let f = Forecast {
            current: Conditions {
                time: "2026-12-19T12:00".into(),
                temperature_2m: 14.2,
                apparent_temperature: 13.1,
                relative_humidity_2m: 55,
                weather_code: 1,
                is_day: 1,
                wind_speed_10m: 3.4,
            },
            daily: Daily {
                time: vec![
                    "2026-12-19".into(),
                    "2026-12-20".into(),
                    "2026-12-21".into(),
                    "2026-12-22".into(),
                    "2026-12-23".into(),
                ],
                weather_code: vec![1, 2, 3, 61, 0],
                temperature_2m_max: vec![15.0, 14.0, 13.0, 11.0, 12.0],
                temperature_2m_min: vec![7.0, 6.0, 5.0, 4.0, 3.0],
                precipitation_probability_max: vec![Some(10), Some(20), Some(30), Some(80), Some(5)],
            },
            hourly: Hourly {
                time: h_time,
                weather_code: h_code,
                is_day: h_day,
                temperature_2m: h_temp,
                precipitation_probability: h_prob,
                uv_index: vec![Some(3.0); 36],
                dew_point_2m: vec![Some(6.0); 36],
            },
            lat: 31.2304,
            lon: 121.4737,
            updated: 1700000000,
        };
        assert!(f.complete());
        assert!(f.matches(31.2304, 121.4737));
        let today = Local::now().date_naive();
        let tomorrow = today + chrono::Duration::days(1);
        let past = today - chrono::Duration::days(3);
        assert_eq!(weekday_zh(&today.format("%Y-%m-%d").to_string(), 0), "今天");
        assert_eq!(weekday_zh(&tomorrow.format("%Y-%m-%d").to_string(), 1), "明天");
        assert_eq!(weekday_zh(&past.format("%Y-%m-%d").to_string(), 0), past.format("%m/%d").to_string());
    }

    #[test]
    fn stale_city_search_is_ignored_and_city_switch_queues_when_loading() {
        let prefs = Prefs::default();
        let mut w = WeatherModule::new(&prefs);
        w.loading = true;
        w.poll_if_due(HWND::default(), &prefs, true);
        assert!(w.refresh_pending);

        w.search_seq = 2;
        w.searching = true;
        *w.pending_search.lock().unwrap() = Some((1, Ok(vec![])));
        w.on_city_search_done();
        assert!(w.searching, "stale sequence must not clear active search");

        *w.pending_search.lock().unwrap() = Some((2, Ok(vec![])));
        w.on_city_search_done();
        assert!(!w.searching);
        assert!(w.search_status.is_some());
    }
}
