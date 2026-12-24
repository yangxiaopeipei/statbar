use std::collections::BTreeMap;

use chrono::{DateTime, Local, NaiveDate};
use serde::Deserialize;

use super::model::{now_unix, Quota, Service};
use crate::crypto::sha256_hex_prefix8;
use crate::http::{get_text, DEFAULT_MAX_BYTES};

const QUOTAS_ENDPOINT: &str = "http://127.0.0.1:3425/v1/magpie/quotas";

#[derive(Debug, Deserialize)]
struct QuotaResponse {
    data: Option<Vec<Option<Account>>>,
}

#[derive(Debug, Deserialize)]
struct Resets {
    count: Option<i32>,
    until: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Account {
    provider: Option<String>,
    name: Option<String>,
    plan: Option<String>,
    user: Option<String>,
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
    remaining: Option<f64>,
    unlimited: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UsagePoint {
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub time: Option<String>,
    pub model: Option<String>,
}

fn token_total(input: Option<i64>, output: Option<i64>) -> Option<i64> {
    input.filter(|&n| n >= 0)?.checked_add(output.filter(|&n| n >= 0)?)
}

impl UsagePoint {
    pub fn tokens(&self) -> Option<i64> {
        token_total(self.input, self.output)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct GatewayUsage {
    #[serde(skip)]
    pub(crate) requested_day: Option<NaiveDate>,
    pub period: Option<String>,
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub calls: Option<i64>,
    pub cost: Option<f64>,
    pub unpriced: Option<i64>,
    pub decode_ms: Option<i64>,
    pub decode_out: Option<i64>,
    #[serde(default)]
    pub series: Vec<UsagePoint>,
    #[serde(default)]
    pub models: Vec<UsagePoint>,
}

impl GatewayUsage {
    pub fn tokens(&self) -> Option<i64> {
        token_total(self.input, self.output)
    }

    pub fn speed(&self) -> Option<f64> {
        let ms = self.decode_ms.filter(|&n| n > 0)?;
        Some(self.decode_out.filter(|&n| n >= 0)? as f64 * 1000.0 / ms as f64)
    }

    pub fn daily_tokens(&self) -> Option<[i64; 7]> {
        let today = Local::now().date_naive();
        let mut days = [-1; 7];
        for (i, point) in self.series.iter().enumerate() {
            let Some(tokens) = point.tokens() else { continue };
            let index = match point.time.as_deref() {
                Some(raw) => {
                    let Ok(time) = DateTime::parse_from_rfc3339(raw) else { continue };
                    let age = (today - time.with_timezone(&Local).date_naive()).num_days();
                    if !(0..7).contains(&age) { continue; }
                    6 - age as usize
                }
                None if self.series.len() == 7 => i,
                None => continue,
            };
            days[index] = tokens;
        }
        days.iter().any(|&n| n >= 0).then_some(days)
    }

    pub fn priced_cost(&self) -> Option<f64> {
        let c = self.cost?;
        let all_unpriced = self.unpriced.unwrap_or(0) > 0 && self.unpriced == self.calls;
        if c >= 0.0 && !all_unpriced {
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
}

pub fn read() -> Snapshot {
    read_with(
        |url| get_text(url, 2500, DEFAULT_MAX_BYTES).map_err(|e| e.0),
        || Local::now().date_naive(),
    )
}

pub(crate) fn read_with(
    mut get: impl FnMut(&str) -> Result<String, String>,
    local_day: impl FnOnce() -> NaiveDate,
) -> Snapshot {
    let mut result = Snapshot::default();
    let quotas = get(QUOTAS_ENDPOINT).and_then(|raw| parse_quotas(&raw, &mut result.warnings));
    if let Ok(services) = quotas {
        result.services = services;
        result.connected = true;
    }
    let mut usage = |period: &str| {
        let url = format!("http://127.0.0.1:3425/v1/magpie/usage?period={period}");
        get(&url).and_then(|raw| parse_gateway_usage(&raw, period)).ok()
    };
    let day = local_day();
    result.today = usage("today").map(|mut report| {
        report.requested_day = Some(day);
        report
    });
    result.week = usage("7d");
    if !result.connected && result.today.is_none() && result.week.is_none() {
        result.warnings.push("无法读取 Magpie · 请检查本机网关是否已启动，再点刷新。".into());
    } else {
        if !result.connected {
            result.warnings.push("Magpie 额度 · 额度读取失败，用量仍可查看。".into());
        }
        if result.today.is_none() || result.week.is_none() {
            let missing = match (result.today.is_none(), result.week.is_none()) {
                (true, true) => "今日和近 7 天",
                (true, false) => "今日",
                _ => "近 7 天",
            };
            result.warnings.push(format!("Magpie 用量 · {missing}用量读取失败，请稍后刷新。"));
        }
    }
    result
}

fn parse_gateway_usage(raw: &str, expected: &str) -> Result<GatewayUsage, String> {
    let mut rep: GatewayUsage = serde_json::from_str(raw).map_err(|_| "用量 JSON 无效".to_string())?;
    if rep.period.as_deref() != Some(expected)
        || rep.calls.map_or(false, |c| c < 0)
        || (rep.calls.is_none() && rep.tokens().is_none())
    {
        return Err("网关用量响应无效".into());
    }
    rep.models
        .retain(|m| m.model.as_deref().map_or(false, |s| !s.trim().is_empty()) && m.tokens().is_some());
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
    s.and_then(|raw| DateTime::parse_from_rfc3339(raw).ok().map(|dt| dt.timestamp())
        .or_else(|| raw.parse().ok())).unwrap_or(0)
}

pub fn parse_quotas(raw: &str, warnings: &mut Vec<String>) -> Result<Vec<Service>, String> {
    let resp: QuotaResponse =
        serde_json::from_str(raw).map_err(|_| "Magpie 额度 JSON 无效".to_string())?;
    let rows = resp.data.ok_or_else(|| "缺少 data 字段".to_string())?;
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
    for (_, (group_name, accounts)) in groups {
        let mut accounts: Vec<_> = accounts.into_iter().map(|a| (account_keys(&a), a)).collect();
        accounts.sort_by(|(a, _), (b, _)| a.cmp(b));
        let mut counts = BTreeMap::new();
        for ((_, id, _), _) in &accounts {
            *counts.entry(id.clone()).or_insert(0) += 1;
        }
        let multi = accounts.len() > 1;
        for (idx0, ((route_hash, id, unidentified), a)) in accounts.into_iter().enumerate() {
            let ambiguous = unidentified || counts[&id] > 1;
            let index = idx0 + 1;
            let name = if multi {
                format!("{group_name} #{index}")
            } else {
                group_name.clone()
            };
            let has_err = a.error.as_ref().map_or(false, |v| match v {
                serde_json::Value::Null => false,
                serde_json::Value::String(s) => !s.trim().is_empty(),
                _ => true,
            });
            if has_err {
                warnings.push(format!("{name} · 未返回有效额度"));
                continue;
            }
            let read_at = parse_opt_time(a.read_at.as_deref());
            let mut limits = Vec::new();
            for w in a.windows.unwrap_or_default().into_iter().flatten() {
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
                let label = w.name.as_deref().unwrap_or("").trim().to_string();
                if label.chars().count() > 40 || label.chars().any(|c| c.is_control()) {
                    continue;
                }
                let no_expiry = w.resets_at.as_deref().map_or(true, |s| s.trim().is_empty());
                let q = Quota {
                    used_percent: Some(used),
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
            let balance = a.balance.filter(|s| !s.trim().is_empty() && s.chars().count() <= 40 && !s.chars().any(char::is_control));
            if limits.is_empty() && balance.is_none() {
                warnings.push(format!("{name} · 暂无有效额度，请在 Magpie 中检查账号。"));
                continue;
            }
            limits.sort_by_key(|q| q.window_minutes);
            let mut svc = Service {
                name,
                plan: a.plan,
                balance,
                user: a.user.filter(|user| !user.trim().is_empty()),
                alert_account_id: (!ambiguous).then(|| id.clone()),
                ambiguous_alert_group: ambiguous.then_some(id),
                reset_count: a.resets.as_ref().and_then(|r| r.count),
                reset_until: parse_opt_time(a.resets.as_ref().and_then(|r| r.until.as_deref())),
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
    fn one_poll_reads_only_magpie_and_keeps_partial_results() {
        let result = read_with(|url| match url {
            QUOTAS_ENDPOINT => Ok(r#"{"data":[{"provider":"agy-cli","windows":[{"name":"Gemini","remaining":45}]},{"provider":"openrouter","balance":"$-0.04"},{"provider":"opencode-go","error":"private"}]}"#.into()),
            "http://127.0.0.1:3425/v1/magpie/usage?period=today" => Ok(r#"{"period":"today","input":0,"output":0}"#.into()),
            "http://127.0.0.1:3425/v1/magpie/usage?period=7d" => Ok(r#"{"period":"today","calls":3}"#.into()),
            _ => panic!("unexpected endpoint: {url}"),
        }, || Local::now().date_naive());
        assert!(result.connected);
        assert_eq!(result.services[0].name, "Antigravity");
        assert_eq!(result.services[0].limits[0].window_name(), "Gemini");
        assert_eq!(result.services[1].balance.as_deref(), Some("$-0.04"));
        assert_eq!(result.today.unwrap().tokens(), Some(0));
        assert!(result.week.is_none());
        assert_eq!(result.warnings.len(), 2);
        assert!(!result.warnings.join("").contains("private"));
    }

    #[test]
    fn trend_uses_local_days_and_distinguishes_gaps_from_zero() {
        let now = Local::now();
        let point = |time: String, n| UsagePoint { input: Some(n), output: Some(0), time: Some(time), ..Default::default() };
        let report = GatewayUsage {
            series: vec![
                point(now.to_rfc3339(), 0),
                point((now - chrono::Days::new(2)).to_rfc3339(), 18),
                point((now - chrono::Days::new(7)).to_rfc3339(), 46),
                point("invalid".into(), 100),
            ],
            ..Default::default()
        };
        assert_eq!(report.daily_tokens(), Some([-1, -1, -1, -1, 18, -1, 0]));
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
        assert!(!svcs[0].key_name.as_deref().unwrap().contains('@') || svcs[0].key_name.as_deref().unwrap().matches('@').count() == 1);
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
        assert_eq!(matched.key_name.as_deref(), Some(format!("Codex@{}", sha256_hex_prefix8("codex\nalice@example.com")).as_str()));
    }

    #[test]
    fn today_uses_its_request_day_not_the_quota_or_week_request_day() {
        let yesterday = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let today = yesterday.succ_opt().unwrap();
        let day = std::cell::Cell::new(yesterday);
        let result = read_with(|url| {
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
        }, || day.get());
        assert_eq!(result.today.unwrap().requested_day, Some(today));
        assert_eq!(result.week.unwrap().requested_day, None);
        assert!(!result.connected);
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].contains("额度读取失败"));
    }

    #[test]
    fn parses_gateway_usage_and_sorts_models() {
        let raw = r#"{
            "period": "today",
            "bucket": "hour",
            "input": 1000,
            "output": 500,
            "calls": 3,
            "cost": 0.1234,
            "decode_ms": 2000, "decode_out": 200,
            "models": [
                {"provider": "openai", "model": "gpt-5", "input": 100, "output": 50},
                {"provider": "anthropic", "model": "claude-4", "input": 900, "output": 450}
            ]
        }"#;
        let rep = parse_gateway_usage(raw, "today").unwrap();
        assert_eq!(rep.tokens(), Some(1500));
        assert_eq!(rep.models[0].model.as_deref(), Some("claude-4"));
        assert!((rep.speed().unwrap() - 100.0).abs() < 1e-6);
    }
}
