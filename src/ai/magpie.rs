use std::collections::BTreeMap;

use chrono::{DateTime, Local, NaiveDate};
use serde::Deserialize;

use super::model::{now_unix, Quota, Service};
use crate::crypto::sha256_hex_prefix8;
use crate::http::{get_text, percent_encode, DEFAULT_MAX_BYTES};

const QUOTAS_ENDPOINT: &str = "http://127.0.0.1:3425/v1/magpie/quotas";
const USAGE_ENDPOINT: &str = "http://127.0.0.1:3425/v1/magpie/usage";
const MAX_VALID_TIMESTAMP: i64 = 253_402_300_799;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MagpiePeriod {
    #[default]
    Today,
    Week,
    Month,
    All,
}

impl MagpiePeriod {
    pub const ALL: [Self; 4] = [Self::Today, Self::Week, Self::Month, Self::All];

    pub fn query(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::Week => "7d",
            Self::Month => "30d",
            Self::All => "all",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "今天",
            Self::Week => "7 天",
            Self::Month => "30 天",
            Self::All => "累计",
        }
    }

    fn warning_label(self) -> &'static str {
        match self {
            Self::Today => "今日",
            Self::Week => "近 7 天",
            Self::Month => "近 30 天",
            Self::All => "累计",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum UsageScope {
    All,
    Subscription { provider: String, account: Option<String> },
}

impl UsageScope {
    pub fn for_service(service: &Service) -> Self {
        let provider = if service.usage_provider.is_empty() {
            service.provider_name().to_ascii_lowercase()
        } else {
            service.usage_provider.clone()
        };
        Self::Subscription { provider, account: service.user.clone() }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct UsageRequest {
    pub scope: UsageScope,
    pub period: MagpiePeriod,
}

impl UsageRequest {
    fn url(&self) -> String {
        let mut url = format!("{USAGE_ENDPOINT}?period={}", self.period.query());
        if let UsageScope::Subscription { provider, account } = &self.scope {
            url.push_str("&provider=");
            url.push_str(&percent_encode(provider));
            if let Some(user) = account {
                url.push_str("&account=");
                url.push_str(&percent_encode(user));
            }
        }
        url
    }
}

#[derive(Debug, Deserialize)]
struct QuotaResponse {
    data: Option<Vec<Option<Account>>>,
}

#[derive(Debug, Deserialize)]
struct ResetCredit {
    until: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Resets {
    count: Option<i32>,
    until: Option<String>,
    each: Option<Vec<Option<ResetCredit>>>,
}

#[derive(Debug, Deserialize)]
struct Account {
    provider: Option<String>,
    name: Option<String>,
    alias: Option<String>,
    plan: Option<String>,
    user: Option<String>,
    until: Option<String>,
    #[serde(rename = "readAt")]
    read_at: Option<String>,
    balance: Option<String>,
    windows: Option<Vec<Option<Window>>>,
    resets: Option<Resets>,
    error: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct Window {
    name: Option<String>,
    #[serde(rename = "resetsAt")]
    resets_at: Option<String>,
    used: Option<f64>,
    remaining: Option<f64>,
    unlimited: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UsagePoint {
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub time: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub calls: Option<i64>,
    pub cost: Option<f64>,
    pub decode_ms: Option<f64>,
    pub decode_out: Option<i64>,
    pub decode_n: Option<i64>,
}

fn token_total(input: Option<i64>, output: Option<i64>) -> Option<i64> {
    input.filter(|&n| n >= 0)?.checked_add(output.filter(|&n| n >= 0)?)
}

impl UsagePoint {
    pub fn tokens(&self) -> Option<i64> {
        token_total(self.input, self.output)
    }

    pub fn valid_cost(&self) -> Option<f64> {
        self.cost.filter(|c| c.is_finite() && *c >= 0.0)
    }

    pub fn valid_calls(&self) -> Option<i64> {
        self.calls.filter(|&c| c >= 0)
    }

    /// Uses measured decode output and duration only, matching XStats's tokensPerSecond semantics.
    pub fn speed(&self) -> Option<f64> {
        let ms = self.decode_ms.filter(|&n| n.is_finite() && n > 0.0)?;
        let out = self.decode_out.filter(|&n| n >= 0)?;
        if self.decode_n.is_none_or(|n| n <= 0) {
            return None;
        }
        let tok_s = out as f64 * 1000.0 / ms;
        tok_s.is_finite().then_some(tok_s)
    }

    pub fn model_label(&self) -> String {
        let model = self.model.as_deref().unwrap_or("").trim();
        match self.provider.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(provider) if !model.is_empty() => format!("{} · {model}", provider_display(provider)),
            _ => model.to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct GatewayUsage {
    #[serde(skip)]
    pub(crate) requested_day: Option<NaiveDate>,
    pub period: Option<String>,
    pub bucket: Option<String>,
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub cache_read: Option<i64>,
    pub cache_write: Option<i64>,
    pub calls: Option<i64>,
    pub cost: Option<f64>,
    pub unpriced: Option<i64>,
    pub decode_ms: Option<f64>,
    pub decode_out: Option<i64>,
    pub decode_n: Option<i64>,
    #[serde(default)]
    pub series: Vec<UsagePoint>,
    #[serde(default)]
    pub models: Vec<UsagePoint>,
}

impl GatewayUsage {
    pub fn is_empty(&self) -> bool {
        self.calls == Some(0)
            && self.input.unwrap_or(0) == 0 && self.output.unwrap_or(0) == 0
            && self.cache_read.unwrap_or(0) == 0 && self.cache_write.unwrap_or(0) == 0
            && self.cost.unwrap_or(0.0) == 0.0 && self.models.is_empty()
            && self.series.iter().all(|p| p.calls.unwrap_or(0) == 0 && p.input.unwrap_or(0) == 0
                && p.output.unwrap_or(0) == 0 && p.cost.unwrap_or(0.0) == 0.0)
    }

    pub fn tokens(&self) -> Option<i64> {
        token_total(self.input, self.output)
    }

    pub fn bucket_kind(&self) -> &str {
        match self.bucket.as_deref() {
            Some("hour") => "hour",
            Some("week") => "week",
            _ => "day",
        }
    }

    pub fn speed(&self) -> Option<f64> {
        if let (Some(ms), Some(out)) = (
            self.decode_ms.filter(|&n| n.is_finite() && n > 0.0),
            self.decode_out.filter(|&n| n >= 0),
        ) {
            if self.decode_n.map_or(true, |n| n > 0) {
                let tok_s = out as f64 * 1000.0 / ms;
                if tok_s.is_finite() {
                    return Some(tok_s);
                }
            }
        }
        let mut total_ms = 0.0f64;
        let mut total_out = 0i64;
        let mut total_n = 0i64;
        for pt in &self.series {
            if let (Some(ms), Some(out), Some(n)) = (
                pt.decode_ms.filter(|&n| n.is_finite() && n > 0.0),
                pt.decode_out.filter(|&n| n >= 0),
                pt.decode_n.filter(|&n| n > 0),
            ) {
                total_ms += ms;
                total_out = total_out.saturating_add(out);
                total_n = total_n.saturating_add(n);
            }
        }
        if total_n > 0 && total_ms > 0.0 {
            let tok_s = total_out as f64 * 1000.0 / total_ms;
            tok_s.is_finite().then_some(tok_s)
        } else {
            None
        }
    }

    pub fn sorted_series(&self) -> Vec<&UsagePoint> {
        let mut indexed: Vec<(usize, Option<i64>, &UsagePoint)> = self
            .series
            .iter()
            .enumerate()
            .map(|(i, pt)| {
                let ts = pt
                    .time
                    .as_deref()
                    .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
                    .map(|dt| dt.timestamp_millis());
                (i, ts, pt)
            })
            .collect();
        if indexed.iter().any(|(_, ts, _)| ts.is_some()) {
            indexed.sort_by(|a, b| match (a.1, b.1) {
                (Some(ta), Some(tb)) => ta.cmp(&tb).then(a.0.cmp(&b.0)),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => a.0.cmp(&b.0),
            });
        }
        indexed.into_iter().map(|(_, _, pt)| pt).collect()
    }

    pub fn priced_cost(&self) -> Option<f64> {
        let c = self.cost?;
        let all_unpriced = self.unpriced.unwrap_or(0) > 0 && self.unpriced == self.calls;
        if c.is_finite() && c >= 0.0 && !all_unpriced {
            Some(c)
        } else {
            None
        }
    }
}

#[derive(Default)]
pub struct Snapshot {
    pub services: Vec<Service>,
    pub warnings: Vec<String>,
    pub connected: bool,
    pub today: Option<GatewayUsage>,
    pub week: Option<GatewayUsage>,
    pub month: Option<GatewayUsage>,
    pub all: Option<GatewayUsage>,
}

impl Snapshot {
    fn set_usage(&mut self, period: MagpiePeriod, usage: Option<GatewayUsage>) {
        match period {
            MagpiePeriod::Today => self.today = usage,
            MagpiePeriod::Week => self.week = usage,
            MagpiePeriod::Month => self.month = usage,
            MagpiePeriod::All => self.all = usage,
        }
    }

    fn has_any_usage(&self) -> bool {
        self.today.is_some() || self.week.is_some() || self.month.is_some() || self.all.is_some()
    }
}

pub fn read_periods(periods: &[MagpiePeriod]) -> Snapshot {
    read_periods_with(
        periods,
        |url| get_text(url, 2500, DEFAULT_MAX_BYTES).map_err(|e| e.0),
        || Local::now().date_naive(),
    )
}

pub fn read_period(request: &UsageRequest) -> Result<GatewayUsage, String> {
    read_period_with(
        request,
        |url| get_text(url, 2500, DEFAULT_MAX_BYTES).map_err(|_| "用量读取失败，请刷新重试".to_owned()),
        || Local::now().date_naive(),
    )
}

#[cfg(test)]
pub(crate) fn read_with(
    get: impl FnMut(&str) -> Result<String, String>,
    local_day: impl FnOnce() -> NaiveDate,
) -> Snapshot {
    read_periods_with(&[MagpiePeriod::Today, MagpiePeriod::Week], get, local_day)
}

pub(crate) fn read_period_with(
    request: &UsageRequest,
    mut get: impl FnMut(&str) -> Result<String, String>,
    local_day: impl FnOnce() -> NaiveDate,
) -> Result<GatewayUsage, String> {
    let day = (request.period == MagpiePeriod::Today).then(local_day);
    let raw = get(&request.url())?;
    let mut report = parse_gateway_usage(&raw, request.period.query())?;
    if let UsageScope::Subscription { provider, account } = &request.scope {
        validate_scope(&raw, &report, provider, account.as_deref())?;
    }
    report.requested_day = day;
    Ok(report)
}

pub(crate) fn read_periods_with(
    periods: &[MagpiePeriod],
    mut get: impl FnMut(&str) -> Result<String, String>,
    local_day: impl FnOnce() -> NaiveDate,
) -> Snapshot {
    let mut result = Snapshot::default();
    let quotas = get(QUOTAS_ENDPOINT).and_then(|raw| parse_quotas(&raw, &mut result.warnings));
    if let Ok(services) = quotas {
        result.services = services;
        result.connected = true;
    }

    let mut ordered = Vec::new();
    for &p in periods {
        if !ordered.contains(&p) {
            ordered.push(p);
        }
    }
    if ordered.is_empty() {
        ordered.push(MagpiePeriod::Today);
    }

    let mut local_day = Some(local_day);
    let mut failed_periods = Vec::new();
    for period in ordered {
        let day = if period == MagpiePeriod::Today {
            local_day.take().map(|f| f())
        } else {
            None
        };
        let url = UsageRequest { scope: UsageScope::All, period }.url();
        match get(&url).and_then(|raw| parse_gateway_usage(&raw, period.query())) {
            Ok(mut report) => {
                report.requested_day = day;
                result.set_usage(period, Some(report));
            }
            Err(_) => {
                failed_periods.push(period);
            }
        }
    }

    if !result.connected && !result.has_any_usage() {
        result
            .warnings
            .push("无法连接 Magpie · 请先启动本机 Magpie，再点刷新。".into());
    } else {
        if !result.connected {
            result
                .warnings
                .push("Magpie 额度 · 额度读取失败，用量仍可查看。".into());
        }
        if !failed_periods.is_empty() {
            let missing = failed_periods
                .iter()
                .map(|p| p.warning_label())
                .collect::<Vec<_>>()
                .join("和");
            result
                .warnings
                .push(format!("Magpie 用量 · {missing}用量读取失败，请稍后刷新。"));
        }
    }
    result
}

// Some gateway versions may ignore a filter. Check the returned attribution before
// displaying totals or time buckets, which cannot be separated by filtering the model list.
fn validate_scope(
    raw: &str,
    report: &GatewayUsage,
    provider: &str,
    account: Option<&str>,
) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Identity {
        provider: String,
        account: Option<String>,
        input: Option<i64>,
        output: Option<i64>,
        calls: Option<i64>,
    }
    #[derive(Deserialize)]
    struct Attribution {
        #[serde(default)]
        providers: Vec<Identity>,
        #[serde(default)]
        accounts: Vec<Identity>,
    }
    let mismatch = "无法核对当前订阅用量，请刷新重试";
    let data: Attribution = serde_json::from_str(raw).map_err(|_| mismatch.to_owned())?;
    let same_provider = |p: &str| p.eq_ignore_ascii_case(provider);
    if data.providers.iter().chain(&data.accounts).any(|p| !same_provider(&p.provider))
        || report.models.iter().any(|m| m.provider.as_deref().is_some_and(|p| !same_provider(p)))
    {
        return Err(mismatch.into());
    }
    if report.is_empty() {
        return Ok(());
    }
    let totals = if let Some(user) = account {
        match data.accounts.as_slice() {
            [row] if row.account.as_deref() == Some(user) => row,
            _ => return Err(mismatch.into()),
        }
    } else {
        match data.providers.as_slice() {
            [row] => row,
            _ => return Err(mismatch.into()),
        }
    };
    if report.calls != totals.calls || report.input != totals.input || report.output != totals.output {
        return Err(mismatch.into());
    }
    Ok(())
}

fn parse_gateway_usage(raw: &str, expected: &str) -> Result<GatewayUsage, String> {
    let mut rep: GatewayUsage =
        serde_json::from_str(raw).map_err(|_| "用量数据格式无效".to_string())?;
    if rep.period.as_deref() != Some(expected)
        || rep.calls.is_some_and(|c| c < 0)
        || rep.cache_read.is_some_and(|c| c < 0)
        || rep.cache_write.is_some_and(|c| c < 0)
        || rep.unpriced.is_some_and(|c| c < 0)
        || rep.cost.is_some_and(|c| !c.is_finite() || c < 0.0)
        || (rep.calls.is_none() && rep.tokens().is_none())
    {
        return Err("用量数据无效".into());
    }
    rep.models.retain(|m| {
        m.model.as_deref().is_some_and(|s| !s.trim().is_empty()) && m.tokens().is_some()
    });
    rep.models.sort_by(|a, b| b.tokens().cmp(&a.tokens()));
    Ok(rep)
}

fn provider_display(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "codex" | "chatgpt" => "Codex".into(),
        "claude" | "claude-code" => "Claude Code".into(),
        "opencode-go" => "OpenCode Go".into(),
        "antigravity" | "agy-cli" | "agy" => "Antigravity".into(),
        "openrouter" => "OpenRouter".into(),
        "gemini" => "Gemini".into(),
        "copilot" => "Copilot".into(),
        "cursor" => "Cursor".into(),
        "kimi" | "kimi-code" => "Kimi".into(),
        "minimax" => "MiniMax".into(),
        "zai" | "zhipu" => "Z.AI".into(),
        _ => raw.trim().to_string(),
    }
}

pub fn parse_duration_minutes(label: &str) -> i32 {
    let name = label.trim().to_ascii_lowercase().replace('_', " ");
    match name.as_str() {
        "weekly" | "week" | "每周" | "seven day" => return 10080,
        "daily" | "day" | "每天" => return 1440,
        "monthly" | "month" | "每月" => return 43200,
        "five hour" => return 300,
        _ => {}
    }
    let mut digits = String::new();
    let mut rest_idx = 0usize;
    for (idx, ch) in name.char_indices() {
        if ch.is_ascii_digit() && digits.len() < 5 {
            digits.push(ch);
            rest_idx = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    let Ok(n) = digits.parse::<i32>() else {
        return 0;
    };
    let unit = name[rest_idx..].trim_start_matches([' ', '-']);
    let mult = if matches!(unit, "m" | "min" | "mins" | "minute" | "minutes" | "分钟") {
        1
    } else if matches!(unit, "h" | "hr" | "hrs" | "hour" | "hours" | "小时") {
        60
    } else if matches!(unit, "d" | "day" | "days" | "天") {
        1440
    } else if matches!(unit, "w" | "week" | "weeks" | "周") {
        10080
    } else {
        return 0;
    };
    n.saturating_mul(mult)
}

fn nonblank(value: Option<&str>) -> Option<&str> {
    value.filter(|s| !s.trim().is_empty())
}

fn clean_opt(value: Option<String>, max_chars: usize) -> Option<String> {
    let s = value?;
    let trimmed = s.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > max_chars
        || trimmed.chars().any(char::is_control)
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn account_keys(a: &Account) -> (String, String, bool) {
    let provider = a.provider.as_deref().unwrap_or("");
    let user = nonblank(a.user.as_deref());
    let name = nonblank(a.name.as_deref());
    // Keep the existing route hash; alert identity also distinguishes aliases for the same user.
    let route = sha256_hex_prefix8(&format!("{provider}\n{}", user.or(name).unwrap_or("")));
    let id = sha256_hex_prefix8(&format!("{route}\0{user:?}\0{name:?}"));
    (route, id, user.or(name).is_none())
}

fn parse_opt_time(s: Option<&str>) -> i64 {
    s.and_then(|raw| {
        DateTime::parse_from_rfc3339(raw)
            .ok()
            .map(|dt| dt.timestamp())
            .or_else(|| raw.parse().ok())
    })
    .filter(|&ts| ts > 0 && ts <= MAX_VALID_TIMESTAMP)
    .unwrap_or(0)
}

fn earliest_reset_until(resets: Option<&Resets>) -> i64 {
    let Some(resets) = resets else {
        return 0;
    };
    let mut each_times: Vec<i64> = resets
        .each
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .flatten()
        .map(|c| parse_opt_time(c.until.as_deref()))
        .filter(|&ts| ts > 0)
        .collect();
    each_times.sort_unstable();
    each_times
        .first()
        .copied()
        .unwrap_or_else(|| parse_opt_time(resets.until.as_deref()))
}

pub fn parse_quotas(raw: &str, _warnings: &mut Vec<String>) -> Result<Vec<Service>, String> {
    let resp: QuotaResponse =
        serde_json::from_str(raw).map_err(|_| "额度数据格式无效".to_string())?;
    let rows = resp.data.ok_or_else(|| "额度数据不完整".to_string())?;
    let now = now_unix();

    let mut groups: BTreeMap<String, (String, Vec<Account>)> = BTreeMap::new();
    for item in rows.into_iter().flatten() {
        let Some(ref prov) = item.provider else {
            continue;
        };
        let p = prov.trim();
        if p.is_empty() || p.chars().count() > 48 || p.chars().any(|c| c.is_control()) {
            continue;
        }
        let disp = provider_display(p);
        let key = disp.to_ascii_lowercase();
        groups
            .entry(key)
            .or_insert_with(|| (disp, Vec::new()))
            .1
            .push(item);
    }

    let mut result: Vec<Service> = Vec::new();
    for (_, (group_name, raw_accounts)) in groups {
        // Filter out error or value-less accounts silently before numbering valid accounts.
        let mut valid_accounts = Vec::new();
        for a in raw_accounts {
            let has_err = a.error.as_ref().is_some_and(|v| match v {
                serde_json::Value::Null => false,
                serde_json::Value::String(s) => !s.trim().is_empty(),
                _ => true,
            });
            if has_err {
                continue;
            }
            let read_at = parse_opt_time(a.read_at.as_deref());
            let mut limits = Vec::new();
            for w in a.windows.as_deref().unwrap_or(&[]).iter().flatten() {
                if w.unlimited == Some(true) {
                    continue;
                }
                let Some(rem) = w.remaining else {
                    continue;
                };
                let used = 100.0 - rem;
                if !used.is_finite() || !(0.0..=100.0).contains(&used) {
                    continue;
                }
                let used_over_100 = w
                    .used
                    .filter(|&u| u.is_finite() && u > 100.0 && u <= 1_000_000_000.0);
                let label = w.name.as_deref().unwrap_or("").trim().to_string();
                if label.chars().count() > 40 || label.chars().any(|c| c.is_control()) {
                    continue;
                }
                let no_expiry = w
                    .resets_at
                    .as_deref()
                    .map_or(true, |s| s.trim().is_empty());
                let q = Quota {
                    used_percent: Some(used),
                    used_over_100,
                    window_minutes: parse_duration_minutes(&label),
                    resets_at: parse_opt_time(w.resets_at.as_deref()),
                    label: Some(label),
                    observed: read_at,
                    no_expiry,
                };
                if q.valid(now) {
                    limits.push(q);
                }
            }
            let balance = clean_opt(a.balance.clone(), 40);
            if limits.is_empty() && balance.is_none() {
                continue;
            }
            limits.sort_by_key(|q| q.window_minutes);
            let keys = account_keys(&a);
            valid_accounts.push((keys, a, limits, balance));
        }

        valid_accounts.sort_by(|a, b| a.0.cmp(&b.0));
        let mut counts = BTreeMap::new();
        for ((_, id, _), _, _, _) in &valid_accounts {
            *counts.entry(id.clone()).or_insert(0) += 1;
        }
        let multi = valid_accounts.len() > 1;
        for (idx0, ((route_hash, id, unidentified), a, limits, balance)) in
            valid_accounts.into_iter().enumerate()
        {
            let ambiguous = unidentified || counts[&id] > 1;
            let index = idx0 + 1;
            let name = if multi {
                format!("{group_name} #{index}")
            } else {
                group_name.clone()
            };
            let reset_count = a
                .resets
                .as_ref()
                .and_then(|r| r.count)
                .filter(|&c| (0..=1_000_000).contains(&c));
            let reset_until = earliest_reset_until(a.resets.as_ref());
            let mut svc = Service {
                provider: group_name.clone(),
                usage_provider: a.provider.as_deref().unwrap_or_default().trim().to_owned(),
                name,
                alias: clean_opt(a.alias, 64),
                plan: clean_opt(a.plan, 80),
                balance,
                user: clean_opt(a.user, 128),
                until: parse_opt_time(a.until.as_deref()),
                alert_account_id: (!ambiguous).then(|| id.clone()),
                ambiguous_alert_group: ambiguous.then_some(id),
                reset_count,
                reset_until,
                limits,
                ..Default::default()
            };
            if multi {
                svc.account = index;
                let mut key_name = format!("{group_name}@{route_hash}");
                if result.iter().any(|s| s.key_name.as_deref() == Some(&key_name)) {
                    key_name.push_str(&format!("@{index}"));
                }
                svc.key_name = Some(key_name);
            }
            result.push(svc);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_poll_reads_only_magpie_and_silently_drops_error_or_empty_accounts() {
        let result = read_with(
            |url| match url {
                QUOTAS_ENDPOINT => Ok(r#"{"data":[
                    {"provider":"agy-cli","windows":[{"name":"Gemini","remaining":45}]},
                    {"provider":"openrouter","balance":"$-0.04"},
                    {"provider":"opencode-go","error":"private"},
                    {"provider":"cursor","windows":[{"name":"5h","unlimited":true}]}
                ]}"#
                .into()),
                "http://127.0.0.1:3425/v1/magpie/usage?period=today" => {
                    Ok(r#"{"period":"today","input":0,"output":0}"#.into())
                }
                "http://127.0.0.1:3425/v1/magpie/usage?period=7d" => {
                    Ok(r#"{"period":"today","calls":3}"#.into())
                }
                _ => panic!("unexpected endpoint: {url}"),
            },
            || Local::now().date_naive(),
        );
        assert!(result.connected);
        assert_eq!(result.services.len(), 2);
        assert_eq!(result.services[0].name, "Antigravity");
        assert_eq!(result.services[0].provider, "Antigravity");
        assert_eq!(result.services[0].limits[0].window_name(), "Gemini");
        assert_eq!(result.services[1].balance.as_deref(), Some("$-0.04"));
        assert_eq!(result.today.unwrap().tokens(), Some(0));
        assert!(result.week.is_none());
        // Only the gateway usage failure warning remains; error/empty subscriptions produce no warning.
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].contains("近 7 天"));
        assert!(!result.warnings.join("").contains("OpenCode"));
        assert!(!result.warnings.join("").contains("private"));
    }

    #[test]
    fn offline_has_one_actionable_message_and_no_substitute_data() {
        let snapshot = read_with(|_| Err("offline".into()), || Local::now().date_naive());
        assert!(!snapshot.connected && snapshot.services.is_empty());
        assert!(snapshot.today.is_none() && snapshot.week.is_none());
        assert_eq!(snapshot.warnings.len(), 1);
    }

    #[test]
    fn parses_window_durations_en_and_zh() {
        assert_eq!(parse_duration_minutes("5h"), 300);
        assert_eq!(parse_duration_minutes("7d"), 10080);
        assert_eq!(parse_duration_minutes("7 days"), 10080);
        assert_eq!(parse_duration_minutes("weekly"), 10080);
        assert_eq!(parse_duration_minutes("5 小时"), 300);
        assert_eq!(parse_duration_minutes("30 天"), 43200);
    }

    #[test]
    fn parses_magpie_quotas_over_100_alias_until_and_resets_each() {
        let raw = r#"{
            "data": [
                {
                    "provider": "codex",
                    "alias": "主力账号",
                    "user": "alice@example.com",
                    "plan": "plus",
                    "until": "2030-06-01T00:00:00Z",
                    "resets": {
                        "count": 2,
                        "each": [
                            {"until": "2030-02-01T00:00:00Z"},
                            {"until": "2030-01-15T00:00:00Z"}
                        ]
                    },
                    "windows": [
                        {"name": "5h", "used": 128.5, "remaining": 0, "resetsAt": "2030-01-01T12:00:00Z"}
                    ]
                },
                {
                    "provider": "codex",
                    "user": "broken@example.com",
                    "error": "token expired"
                }
            ]
        }"#;
        let mut warn = Vec::new();
        let svcs = parse_quotas(raw, &mut warn).unwrap();
        assert!(warn.is_empty());
        assert_eq!(svcs.len(), 1);
        assert_eq!(svcs[0].name, "Codex");
        assert_eq!(svcs[0].display_name(), "主力账号");
        assert!(svcs[0].until > 0);
        assert_eq!(svcs[0].reset_count, Some(2));
        assert_eq!(
            svcs[0].reset_until,
            DateTime::parse_from_rfc3339("2030-01-15T00:00:00Z")
                .unwrap()
                .timestamp()
        );
        assert_eq!(svcs[0].limits[0].used_percent, Some(100.0));
        assert_eq!(svcs[0].limits[0].used_over_100, Some(128.5));
        assert_eq!(svcs[0].limits[0].display_used_percent(), Some(128.5));
    }

    #[test]
    fn parses_magpie_quotas_and_masks_multi_accounts() {
        let raw = r#"{
            "data": [
                {
                    "provider": "codex",
                    "user": "alice@example.com",
                    "plan": "plus",
                    "windows": [
                        {"name": "5h", "remaining": 80, "resetsAt": "2030-01-01T12:00:00Z"}
                    ]
                },
                {
                    "provider": "codex",
                    "user": "bob@example.com",
                    "plan": "pro",
                    "windows": [
                        {"name": "7d", "remaining": 50, "resetsAt": "2030-01-05T12:00:00Z"}
                    ]
                }
            ]
        }"#;
        let mut warn = Vec::new();
        let svcs = parse_quotas(raw, &mut warn).unwrap();
        assert_eq!(svcs.len(), 2);
        assert!(svcs[0].key_name.as_deref().unwrap().starts_with("Codex@"));
        assert!(
            !svcs[0].key_name.as_deref().unwrap().contains('@')
                || svcs[0].key_name.as_deref().unwrap().matches('@').count() == 1
        );
    }

    #[test]
    fn alert_account_id_is_stable_when_the_gateway_adds_another_account() {
        let alice = r#"{"provider":"codex","user":"alice@example.com","windows":[{"name":"5h","remaining":80}]}"#;
        let bob = alice.replace("alice@", "bob@");
        let mut warnings = Vec::new();
        let one = parse_quotas(&format!(r#"{{"data":[{alice}]}}"#), &mut warnings).unwrap();
        let two = parse_quotas(&format!(r#"{{"data":[{bob},{alice}]}}"#), &mut warnings).unwrap();
        let matched = two.iter().find(|s| s.user == one[0].user).unwrap();
        assert_ne!(matched.key_name, one[0].key_name);
        assert!(matched.alert_account_id.is_some());
        assert_eq!(matched.alert_account_id, one[0].alert_account_id);
        assert_eq!(
            matched.key_name.as_deref(),
            Some(format!("Codex@{}", sha256_hex_prefix8("codex\nalice@example.com")).as_str())
        );
    }

    #[test]
    fn today_uses_its_request_day_not_the_quota_or_week_request_day() {
        let yesterday = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let today = yesterday.succ_opt().unwrap();
        let day = std::cell::Cell::new(yesterday);
        let result = read_with(
            |url| {
                if url == QUOTAS_ENDPOINT {
                    day.set(today);
                    return Err("no quotas".into());
                }
                if url.ends_with("period=today") {
                    assert_eq!(day.get(), today);
                    day.set(today.succ_opt().unwrap());
                    return Ok(r#"{"period":"today","calls":0}"#.into());
                }
                Ok(r#"{"period":"7d","calls":0}"#.into())
            },
            || day.get(),
        );
        assert_eq!(result.today.unwrap().requested_day, Some(today));
        assert_eq!(result.week.unwrap().requested_day, None);
        assert!(!result.connected);
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].contains("额度读取失败"));
    }

    #[test]
    fn parses_gateway_usage_cache_series_speed_and_models() {
        let raw = r#"{
            "period": "today",
            "bucket": "hour",
            "input": 1000,
            "output": 500,
            "cache_read": 2400,
            "cache_write": 300,
            "calls": 3,
            "cost": 0.1234,
            "series": [
                {"time": "2026-12-25T10:00:00Z", "input": 400, "output": 200, "calls": 1, "cost": 0.04, "decode_ms": 2000, "decode_out": 200, "decode_n": 1},
                {"time": "2026-12-25T09:00:00Z", "input": 600, "output": 300, "calls": 2, "cost": 0.0834, "decode_ms": 3000, "decode_out": 300, "decode_n": 0}
            ],
            "models": [
                {"provider": "openai", "model": "gpt-5", "input": 100, "output": 50},
                {"provider": "anthropic", "model": "claude-4", "input": 900, "output": 450}
            ]
        }"#;
        let rep = parse_gateway_usage(raw, "today").unwrap();
        assert_eq!(rep.tokens(), Some(1500));
        assert_eq!(rep.cache_read, Some(2400));
        assert_eq!(rep.cache_write, Some(300));
        assert_eq!(rep.models[0].model_label(), "anthropic · claude-4");
        let series = rep.sorted_series();
        assert_eq!(series[0].time.as_deref(), Some("2026-12-25T09:00:00Z"));
        assert_eq!(series[0].speed(), None);
        assert!((series[1].speed().unwrap() - 100.0).abs() < 1e-6);
        assert!((rep.speed().unwrap() - 100.0).abs() < 1e-6);
    }

    #[test]
    fn reads_30d_and_all_periods() {
        let rep = read_period_with(
            &UsageRequest { scope: UsageScope::All, period: MagpiePeriod::Month },
            |url| {
                assert_eq!(url, "http://127.0.0.1:3425/v1/magpie/usage?period=30d");
                Ok(r#"{"period":"30d","bucket":"day","input":10,"output":20,"calls":1,"cost":0.01}"#.into())
            },
            || Local::now().date_naive(),
        )
        .unwrap();
        assert_eq!(rep.tokens(), Some(30));
        assert_eq!(rep.bucket_kind(), "day");
    }

    #[test]
    fn scoped_usage_uses_raw_provider_and_url_encoded_user_not_display_name() {
        let services = parse_quotas(
            r#"{"data":[{"provider":"agy-cli","user":"a+b&x@example.com","alias":"工作","balance":"$1"}]}"#,
            &mut vec![],
        ).unwrap();
        assert_eq!(services[0].provider_name(), "Antigravity");
        let request = UsageRequest {
            period: MagpiePeriod::Week,
            scope: UsageScope::for_service(&services[0]),
        };
        let report = read_period_with(&request, |url| {
            assert_eq!(url, "http://127.0.0.1:3425/v1/magpie/usage?period=7d&provider=agy-cli&account=a%2Bb%26x%40example.com");
            Ok(r#"{
                "period":"7d","input":40,"output":12,"calls":2,
                "accounts":[{"provider":"agy-cli","account":"a+b&x@example.com","input":40,"output":12,"calls":2}],
                "models":[{"provider":"agy-cli","model":"demo","input":40,"output":12}]
            }"#.into())
        }, || unreachable!()).unwrap();
        assert_eq!(report.tokens(), Some(52));
        assert_eq!(report.models[0].tokens(), Some(52));
    }

    #[test]
    fn no_account_queries_the_provider_only_and_empty_period_is_not_an_error() {
        let request = UsageRequest {
            period: MagpiePeriod::Today,
            scope: UsageScope::Subscription { provider: "openrouter".into(), account: None },
        };
        let day = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let empty = read_period_with(&request, |url| {
            assert_eq!(url, "http://127.0.0.1:3425/v1/magpie/usage?period=today&provider=openrouter");
            Ok(r#"{"period":"today","calls":0,"input":0,"output":0,"series":[{"calls":0}],"models":[]}"#.into())
        }, || day).unwrap();
        assert_eq!(empty.requested_day, Some(day));
        assert!(empty.is_empty());
        for point in [r#"{"input":1}"#, r#"{"output":1}"#, r#"{"cost":0.4}"#] {
            let data = format!(r#"{{"period":"today","calls":0,"series":[{point}]}}"#);
            assert!(read_period_with(&request, |_| Ok(data.clone()), || day).is_err());
        }
        let data = r#"{"period":"today","calls":3,"providers":[{"provider":"openrouter","calls":3}]}"#;
        assert!(read_period_with(&request, |_| Ok(data.into()), || day).is_ok());
        assert!(read_period_with(&request, |_| Ok(data.replace("openrouter", "cursor")), || day).is_err());
    }

    #[test]
    fn a_gateway_ignoring_filters_cannot_pass_off_a_total_as_subscription_usage() {
        let request = UsageRequest {
            period: MagpiePeriod::All,
            scope: UsageScope::Subscription { provider: "codex".into(), account: Some("one".into()) },
        };
        let valid = r#"{"period":"all","input":10,"output":1,"calls":2,
            "accounts":[{"provider":"codex","account":"one","input":10,"output":1,"calls":2}],
            "models":[{"provider":"codex","model":"demo","input":10,"output":1}]}"#;
        for data in [
            valid.replace("one", "two"),
            valid.replace("codex", "cursor"),
            valid.replacen("\"input\":10", "\"input\":20", 1),
            valid.replace("\"provider\":\"codex\",\"model\"", "\"provider\":\"other\",\"model\""),
            r#"{"period":"all","calls":2}"#.to_owned(),
        ] {
            let error = read_period_with(&request, |_| Ok(data.clone()), || unreachable!()).unwrap_err();
            assert!(!error.contains("one") && !error.contains("two"));
        }
    }
}
