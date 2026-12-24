pub mod magpie;
pub mod model;

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate, TimeZone};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::config::Prefs;
use crate::theme::{BLUE, CORAL, GOLD, MINT, PURPLE};
use magpie::{GatewayUsage, Snapshot};
use model::{now_unix, Quota, Service};

pub const WM_AI_DONE: u32 = WM_APP + 14;

#[derive(Debug, Clone)]
pub struct AiIndicator {
    pub key: String,
    pub name: String,
    pub label: String,
    pub reading: String,
    pub accent: &'static str,
    pub hint: String,
    pub level: Option<f64>,
}

pub struct QuotaWindow<'a> {
    pub quota: &'a Quota,
    pub key: String,
    pub name: String,
    ordinal: usize,
}

pub fn quota_windows(service: &Service) -> Vec<QuotaWindow<'_>> {
    let route = service.route();
    let mut seen = HashMap::<i32, usize>::new();
    let now = now_unix();
    service.limits.iter().filter(|q| q.valid(now)).map(|quota| {
        let minutes = quota.window_minutes;
        let ordinal = seen.entry(minutes).or_default();
        *ordinal += 1;
        let mut name = quota.window_name();
        if *ordinal > 1 { name.push_str(&format!(" #{ordinal}")); }
        QuotaWindow { quota, key: format!("{route}:{minutes}:{ordinal}"), name, ordinal: *ordinal }
    }).collect()
}

pub fn format_count(n: i64) -> String {
    if n < 1_000 {
        n.to_string()
    } else if n < 1_000_000 {
        format_1dec(n as f64 / 1_000.0, "K")
    } else if n < 1_000_000_000 {
        format_1dec(n as f64 / 1_000_000.0, "M")
    } else {
        format_1dec(n as f64 / 1_000_000_000.0, "B")
    }
}

pub fn format_grouped_int(n: i64) -> String {
    let neg = n < 0;
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + usize::from(neg));
    if neg {
        out.push('-');
    }
    for (i, ch) in digits.chars().enumerate() {
        let rem = digits.len() - i;
        if i > 0 && rem % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn format_1dec(v: f64, suffix: &str) -> String {
    let r = (v * 10.0).round() / 10.0;
    if (r - r.round()).abs() < 0.05 {
        format!("{:.0}{suffix}", r)
    } else {
        format!("{:.1}{suffix}", r)
    }
}

pub fn short_window(minutes: i32) -> String {
    if minutes <= 0 {
        "限额".into()
    } else if minutes % 1440 == 0 {
        format!("{}d", minutes / 1440)
    } else if minutes % 60 == 0 {
        format!("{}h", minutes / 60)
    } else {
        format!("{}m", minutes)
    }
}

pub fn format_local_date(ts: i64) -> String {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|dt| dt.format("%m/%d %H:%M").to_string())
        .unwrap_or_default()
}

pub fn format_reset(q: &Quota) -> String {
    if q.no_expiry { "未提供重置时间".into() } else { format!("{} 重置", format_local_date(q.resets_at)) }
}

pub fn format_remaining_time(q: &Quota) -> String {
    if q.no_expiry { return String::new(); }
    let diff = q.resets_at - now_unix();
    if diff < 60 {
        return "即将重置".into();
    }
    let mins = diff / 60;
    let hours = mins / 60;
    let days = hours / 24;
    if days >= 1 {
        format!("{} 天 {} 小时后", days, hours % 24)
    } else if hours >= 1 {
        format!("{} 小时 {} 分后", hours, mins % 60)
    } else {
        format!("{} 分后", mins)
    }
}

pub fn mask_email(user: &str) -> String {
    let trimmed = user.trim();
    if let Some(pos) = trimmed.find('@') {
        if pos > 0 {
            let first = trimmed.chars().next().unwrap_or('*');
            return format!("{first}***{}", &trimmed[pos..]);
        }
    }
    trimmed.to_string()
}

pub fn format_plan(plan: Option<&str>) -> String {
    let Some(p) = plan else {
        return String::new();
    };
    if p == "self_serve_business_prolite" {
        return "Business Pro Lite".into();
    }
    let cleaned = p.replace("self_serve_", "").replace('_', " ");
    cleaned
        .split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                None => String::new(),
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn indicators_for_service(s: &Service, prefs: &Prefs) -> Vec<AiIndicator> {
    let mut out = Vec::new();
    let provider = if s.account > 0 {
        s.name.split_once(" #").map_or(s.name.as_str(), |(name, _)| name)
    } else {
        s.name.as_str()
    };
    let label = if provider == "Claude Code" {
        "Claude"
    } else {
        provider
    };
    let color = match provider {
        "Claude Code" => CORAL,
        "Codex" => MINT,
        _ => PURPLE,
    };
    let windows = quota_windows(s);
    let mut short_name = match label {
        "Antigravity" => "AG".to_string(),
        "Codex" => "CX".to_string(),
        "Claude" => "CL".to_string(),
        _ => label.chars().take(2).collect::<String>(),
    };
    if s.account > 0 { short_name.push_str(&s.account.to_string()); }
    let single = windows.len() == 1 && s.account == 0;
    for window in windows {
        let q = window.quota;
        let minutes = q.window_minutes;
        let idx = window.ordinal;
        let used = q.used_percent.unwrap_or(0.0);
        let left = (100.0 - used).clamp(0.0, 100.0);
        let display = if prefs.show_used_quota { used } else { left };
        let cell_label = if single {
            label.to_string()
        } else {
            format!(
                "{short_name} {}{}",
                short_window(minutes),
                if idx > 1 { format!("·{idx}") } else { String::new() }
            )
        };
        let accent = if minutes >= 10080 {
            if color == CORAL { GOLD } else { BLUE }
        } else {
            color
        };
        out.push(AiIndicator {
            key: window.key,
            name: format!("{} · {}", s.name, window.name),
            label: cell_label,
            reading: format_1dec(display, "%"),
            accent,
            hint: format!(
                "已用 {}  ·  剩余 {}\n{}  ·  Magpie",
                format_1dec(used, "%"),
                format_1dec(left, "%"),
                format_reset(q)
            ),
            level: Some(display),
        });
    }
    out
}

const POLL_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct AiModule {
    pub services: Vec<Service>,
    pub warnings: Vec<String>,
    pub connected: bool,
    pub today: Option<GatewayUsage>,
    pub week: Option<GatewayUsage>,
    polling: bool,
    next_poll: Option<Instant>,
    alert_polled_at: Option<Instant>,
    pending: Arc<Mutex<Option<(Instant, Snapshot)>>>,
}

impl AiModule {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn today(&self) -> Option<&GatewayUsage> {
        self.today_on(Local::now().date_naive())
    }

    pub fn today_on(&self, day: NaiveDate) -> Option<&GatewayUsage> {
        self.today.as_ref().filter(|report| report.requested_day == Some(day))
    }

    pub fn gateway_reachable(&self) -> bool {
        self.connected || self.today.is_some() || self.week.is_some()
    }

    pub fn indicators(&self, prefs: &Prefs) -> Vec<AiIndicator> {
        self.indicators_on(prefs, Local::now().date_naive())
    }

    fn indicators_on(&self, prefs: &Prefs, day: NaiveDate) -> Vec<AiIndicator> {
        let mut ordered: Vec<_> = self.services.iter().collect();
        if let Some(ref pin) = prefs.ai_pin {
            ordered.sort_by_key(|s| !s.name.eq_ignore_ascii_case(pin));
        }
        let mut items: Vec<_> = ordered.into_iter().flat_map(|s| indicators_for_service(s, prefs)).collect();
        if items.is_empty() && prefs.token_fallback != 2 {
            let (report, period) = if prefs.token_fallback == 1 {
                (self.week.as_ref(), "近 7 天")
            } else {
                (self.today_on(day), "今日")
            };
            if let Some(tokens) = report.and_then(GatewayUsage::tokens) {
                items.push(AiIndicator {
                    key: "ai:MAGPIE:tokens".into(),
                    name: format!("Magpie · {period} Token"),
                    label: "AI".into(),
                    reading: format_count(tokens),
                    accent: PURPLE,
                    hint: format!("Magpie {period}输入与输出 Token，暂无有效订阅额度。"),
                    level: None,
                });
            }
        }
        items
    }

    pub fn alert_polled_at(&self) -> Option<Instant> {
        self.alert_polled_at
    }

    pub fn is_loading(&self) -> bool {
        self.polling
    }

    pub fn poll_if_due(&mut self, host_hwnd: HWND, force: bool) {
        if self.polling || (!force && self.next_poll.is_some_and(|t| Instant::now() < t)) {
            return;
        }
        self.polling = true;
        let pending = Arc::clone(&self.pending);
        let raw_hwnd = host_hwnd.0 as isize;
        std::thread::spawn(move || {
            let started_at = Instant::now();
            let snapshot = magpie::read();
            *pending.lock().unwrap_or_else(|e| e.into_inner()) = Some((started_at, snapshot));
            unsafe {
                let _ = PostMessageW(HWND(raw_hwnd as *mut c_void), WM_AI_DONE, WPARAM(0), LPARAM(0));
            }
        });
    }

    pub fn on_poll_done(&mut self) {
        self.polling = false;
        if let Some((at, snapshot)) = self.pending.lock().unwrap_or_else(|e| e.into_inner()).take() {
            self.services = snapshot.services;
            self.warnings = snapshot.warnings;
            self.connected = snapshot.connected;
            self.today = snapshot.today;
            self.week = snapshot.week;
            self.alert_polled_at = Some(at);
            self.next_poll = Some(Instant::now() + POLL_INTERVAL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_refresh_clears_old_usage_and_does_not_switch_periods() {
        let mut ai = AiModule::new();
        let mut prefs = Prefs::default();
        let day = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        ai.today = Some(GatewayUsage { requested_day: Some(day), input: Some(5), output: Some(2), ..Default::default() });
        assert_eq!(ai.indicators_on(&prefs, day)[0].reading, "7");
        assert!(ai.indicators_on(&prefs, day.succ_opt().unwrap()).is_empty());
        prefs.token_fallback = 1;
        assert!(ai.indicators_on(&prefs, day).is_empty());
        *ai.pending.lock().unwrap() = Some((Instant::now(), Snapshot::default()));
        ai.on_poll_done();
        assert!(ai.today.is_none() && !ai.connected);
        assert!(ai.indicators(&Prefs::default()).is_empty());
    }

    #[test]
    fn builds_short_labels_and_respects_show_used_quota() {
        let svc = Service {
            name: "Codex".into(),
            limits: vec![
                Quota {
                    used_percent: Some(30.0),
                    window_minutes: 300,
                    resets_at: now_unix() + 3600,
                    ..Default::default()
                },
                Quota {
                    used_percent: Some(60.0),
                    window_minutes: 10080,
                    resets_at: now_unix() + 86400,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut prefs = Prefs::default();
        let inds = indicators_for_service(&svc, &prefs);
        assert_eq!(inds.len(), 2);
        assert_eq!(inds[0].label, "CX 5h");
        assert_eq!(inds[0].reading, "70%");
        assert_eq!(inds[1].label, "CX 7d");
        assert_eq!(inds[1].reading, "40%");

        prefs.show_used_quota = true;
        let used_inds = indicators_for_service(&svc, &prefs);
        assert_eq!(used_inds[0].reading, "30%");
    }
}
