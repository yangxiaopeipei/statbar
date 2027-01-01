pub mod magpie;
pub mod model;

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDate, TimeZone};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::config::Prefs;
use crate::theme::{BLUE, CORAL, GOLD, MINT, PURPLE};
use magpie::{GatewayUsage, MagpiePeriod, Snapshot, UsageRequest, UsageScope};
use model::{now_unix, Quota, Service};

pub const WM_AI_DONE: u32 = WM_APP + 14;
pub const TOKEN_FALLBACK_KEY: &str = "ai:MAGPIE:tokens";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AiActivityMetric {
    #[default]
    Tokens,
    Cost,
    Calls,
    Speed,
}

impl AiActivityMetric {
    pub const ALL: [Self; 4] = [Self::Tokens, Self::Cost, Self::Calls, Self::Speed];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tokens => "Token",
            Self::Cost => "费用",
            Self::Calls => "请求",
            Self::Speed => "速度",
        }
    }
}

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
    let mut labels = HashMap::<String, usize>::new();
    let now = now_unix();
    service
        .limits
        .iter()
        .filter(|q| q.valid(now))
        .map(|quota| {
            let minutes = quota.window_minutes;
            let ordinal = seen.entry(minutes).or_default();
            *ordinal += 1;
            // The taskbar and alerts route by duration. Named model pools can share that
            // duration without sharing a label, so only number actual display duplicates.
            let mut name = quota.window_name();
            let occurrence = labels.entry(name.to_ascii_lowercase()).or_default();
            *occurrence += 1;
            if *occurrence > 1 {
                name.push_str(&format!(" #{occurrence}"));
            }
            QuotaWindow {
                quota,
                key: format!("{route}:{minutes}:{ordinal}"),
                name,
                ordinal: *ordinal,
            }
        })
        .collect()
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

pub fn format_usd(amount: f64) -> String {
    if !amount.is_finite() || amount < 0.0 {
        return "—".into();
    }
    let raw = format!("{amount:.4}");
    let trimmed = raw
        .trim_end_matches('0')
        .trim_end_matches('.');
    if let Some((_, frac)) = trimmed.split_once('.') {
        if frac.len() < 2 {
            return format!("US${amount:.2}");
        }
        format!("US${trimmed}")
    } else {
        format!("US${amount:.2}")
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

pub fn format_local_date_smart(ts: i64) -> String {
    let now_year = Local::now().year();
    Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|dt| {
            if dt.year() == now_year {
                dt.format("%m/%d %H:%M").to_string()
            } else {
                dt.format("%Y/%m/%d %H:%M").to_string()
            }
        })
        .unwrap_or_default()
}

pub fn format_reset(q: &Quota) -> String {
    if q.no_expiry {
        "未提供重置时间".into()
    } else {
        format!("{} 重置", format_local_date(q.resets_at))
    }
}

pub fn format_remaining_time(q: &Quota) -> String {
    if q.no_expiry {
        return String::new();
    }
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
    let provider = s.provider_name();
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
    if s.account > 0 {
        short_name.push_str(&s.account.to_string());
    }
    let single = windows.len() == 1 && s.account == 0;
    for window in windows {
        let q = window.quota;
        let minutes = q.window_minutes;
        let idx = window.ordinal;
        let used = q.used_percent.unwrap_or(0.0);
        let display_used = q.display_used_percent().unwrap_or(used);
        let left = (100.0 - used).clamp(0.0, 100.0);
        let display_text = if prefs.show_used_quota { display_used } else { left };
        let level = if prefs.show_used_quota { used } else { left };
        let cell_label = if single {
            label.to_string()
        } else {
            format!(
                "{short_name} {}{}",
                short_window(minutes),
                if idx > 1 {
                    format!("·{idx}")
                } else {
                    String::new()
                }
            )
        };
        let accent = if minutes >= 10080 {
            if color == CORAL {
                GOLD
            } else {
                BLUE
            }
        } else {
            color
        };
        out.push(AiIndicator {
            key: window.key,
            name: format!("{} · {}", s.name, window.name),
            label: cell_label,
            reading: format_1dec(display_text, "%"),
            accent,
            hint: format!(
                "已用 {}  ·  剩余 {}\n{}  ·  Magpie",
                format_1dec(display_used, "%"),
                format_1dec(left, "%"),
                format_reset(q)
            ),
            level: Some(level),
        });
    }
    out
}

const POLL_INTERVAL: Duration = Duration::from_secs(30);

enum PollResult {
    Full(Instant, Snapshot),
    Detail(UsageRequest, Result<GatewayUsage, String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subscription {
    Account(String),
    All,
}

struct CachedUsage {
    fetched: Instant,
    result: Result<GatewayUsage, String>,
}

#[derive(Default)]
pub struct AiModule {
    pub services: Vec<Service>,
    pub warnings: Vec<String>,
    pub connected: bool,
    pub today: Option<GatewayUsage>,
    pub week: Option<GatewayUsage>,
    pub month: Option<GatewayUsage>,
    pub all: Option<GatewayUsage>,
    pub active_subscription: Option<Subscription>,
    pub active_period: Option<MagpiePeriod>,
    pub active_metric: AiActivityMetric,
    // Global usage continues to drive the taskbar and daily alerts independently of this cache.
    detail_usage: HashMap<UsageRequest, CachedUsage>,
    polling: bool,
    next_poll: Option<Instant>,
    last_full_poll: Option<Instant>,
    pending: Arc<Mutex<Option<PollResult>>>,
}

impl AiModule {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn today(&self) -> Option<&GatewayUsage> {
        self.today_on(Local::now().date_naive())
    }

    pub fn today_on(&self, day: NaiveDate) -> Option<&GatewayUsage> {
        self.today
            .as_ref()
            .filter(|report| report.requested_day == Some(day))
    }

    pub fn resolved_period(&self) -> MagpiePeriod {
        if let Some(period) = self.active_period {
            return period;
        }
        if self.today().is_some() {
            MagpiePeriod::Today
        } else if self.week.is_some() {
            MagpiePeriod::Week
        } else {
            MagpiePeriod::Today
        }
    }

    fn global_usage(&self, period: MagpiePeriod) -> Option<&GatewayUsage> {
        match period {
            MagpiePeriod::Today => self.today(),
            MagpiePeriod::Week => self.week.as_ref(),
            MagpiePeriod::Month => self.month.as_ref(),
            MagpiePeriod::All => self.all.as_ref(),
        }
    }

    pub fn gateway_reachable(&self) -> bool {
        self.connected
            || self.today.is_some()
            || self.week.is_some()
            || self.month.is_some()
            || self.all.is_some()
    }

    pub fn subscriptions(&self) -> impl Iterator<Item = &Service> {
        let now = now_unix();
        self.services.iter().filter(move |s| s.available(now) && !s.provider_name().is_empty())
    }

    fn routed_subscription(&self, section: &str) -> Option<&Service> {
        let route = section.rsplitn(3, ':').nth(2)?;
        self.subscriptions().find(|s| s.route() == route)
    }

    pub fn selected_service(&self, section: &str) -> Option<&Service> {
        match &self.active_subscription {
            Some(Subscription::All) => return None,
            Some(Subscription::Account(id)) => {
                if let Some(service) = self.subscriptions().find(|s| s.selection_id() == *id) {
                    return Some(service);
                }
            }
            None => {}
        }
        self.routed_subscription(section).or_else(|| self.subscriptions().next())
    }

    pub fn sync_subscription_for_section(&mut self, section: &str) {
        if let Some(service) = self.routed_subscription(section) {
            self.active_subscription = Some(Subscription::Account(service.selection_id()));
        }
    }

    pub fn select_global_usage(&mut self, period: MagpiePeriod) {
        self.active_subscription = Some(Subscription::All);
        self.active_period = Some(period);
    }

    pub fn usage_request(&self, section: &str) -> UsageRequest {
        UsageRequest {
            period: self.resolved_period(),
            scope: self.selected_service(section).map_or(UsageScope::All, UsageScope::for_service),
        }
    }

    fn cached(&self, request: &UsageRequest) -> Option<&CachedUsage> {
        self.detail_usage.get(request).filter(|entry| {
            request.period != MagpiePeriod::Today || entry.result.as_ref().ok().is_none_or(|r| {
                r.requested_day == Some(Local::now().date_naive())
            })
        })
    }

    pub fn usage_for(&self, request: &UsageRequest) -> Option<&GatewayUsage> {
        if request.scope == UsageScope::All {
            if let Some(report) = self.global_usage(request.period) {
                return Some(report);
            }
        }
        self.cached(request)?.result.as_ref().ok()
    }

    pub fn detail_error(&self, request: &UsageRequest) -> Option<&str> {
        self.cached(request)?.result.as_ref().err().map(String::as_str)
    }

    pub fn detail_loading(&self, request: &UsageRequest) -> bool {
        self.polling && self.usage_for(request).is_none()
    }

    // Re-evaluate the visible selection after each completion. Rapid switches coalesce to
    // the last request, without appending a queue or attributing a late response to a new account.
    fn missing_request(&self, section: &str) -> Option<UsageRequest> {
        if self.polling || !section.starts_with("ai:") {
            return None;
        }
        let request = self.usage_request(section);
        if request.scope == UsageScope::All &&
            (!self.gateway_reachable() || self.global_usage(request.period).is_some()) {
            return None;
        }
        let fresh = self.cached(&request).is_some_and(|entry|
            self.last_full_poll.is_none_or(|last| entry.fetched >= last));
        (!fresh).then_some(request)
    }

    pub fn request_detail(&mut self, section: &str, host_hwnd: HWND) {
        if section.starts_with("ai:") && self.active_subscription.is_none() {
            self.active_subscription = self.selected_service(section)
                .map(|service| Subscription::Account(service.selection_id()));
        }
        let Some(request) = self.missing_request(section) else { return };
        self.polling = true;
        let pending = Arc::clone(&self.pending);
        let raw_hwnd = host_hwnd.0 as isize;
        std::thread::spawn(move || {
            let res = magpie::read_period(&request);
            *pending.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(PollResult::Detail(request, res));
            unsafe {
                let _ = PostMessageW(
                    HWND(raw_hwnd as *mut c_void),
                    WM_AI_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    pub fn indicators(&self, prefs: &Prefs) -> Vec<AiIndicator> {
        self.indicators_on(prefs, Local::now().date_naive())
    }

    fn indicators_on(&self, prefs: &Prefs, day: NaiveDate) -> Vec<AiIndicator> {
        let mut ordered: Vec<_> = self.services.iter().collect();
        if let Some(ref pin) = prefs.ai_pin {
            ordered.sort_by_key(|s| !s.name.eq_ignore_ascii_case(pin));
        }
        let mut items: Vec<_> = ordered
            .into_iter()
            .flat_map(|s| indicators_for_service(s, prefs))
            .collect();
        if items.is_empty() && prefs.token_fallback != 2 {
            let (report, period) = if prefs.token_fallback == 1 {
                (self.week.as_ref(), "近 7 天")
            } else {
                (self.today_on(day), "今日")
            };
            if let Some(report) = report {
                let tokens = report.tokens().or_else(|| report.is_empty().then_some(0));
                items.push(AiIndicator {
                    key: TOKEN_FALLBACK_KEY.into(),
                    name: format!("Magpie · {period} Token"),
                    label: "AI".into(),
                    reading: tokens.map(format_count).unwrap_or_else(|| "—".into()),
                    accent: PURPLE,
                    hint: if tokens.is_some() {
                        format!("Magpie {period} Token 用量，当前暂无可用订阅额度。")
                    } else {
                        format!("Magpie 未提供{period} Token 用量。")
                    },
                    level: None,
                });
            }
        }
        items
    }

    pub fn alert_polled_at(&self) -> Option<Instant> {
        self.last_full_poll
    }

    pub fn is_loading(&self) -> bool {
        self.polling
    }

    pub fn poll_if_due(&mut self, host_hwnd: HWND, force: bool) {
        if self.polling || (!force && self.next_poll.is_some_and(|t| Instant::now() < t)) {
            return;
        }
        self.polling = true;
        let periods = [MagpiePeriod::Today, MagpiePeriod::Week];
        let pending = Arc::clone(&self.pending);
        let raw_hwnd = host_hwnd.0 as isize;
        std::thread::spawn(move || {
            let started_at = Instant::now();
            let snapshot = magpie::read_periods(&periods);
            *pending.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(PollResult::Full(started_at, snapshot));
            unsafe {
                let _ = PostMessageW(
                    HWND(raw_hwnd as *mut c_void),
                    WM_AI_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    pub fn on_poll_done(&mut self) {
        self.polling = false;
        let result = self.pending.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(result) = result {
            match result {
                PollResult::Full(at, snapshot) => {
                    self.services = snapshot.services;
                    self.warnings = snapshot.warnings;
                    self.connected = snapshot.connected;
                    self.today = snapshot.today;
                    self.week = snapshot.week;
                    self.month = snapshot.month;
                    self.all = snapshot.all;
                    // Keep the preceding sample visible during refresh, for its exact scope only.
                    let previous = self.last_full_poll;
                    self.detail_usage.retain(|_, entry| previous.is_some_and(|last| entry.fetched >= last));
                    self.last_full_poll = Some(at);
                    self.next_poll = Some(Instant::now() + POLL_INTERVAL);
                }
                PollResult::Detail(request, result) => {
                    self.detail_usage.insert(request, CachedUsage { fetched: Instant::now(), result });
                }
            }
        }
    }

    #[cfg(test)]
    pub fn set_preview_report(&mut self, section: &str, report: GatewayUsage) {
        let request = self.usage_request(section);
        self.detail_usage.insert(request, CachedUsage { fetched: Instant::now(), result: Ok(report) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_quota_pools_keep_their_routes_but_only_number_repeated_labels() {
        let service = Service {
            name: "Cursor".into(),
            limits: ["Cursor Models", "Other Models", "Total", "Other Models"]
                .map(|name| Quota {
                    label: Some(name.into()), no_expiry: true, used_percent: Some(20.0),
                    ..Default::default()
                }).to_vec(),
            ..Default::default()
        };
        let windows = quota_windows(&service);
        assert_eq!(windows.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(),
            ["Cursor Models", "Other Models", "Total", "Other Models #2"]);
        assert_eq!(windows[1].key, "ai:CURSOR:0:2");
        assert_eq!(windows[3].key, "ai:CURSOR:0:4");
    }

    fn two_accounts() -> AiModule {
        let mut ai = AiModule::new();
        ai.services = magpie::parse_quotas(r#"{"data":[
            {"provider":"codex","user":"first@example.com","windows":[{"name":"5h","remaining":63}]},
            {"provider":"codex","user":"second@example.com","windows":[{"name":"5h","remaining":14}]}
        ]}"#, &mut Vec::new()).unwrap();
        ai.today = Some(GatewayUsage {
            requested_day: Some(Local::now().date_naive()),
            input: Some(100), output: Some(50), ..Default::default()
        });
        ai.connected = true;
        ai
    }

    #[test]
    fn quota_route_selects_one_account_and_late_replies_keep_their_own_scope() {
        let mut ai = two_accounts();
        let first = quota_windows(&ai.services[0])[0].key.clone();
        let second = quota_windows(&ai.services[1])[0].key.clone();
        ai.sync_subscription_for_section(&first);
        let request = ai.missing_request(&first).unwrap();
        assert!(ai.usage_for(&request).is_none());
        ai.polling = true;
        ai.sync_subscription_for_section(&second);
        ai.active_period = Some(MagpiePeriod::Week);
        ai.active_period = Some(MagpiePeriod::Month);
        assert!(ai.missing_request(&second).is_none());
        let mut result = ai.today.clone().unwrap();
        result.input = Some(2);
        *ai.pending.lock().unwrap() = Some(PollResult::Detail(request.clone(), Ok(result)));
        ai.on_poll_done();
        let latest = ai.missing_request(&second).unwrap();
        assert_eq!(latest.period, MagpiePeriod::Month);
        assert!(latest.scope != request.scope);
        assert!(ai.usage_for(&latest).is_none());
        assert_eq!(ai.usage_for(&request).unwrap().tokens(), Some(52));
        assert_eq!(ai.today().unwrap().tokens(), Some(150));
        assert!(ai.missing_request("system:GPU").is_none());
        ai.active_period = None;
        assert!(ai.usage_for(&ai.usage_request(&second)).is_none());
        ai.select_global_usage(MagpiePeriod::Today);
        assert_eq!(ai.usage_for(&ai.usage_request(&second)).unwrap().tokens(), Some(150));
        ai.sync_subscription_for_section(&first);
        assert!(ai.missing_request(&first).is_none());
        assert_eq!(ai.usage_for(&ai.usage_request(&first)).unwrap().tokens(), Some(52));
    }

    #[test]
    fn scoped_errors_are_isolated_retry_after_refresh_and_yesterday_is_not_today() {
        let mut ai = two_accounts();
        let key = "ai:@overview";
        let request = ai.usage_request(key);
        let mut yesterday = ai.today.clone().unwrap();
        yesterday.requested_day = Local::now().date_naive().pred_opt();
        ai.set_preview_report(key, yesterday);
        assert!(ai.usage_for(&request).is_none());
        assert!(ai.missing_request(key).is_some());
        *ai.pending.lock().unwrap() = Some(PollResult::Detail(request.clone(), Err("不可用".into())));
        ai.on_poll_done();
        assert_eq!(ai.detail_error(&request), Some("不可用"));
        assert!(ai.missing_request(key).is_none());
        assert!(ai.usage_for(&request).is_none());
        ai.active_subscription = Some(Subscription::Account(ai.services[1].selection_id()));
        assert!(ai.detail_error(&ai.usage_request(key)).is_none());
        ai.active_subscription = None;
        let snapshot = Snapshot {
            services: ai.services.clone(), connected: true, today: ai.today.clone(), ..Default::default()
        };
        *ai.pending.lock().unwrap() = Some(PollResult::Full(Instant::now(), snapshot));
        ai.on_poll_done();
        assert!(ai.missing_request(key).is_some());
    }

    #[test]
    fn token_fallback_distinguishes_no_calls_from_unreported_tokens() {
        let mut ai = AiModule::new();
        let mut prefs = Prefs::default();
        let day = Local::now().date_naive();
        let empty = GatewayUsage { requested_day: Some(day), calls: Some(0), ..Default::default() };
        ai.today = Some(empty.clone());
        ai.week = Some(empty);
        for period in [0, 1] {
            prefs.token_fallback = period;
            let items = ai.indicators_on(&prefs, day);
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].key, TOKEN_FALLBACK_KEY);
            assert_eq!(items[0].reading, "0");
        }
        ai.week.as_mut().unwrap().calls = Some(1);
        assert_eq!(ai.indicators_on(&prefs, day)[0].reading, "—");
        prefs.token_fallback = 2;
        assert!(ai.indicators_on(&prefs, day).is_empty());
    }

    #[test]
    fn failed_refresh_clears_old_usage_and_does_not_switch_periods() {
        let mut ai = AiModule::new();
        let mut prefs = Prefs::default();
        let day = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        ai.today = Some(GatewayUsage {
            requested_day: Some(day),
            input: Some(5),
            output: Some(2),
            ..Default::default()
        });
        assert_eq!(ai.indicators_on(&prefs, day)[0].reading, "7");
        assert!(ai.indicators_on(&prefs, day.succ_opt().unwrap()).is_empty());
        prefs.token_fallback = 1;
        assert!(ai.indicators_on(&prefs, day).is_empty());
        *ai.pending.lock().unwrap() = Some(PollResult::Full(Instant::now(), Snapshot::default()));
        ai.on_poll_done();
        assert!(ai.today.is_none() && !ai.connected);
        assert!(ai.indicators(&Prefs::default()).is_empty());
    }

    #[test]
    fn builds_short_labels_and_respects_show_used_quota_including_over_100() {
        let svc = Service {
            provider: "Codex".into(),
            name: "Codex".into(),
            limits: vec![
                Quota {
                    used_percent: Some(30.0),
                    window_minutes: 300,
                    resets_at: now_unix() + 3600,
                    ..Default::default()
                },
                Quota {
                    used_percent: Some(100.0),
                    used_over_100: Some(125.0),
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
        assert_eq!(inds[1].reading, "0%");

        prefs.show_used_quota = true;
        let used_inds = indicators_for_service(&svc, &prefs);
        assert_eq!(used_inds[0].reading, "30%");
        assert_eq!(used_inds[1].reading, "125%");
        assert_eq!(used_inds[1].level, Some(100.0));
    }

    #[test]
    fn formats_usd_cleanly() {
        assert_eq!(format_usd(0.0), "US$0.00");
        assert_eq!(format_usd(1.2), "US$1.20");
        assert_eq!(format_usd(0.1234), "US$0.1234");
        assert_eq!(format_usd(6.43), "US$6.43");
        assert_eq!(format_usd(f64::NAN), "—");
    }
}
