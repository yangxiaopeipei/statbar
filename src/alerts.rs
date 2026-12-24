use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::ai::magpie::GatewayUsage;
use crate::ai::model::{now_unix, Quota, Service};
use crate::ai::AiModule;
use crate::config::Prefs;
use crate::monitor::{
    stats::{Snapshot, VolumeInfo},
    MonitorModule,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum AlertKind {
    CpuLoad,
    GpuLoad,
    MemoryLoad,
    GpuTemperature,
    AcpiTemperature,
    DiskFree,
    NetworkLatency,
    AiShortQuota,
    AiLongQuota,
    AiQuotaReset,
    AiDailyTokens,
    AiDailyCost,
    AiGatewayUnavailable,
}

#[derive(Clone, Copy, Debug)]
pub struct ThresholdSpec {
    pub min: f64,
    pub max: f64,
    pub unit: &'static str,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct AlertRule {
    pub enabled: bool,
    pub threshold: f64,
    pub duration_secs: u64,
    pub cooldown_secs: u64,
}

const fn spec(min: f64, max: f64, unit: &'static str) -> Option<ThresholdSpec> {
    Some(ThresholdSpec { min, max, unit })
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct RuleOverride {
    enabled: Option<bool>,
    threshold: Option<f64>,
    duration_secs: Option<u64>,
    cooldown_secs: Option<u64>,
}

impl RuleOverride {
    fn apply(self, rule: &mut AlertRule) {
        if let Some(value) = self.enabled {
            rule.enabled = value;
        }
        if let Some(value) = self.threshold {
            rule.threshold = value;
        }
        if let Some(value) = self.duration_secs {
            rule.duration_secs = value;
        }
        if let Some(value) = self.cooldown_secs {
            rule.cooldown_secs = value;
        }
    }
}

macro_rules! rules {
    ($( $kind:ident, $field:ident, $label:literal, $spec:expr, $value:expr, $duration:expr, $cooldown:expr; )+) => {
        impl AlertKind {
            pub const ALL: [Self; 13] = [$(Self::$kind),+];

            pub fn config_key(self) -> &'static str {
                match self { $(Self::$kind => stringify!($kind)),+ }
            }

            pub fn label(self) -> &'static str {
                match self { $(Self::$kind => $label),+ }
            }

            pub fn threshold(self) -> Option<ThresholdSpec> {
                match self { $(Self::$kind => $spec),+ }
            }

            fn default_rule(self) -> AlertRule {
                let (threshold, duration_secs, cooldown_secs) = match self {
                    $(Self::$kind => ($value, $duration, $cooldown)),+
                };
                AlertRule { enabled: false, threshold, duration_secs, cooldown_secs }
            }
        }

        #[derive(Clone, Debug, PartialEq, Serialize)]
        #[serde(rename_all = "PascalCase")]
        pub struct AlertPrefs { $( $field: AlertRule, )+ }

        impl Default for AlertPrefs {
            fn default() -> Self {
                Self { $( $field: AlertKind::$kind.default_rule(), )+ }
            }
        }

        impl<'de> Deserialize<'de> for AlertPrefs {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                #[derive(Default, Deserialize)]
                #[serde(default, rename_all = "PascalCase")]
                struct Overrides { $( $field: RuleOverride, )+ }
                let overrides = Overrides::deserialize(deserializer)?;
                let mut prefs = Self::default();
                $(overrides.$field.apply(&mut prefs.$field);)+
                prefs.normalize();
                Ok(prefs)
            }
        }

        impl AlertPrefs {
            pub fn rule(&self, kind: AlertKind) -> &AlertRule {
                match kind { $(AlertKind::$kind => &self.$field),+ }
            }

            pub fn rule_mut(&mut self, kind: AlertKind) -> &mut AlertRule {
                match kind { $(AlertKind::$kind => &mut self.$field),+ }
            }
        }
    };
}

use AlertKind::*;

rules! {
    CpuLoad, cpu_load, "CPU 高占用", spec(1.0, 100.0, "%"), 95.0, 60, 300;
    GpuLoad, gpu_load, "GPU 高占用", spec(1.0, 100.0, "%"), 95.0, 120, 300;
    MemoryLoad, memory_load, "内存高占用", spec(1.0, 100.0, "%"), 90.0, 60, 300;
    GpuTemperature, gpu_temperature, "GPU 温度过高", spec(30.0, 130.0, "°C"), 85.0, 30, 300;
    AcpiTemperature, acpi_temperature, "ACPI 热区温度过高", spec(30.0, 115.0, "°C"), 80.0, 30, 300;
    DiskFree, disk_free, "卷剩余空间不足", spec(0.0, 1_000_000.0, "GB"), 10.0, 30, 3600;
    NetworkLatency, network_latency, "网络延迟过高", spec(1.0, crate::monitor::network::MAX_LATENCY_MS as f64, "ms"), 200.0, 30, 300;
    AiShortQuota, ai_short_quota, "AI 短周期额度不足", spec(0.0, 99.0, "%"), 10.0, 0, 1800;
    AiLongQuota, ai_long_quota, "AI 长周期额度不足", spec(0.0, 99.0, "%"), 10.0, 0, 1800;
    AiQuotaReset, ai_quota_reset, "AI 额度恢复 / 重置", None, 0.0, 0, 300;
    AiDailyTokens, ai_daily_tokens, "AI 今日 Token 过多", spec(1.0, 1_000_000_000_000.0, "Token"), 1_000_000.0, 0, 3600;
    AiDailyCost, ai_daily_cost, "AI 今日已计价费用过高", spec(0.01, 1_000_000.0, "USD"), 5.0, 0, 3600;
    AiGatewayUnavailable, ai_gateway_unavailable, "Magpie 网关不可用", None, 0.0, 120, 900;
}

impl AlertKind {
    pub(crate) fn is_ai(self) -> bool {
        matches!(
            self,
            AiShortQuota
                | AiLongQuota
                | AiQuotaReset
                | AiDailyTokens
                | AiDailyCost
                | AiGatewayUnavailable
        )
    }

    fn is_daily(self) -> bool {
        matches!(self, AiDailyTokens | AiDailyCost)
    }
}

impl AlertPrefs {
    pub const MAX_DURATION_SECS: u64 = 86_400;
    pub const MAX_COOLDOWN_SECS: u64 = 604_800;

    pub fn needs_monitor(&self) -> bool {
        AlertKind::ALL
            .into_iter()
            .any(|k| !k.is_ai() && k != NetworkLatency && self.rule(k).enabled)
    }

    pub fn needs_network(&self) -> bool {
        self.rule(NetworkLatency).enabled
    }
    pub fn needs_ai(&self) -> bool {
        AlertKind::ALL
            .into_iter()
            .any(|k| k.is_ai() && self.rule(k).enabled)
    }

    pub fn normalize(&mut self) {
        for kind in AlertKind::ALL {
            let rule = self.rule_mut(kind);
            rule.threshold = match kind.threshold() {
                Some(info) if rule.threshold.is_finite() => {
                    let threshold = rule.threshold.clamp(info.min, info.max);
                    if kind == AiDailyTokens {
                        threshold.round()
                    } else {
                        threshold
                    }
                }
                _ => kind.default_rule().threshold,
            };
            rule.duration_secs = rule.duration_secs.min(Self::MAX_DURATION_SECS);
            rule.cooldown_secs = rule.cooldown_secs.min(Self::MAX_COOLDOWN_SECS);
        }
    }
}

pub type AlertId = (AlertKind, String);

pub struct Notice {
    pub id: AlertId,
    /// Existing popup route, independent of the subject used for deduplication.
    pub key: String,
    pub title: String,
    pub body: String,
}

const SYSTEM_GAP: Duration = Duration::from_secs(15);
const NETWORK_GAP: Duration = Duration::from_secs(30);
const VOLUME_GAP: Duration = Duration::from_secs(30);
const GIB: f64 = (1024 * 1024 * 1024) as f64;
const AI_GAP: Duration = Duration::from_secs(90);
// The provider can refresh only every 120s; allow jitter but not a missed refresh.
const QUOTA_GAP_SECS: i64 = 180;
const AI_OVERVIEW_ROUTE: &str = "ai:@overview";

#[derive(Default)]
struct Episode {
    since: Option<Instant>,
    last_sample: Option<Instant>,
    last_notice: Option<Instant>,
    latched: bool,
}

impl Episode {
    fn missing(&mut self) {
        self.since = None;
    }

    fn new_period(&mut self) {
        self.since = None;
        self.latched = false;
    }

    fn observe(&mut self, bad: bool, at: Instant, max_gap: Duration, rule: &AlertRule) -> bool {
        if let Some(last) = self.last_sample {
            if at <= last {
                return false;
            }
            if at.duration_since(last) > max_gap {
                self.missing();
            }
        }
        self.last_sample = Some(at);
        if !bad {
            self.new_period();
            return false;
        }
        let since = *self.since.get_or_insert(at);
        if self.latched
            || at.duration_since(since) < Duration::from_secs(rule.duration_secs)
            || self.last_notice.is_some_and(|last| {
                at.saturating_duration_since(last) < Duration::from_secs(rule.cooldown_secs)
            })
        {
            return false;
        }
        self.latched = true;
        self.last_notice = Some(at);
        true
    }
}

#[derive(Clone, Copy)]
struct QuotaPoint {
    observed: i64,
    reset_at: i64,
    remaining: f64,
}

struct QuotaEvent {
    reset_at: i64,
    is_reset: bool,
}

#[derive(Default)]
struct State {
    episode: Episode,
    seen: bool,
    quota: Option<QuotaPoint>,
    pending: Option<QuotaEvent>,
    quota_since: Option<i64>,
    quota_interrupted: bool,
    route: Option<String>,
}

#[derive(Default)]
pub struct Alerts {
    states: HashMap<(AlertKind, String), State>,
    previous_rules: AlertPrefs,
    network_target: String,
    local_day: Option<NaiveDate>,
}

impl Alerts {
    pub fn check(&mut self, prefs: &Prefs, monitor: &MonitorModule, ai: &AiModule) -> Vec<Notice> {
        let now = Instant::now();
        let unix = now_unix();
        let wall = Local::now();
        let mut notices = Vec::new();
        self.prepare(prefs, wall.date_naive());
        let rules = &prefs.alerts;
        if rules.needs_monitor() {
            if let Some(snap) = monitor
                .latest
                .as_ref()
                .filter(|s| fresh(now, s.at, SYSTEM_GAP))
            {
                self.check_monitor(rules, snap, now, &mut notices);
            }
        }
        if rules.needs_network() {
            if let Some((at, ms)) = monitor
                .network
                .latency_sample()
                .filter(|(at, ms)| fresh(now, *at, NETWORK_GAP) && ms.is_finite() && *ms >= 0.0)
            {
                let name = if prefs.ping_target.trim().is_empty() {
                    "默认网关"
                } else {
                    prefs.ping_target.trim()
                };
                self.metric(
                    rules,
                    NetworkLatency,
                    "",
                    "system:NET",
                    name,
                    ms,
                    at,
                    NETWORK_GAP,
                    &mut notices,
                );
            }
        }
        if rules.needs_ai() {
            if let Some(at) = ai.alert_polled_at().filter(|&at| fresh(now, at, AI_GAP)) {
                self.check_ai(rules, ai, wall.date_naive(), unix, at, &mut notices);
            }
        }
        self.finish(now);
        notices
    }

    fn prepare(&mut self, prefs: &Prefs, day: NaiveDate) {
        let target = prefs.ping_target.trim().to_ascii_lowercase();
        let target_changed = target != self.network_target;
        self.network_target = target;
        let changed_day = self.local_day != Some(day);
        self.local_day = Some(day);
        let recovery_threshold_changed = [AiShortQuota, AiLongQuota].into_iter().any(|kind| {
            prefs.alerts.rule(kind).threshold != self.previous_rules.rule(kind).threshold
        });
        self.states.retain(|(kind, _), state| {
            let rule = prefs.alerts.rule(*kind);
            if !rule.enabled
                || rule != self.previous_rules.rule(*kind)
                || (*kind == NetworkLatency && target_changed)
                || (*kind == AiQuotaReset && recovery_threshold_changed)
            {
                return false;
            }
            if changed_day && kind.is_daily() {
                state.episode.new_period();
            }
            state.seen = false;
            true
        });
        self.previous_rules = prefs.alerts.clone();
    }

    fn finish(&mut self, now: Instant) {
        self.states.retain(|(kind, _), state| {
            if state.seen {
                return true;
            }
            state.episode.missing();
            state.pending = None;
            state.quota_since = None;
            if *kind == AiQuotaReset {
                state.quota_interrupted = true;
                state.episode.latched = false;
            }
            // Retain recent history across gaps: a missing device is not a healthy device.
            state.episode.last_sample.is_some_and(|at| {
                fresh(now, at, Duration::from_secs(AlertPrefs::MAX_COOLDOWN_SECS))
            })
        });
    }

    pub fn is_current(&self, id: &AlertId) -> bool {
        self.states
            .get(id)
            .is_some_and(|s| s.seen && s.episode.latched)
    }

    fn state(&mut self, kind: AlertKind, subject: &str) -> &mut State {
        let state = self.states.entry((kind, subject.to_owned())).or_default();
        state.seen = true;
        state
    }

    #[allow(clippy::too_many_arguments)]
    fn metric(
        &mut self,
        rules: &AlertPrefs,
        kind: AlertKind,
        subject: &str,
        route: &str,
        name: &str,
        value: f64,
        at: Instant,
        gap: Duration,
        notices: &mut Vec<Notice>,
    ) {
        let rule = rules.rule(kind);
        if !rule.enabled || !value.is_finite() || !rule.threshold.is_finite() {
            return;
        }
        let low = matches!(kind, DiskFree | AiShortQuota | AiLongQuota);
        let bad = if low {
            value <= rule.threshold
        } else {
            value >= rule.threshold
        };
        if self
            .state(kind, subject)
            .episode
            .observe(bad, at, gap, rule)
        {
            let unit = kind.threshold().map_or("", |s| s.unit);
            let precision = match kind {
                AiDailyTokens => 0,
                AiDailyCost => 2,
                _ => 1,
            };
            let sign = if low { "≤" } else { "≥" };
            notices.push(Notice {
                id: (kind, subject.to_owned()),
                key: route.into(),
                title: kind.label().into(),
                body: format!(
                    "{name}：{value:.precision$} {unit}（阈值 {sign} {:.precision$} {unit}）",
                    rule.threshold
                ),
            });
        }
    }

    fn check_monitor(
        &mut self,
        rules: &AlertPrefs,
        snap: &Snapshot,
        now: Instant,
        notices: &mut Vec<Notice>,
    ) {
        let at = snap.at;
        let mut metric = |kind, subject: &str, route: &str, name: &str, value: Option<f64>| {
            if let Some(value) = value {
                self.metric(
                    rules, kind, subject, route, name, value, at, SYSTEM_GAP, notices,
                );
            }
        };
        metric(
            CpuLoad,
            "",
            "system:CPU",
            "CPU",
            snap.cpu.filter(valid_percent),
        );
        let memory = (snap.total_memory.is_finite()
            && snap.total_memory > 0.0
            && snap.memory.is_finite()
            && (0.0..=snap.total_memory).contains(&snap.memory))
        .then(|| snap.memory / snap.total_memory * 100.0);
        metric(MemoryLoad, "", "system:MEM", "物理内存", memory);
        // The field name is historical: the PDH collector returns the hottest ACPI zone, not a CPU sensor.
        metric(
            AcpiTemperature,
            "",
            "system:CPU",
            "ACPI 最高热区",
            snap.cpu_temp_c.filter(|c| (15.0..=115.0).contains(c)),
        );
        // NVML currently samples device 0 and cannot correlate it with a DXGI LUID on multi-NVIDIA systems.
        let unambiguous_gpu_temp = snap
            .gpus
            .iter()
            .filter(|gpu| gpu.vendor_id == 0x10DE)
            .count()
            <= 1;
        for gpu in &snap.gpus {
            let route = format!("system:GPU:{}", gpu.luid);
            metric(
                GpuLoad,
                &gpu.luid,
                &route,
                &gpu.name,
                gpu.load.filter(valid_percent),
            );
            if unambiguous_gpu_temp {
                metric(
                    GpuTemperature,
                    &gpu.luid,
                    &route,
                    &gpu.name,
                    gpu.temp_c.filter(valid_gpu_temp),
                );
            }
        }
        if snap.gpus.is_empty() {
            metric(
                GpuLoad,
                "aggregate",
                "system:GPU",
                "GPU（未识别适配器）",
                snap.gpu.filter(valid_percent),
            );
            metric(
                GpuTemperature,
                "nvml",
                "system:GPU",
                "NVIDIA GPU",
                snap.gpu_temp_c.filter(valid_gpu_temp),
            );
        }
        self.check_volumes(rules, &snap.volumes, now, notices);
    }

    fn check_volumes(
        &mut self,
        rules: &AlertPrefs,
        volumes: &[VolumeInfo],
        now: Instant,
        notices: &mut Vec<Notice>,
    ) {
        for volume in volumes {
            let at = volume.sampled_at;
            if fresh(now, at, VOLUME_GAP) && volume.total != 0 && volume.used <= volume.total {
                let free = volume.remaining() as f64 / GIB;
                self.metric(
                    rules,
                    DiskFree,
                    &volume.volume_id,
                    "system:DISK",
                    &volume.name,
                    free,
                    at,
                    VOLUME_GAP,
                    notices,
                );
            }
        }
    }

    pub fn quota_route(&self, id: &AlertId) -> Option<&str> {
        self.states
            .get(id)
            .filter(|state| state.seen)?
            .route
            .as_deref()
    }

    fn check_ai(
        &mut self,
        rules: &AlertPrefs,
        ai: &AiModule,
        day: NaiveDate,
        unix: i64,
        at: Instant,
        notices: &mut Vec<Notice>,
    ) {
        self.check_gateway(rules, ai.gateway_reachable(), at, notices);
        if ai.connected {
            self.check_quotas(rules, &ai.services, unix, at, notices);
        }
        if let Some(usage) = ai.today_on(day) {
            self.check_daily_usage(rules, usage, at, notices);
        }
    }

    fn check_gateway(
        &mut self,
        rules: &AlertPrefs,
        connected: bool,
        at: Instant,
        notices: &mut Vec<Notice>,
    ) {
        let rule = rules.rule(AiGatewayUnavailable);
        if rule.enabled
            && self
                .state(AiGatewayUnavailable, "")
                .episode
                .observe(!connected, at, AI_GAP, rule)
        {
            notices.push(Notice {
                id: (AiGatewayUnavailable, String::new()),
                key: AI_OVERVIEW_ROUTE.into(),
                title: AiGatewayUnavailable.label().into(),
                body: "StatBar 未能读取 Magpie 网关的额度和用量接口。".into(),
            });
        }
    }

    fn check_daily_usage(
        &mut self,
        rules: &AlertPrefs,
        usage: &GatewayUsage,
        at: Instant,
        notices: &mut Vec<Notice>,
    ) {
        if usage.period.as_deref() != Some("today") {
            return;
        }
        for (kind, value) in [
            (AiDailyTokens, usage.tokens().map(|tokens| tokens as f64)),
            (AiDailyCost, usage.priced_cost()),
        ] {
            if let Some(value) = value {
                self.metric(
                    rules,
                    kind,
                    "",
                    AI_OVERVIEW_ROUTE,
                    "Magpie 全局",
                    value,
                    at,
                    AI_GAP,
                    notices,
                );
            }
        }
    }

    fn check_quotas(
        &mut self,
        rules: &AlertPrefs,
        services: &[Service],
        unix: i64,
        at: Instant,
        notices: &mut Vec<Notice>,
    ) {
        if !(rules.rule(AiShortQuota).enabled
            || rules.rule(AiLongQuota).enabled
            || rules.rule(AiQuotaReset).enabled)
        {
            return;
        }
        let mut groups = BTreeMap::new();
        for service in services {
            self.check_service_quotas(rules, service, unix, at, notices, &mut groups);
        }
        for (subject, group) in groups {
            self.check_low_quota(
                rules,
                &subject,
                &group.route,
                &group.name,
                group.minutes,
                group.point,
                at,
                notices,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_service_quotas(
        &mut self,
        rules: &AlertPrefs,
        service: &Service,
        unix: i64,
        at: Instant,
        notices: &mut Vec<Notice>,
        groups: &mut BTreeMap<String, QuotaGroup>,
    ) {
        let route = service.route();
        let account = service.alert_account_id.as_deref().unwrap_or(&route);
        let mut route_ordinals = HashMap::<i32, usize>::new();
        let mut window_counts = HashMap::new();
        let windows: Vec<_> = service
            .limits
            .iter()
            .filter(|q| q.valid(unix))
            .map(|q| {
                let label = q.label.as_deref().unwrap_or("").trim().to_ascii_lowercase();
                let key = (q.window_minutes, label);
                *window_counts.entry(key.clone()).or_insert(0) += 1;
                (q, key)
            })
            .collect();
        for (quota, window_key) in windows {
            let (minutes, ref label) = window_key;
            // Ordinals belong to the current UI route, never to the alert's identity.
            let ordinal = route_ordinals.entry(minutes).or_default();
            *ordinal += 1;
            let Some(point) = quota_point(quota, unix) else {
                continue;
            };
            let route = format!("{route}:{minutes}:{ordinal}");
            let window = crate::ai::mask_email(&quota.window_name());
            let ambiguous = service.ambiguous_alert_group.as_deref();
            if ambiguous.is_some() || window_counts[&window_key] > 1 {
                // Identical windows can reorder too; never infer recovery from a sibling.
                let group = ambiguous.unwrap_or(account);
                let provider = if ambiguous.is_some() {
                    service
                        .name
                        .rsplit_once(" #")
                        .map_or(service.name.as_str(), |(p, _)| p)
                } else {
                    &service.name
                };
                let name = format!("{} · {window}（同组最低）", crate::ai::mask_email(provider));
                groups
                    .entry(format!("group:{group}\0{minutes}\0{label}"))
                    .and_modify(|min| {
                        if point.remaining < min.point.remaining
                            || (point.remaining == min.point.remaining
                                && point.observed > min.point.observed)
                        {
                            min.point = QuotaPoint {
                                reset_at: 0,
                                ..point
                            };
                            min.route.clone_from(&route);
                            min.name.clone_from(&name);
                        }
                    })
                    .or_insert(QuotaGroup {
                        minutes,
                        point: QuotaPoint {
                            reset_at: 0,
                            ..point
                        },
                        route,
                        name,
                    });
                continue;
            }
            let subject = format!("{account}\0{minutes}\0{label}");
            let name = format!("{} · {window}", crate::ai::mask_email(&service.name));
            self.check_low_quota(rules, &subject, &route, &name, minutes, point, at, notices);
            let rule = rules.rule(AiQuotaReset);
            if rule.enabled {
                let state = self.state(AiQuotaReset, &subject);
                state.route = Some(route.clone());
                // Unknown windows can detect rollover but have no threshold rule.
                let recovery = (minutes > 0).then(|| rules.rule(quota_kind(minutes)).threshold);
                if let Some(is_reset) = state.observe_quota(point, recovery, at, rule) {
                    let action = if is_reset { "已重置" } else { "已恢复" };
                    notices.push(Notice {
                        id: (AiQuotaReset, subject),
                        key: route,
                        title: format!("AI 额度{action}"),
                        body: format!("{name}：{action}，当前剩余 {:.1}%。", point.remaining),
                    });
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check_low_quota(
        &mut self,
        rules: &AlertPrefs,
        subject: &str,
        route: &str,
        name: &str,
        minutes: i32,
        point: QuotaPoint,
        at: Instant,
        notices: &mut Vec<Notice>,
    ) {
        let kind = quota_kind(minutes);
        let rule = rules.rule(kind);
        if minutes <= 0 || !rule.enabled || !rule.threshold.is_finite() {
            return;
        }
        let state = self.state(kind, subject);
        state.route = Some(route.into());
        let changed_period = state
            .quota
            .is_some_and(|last| last.reset_at != point.reset_at);
        if state.advance_quota(point, at).is_none() {
            // Within an ambiguous group, a sibling may first appear at the same source time.
            // A smaller minimum can prove a breach, but cannot add elapsed time or rearm it.
            if !subject.starts_with("group:")
                || state.quota.is_none_or(|last| {
                    point.observed != last.observed || point.remaining >= last.remaining
                })
            {
                return;
            }
            state.quota = Some(point);
        }
        if changed_period || point.remaining > rule.threshold {
            state.clear_quota_episode();
        }
        if point.remaining <= rule.threshold && state.quota_due(point.observed, at, rule) {
            notices.push(Notice {
                id: (kind, subject.into()),
                key: route.into(),
                title: kind.label().into(),
                body: format!(
                    "{name}：{:.1} %（阈值 ≤ {:.1} %）",
                    point.remaining, rule.threshold
                ),
            });
        }
    }
}

struct QuotaGroup {
    minutes: i32,
    point: QuotaPoint,
    route: String,
    name: String,
}

fn quota_kind(minutes: i32) -> AlertKind {
    if minutes >= 1440 {
        AiLongQuota
    } else {
        AiShortQuota
    }
}

impl State {
    // The outer Option distinguishes a stale/duplicate observation from a fresh baseline.
    fn advance_quota(&mut self, point: QuotaPoint, at: Instant) -> Option<Option<QuotaPoint>> {
        let last = self.quota;
        if let Some(last) = last {
            if point.observed < last.observed {
                self.quota_since = None;
                self.quota_interrupted = true;
                self.pending = None;
            }
            if point.observed <= last.observed {
                return None;
            }
        }
        self.quota = Some(point);
        self.episode.last_sample = Some(at);
        let previous = last.filter(|last| point.observed - last.observed <= QUOTA_GAP_SECS);
        if previous.is_none() {
            self.quota_since = None;
        }
        Some(previous)
    }

    fn clear_quota_episode(&mut self) {
        self.quota_since = None;
        self.episode.latched = false;
        self.pending = None;
    }

    fn quota_due(&mut self, observed: i64, at: Instant, rule: &AlertRule) -> bool {
        let since = *self.quota_since.get_or_insert(observed);
        if self.episode.latched
            || observed - since < rule.duration_secs as i64
            || self.episode.last_notice.is_some_and(|last| {
                at.saturating_duration_since(last) < Duration::from_secs(rule.cooldown_secs)
            })
        {
            return false;
        }
        self.episode.latched = true;
        self.episode.last_notice = Some(at);
        true
    }
    fn observe_quota(
        &mut self,
        point: QuotaPoint,
        recovery: Option<f64>,
        at: Instant,
        rule: &AlertRule,
    ) -> Option<bool> {
        let Some(last) = self.advance_quota(point, at) else {
            if self.quota_interrupted {
                self.episode.latched = false;
            }
            return None;
        };
        let interrupted = std::mem::take(&mut self.quota_interrupted);
        if last.is_none()
            || self.pending.as_ref().is_some_and(|event| {
                event.reset_at != point.reset_at
                    || (!event.is_reset && recovery.is_some_and(|limit| point.remaining <= limit))
            })
        {
            self.clear_quota_episode();
        }
        if let Some(last) = last {
            let reset = last.reset_at > 0
                && point.reset_at > last.reset_at
                && point.observed >= last.reset_at;
            let recovered = !interrupted
                && last.reset_at == point.reset_at
                && recovery.is_some_and(|limit| last.remaining <= limit && point.remaining > limit);
            if reset || recovered {
                self.clear_quota_episode();
                self.pending = Some(QuotaEvent {
                    reset_at: point.reset_at,
                    is_reset: reset,
                });
            }
        }
        let is_reset = self.pending.as_ref()?.is_reset;
        self.quota_due(point.observed, at, rule).then_some(is_reset)
    }
}

fn fresh(now: Instant, at: Instant, max_age: Duration) -> bool {
    now.checked_duration_since(at)
        .is_some_and(|age| age <= max_age)
}

fn valid_percent(value: &f64) -> bool {
    (0.0..=100.0).contains(value)
}
fn valid_gpu_temp(value: &f64) -> bool {
    (5.0..=130.0).contains(value)
}

fn quota_point(quota: &Quota, now: i64) -> Option<QuotaPoint> {
    let age = now.checked_sub(quota.observed)?;
    if quota.observed <= 0 || !(0..=QUOTA_GAP_SECS).contains(&age) || !quota.valid(now) {
        return None;
    }
    Some(QuotaPoint {
        observed: quota.observed,
        reset_at: if quota.no_expiry { 0 } else { quota.resets_at },
        remaining: 100.0 - quota.used_percent?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn preferences_default_off_and_partial_json_keeps_preset() {
        let defaults = AlertPrefs::default();
        assert!(AlertKind::ALL
            .iter()
            .all(|&kind| !defaults.rule(kind).enabled));
        assert!(!defaults.needs_ai() && !defaults.needs_monitor() && !defaults.needs_network());
        let prefs: AlertPrefs = serde_json::from_str(r#"{"CpuLoad":{"Enabled":true},"AiDailyTokens":{"Enabled":true,"Threshold":1.6,"DurationSecs":999999}}"#).unwrap();
        assert_eq!(prefs.rule(CpuLoad).threshold, 95.0);
        assert_eq!(prefs.rule(CpuLoad).duration_secs, 60);
        assert_eq!(prefs.rule(AiDailyTokens).threshold, 2.0);
        assert_eq!(
            prefs.rule(AiDailyTokens).duration_secs,
            AlertPrefs::MAX_DURATION_SECS
        );
        assert!(prefs.needs_monitor() && prefs.needs_ai() && !prefs.needs_network());
        let serialized = serde_json::to_string(&prefs).unwrap();
        assert!(serialized.contains("\"CooldownSecs\""));
        let config: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        for kind in AlertKind::ALL {
            assert!(config.get(kind.config_key()).is_some());
        }
        assert_eq!(prefs, serde_json::from_str(&serialized).unwrap());
    }

    #[test]
    fn threshold_requires_fresh_sustained_samples_and_recovery_then_cooldown() {
        let start = Instant::now();
        let rule = AlertRule {
            duration_secs: 10,
            cooldown_secs: 30,
            ..CpuLoad.default_rule()
        };
        let mut episode = Episode::default();
        assert!(!episode.observe(true, start, secs(15), &rule));
        assert!(!episode.observe(true, start, secs(15), &rule));
        episode.missing();
        assert!(!episode.observe(true, start + secs(10), secs(15), &rule));
        assert!(episode.observe(true, start + secs(20), secs(15), &rule));
        episode.missing();
        assert!(!episode.observe(true, start + secs(30), secs(15), &rule));
        assert!(!episode.observe(true, start + secs(40), secs(15), &rule));
        assert!(!episode.observe(false, start + secs(41), secs(15), &rule));
        assert!(!episode.observe(true, start + secs(42), secs(15), &rule));
        assert!(!episode.observe(true, start + secs(49), secs(15), &rule));
        assert!(episode.observe(true, start + secs(52), secs(15), &rule));
        assert!(!episode.observe(true, start + secs(200), secs(15), &rule));
    }

    #[test]
    fn volume_rule_uses_gib_independent_drive_states_and_distinct_scans() {
        let start = Instant::now();
        let mut alerts = Alerts::default();
        let mut rules = AlertPrefs::default();
        rules.rule_mut(DiskFree).enabled = true;
        let drive = |name: &str, total: u64, used: u64| VolumeInfo {
            name: name.into(),
            volume_id: format!("test-{name}"),
            sampled_at: start,
            total: total << 30,
            used: used << 30,
            label: None,
            file_system: None,
            is_system: false,
            disk_numbers: Vec::new(),
        };
        let mut volumes = [
            drive("C:", 200, 185),
            drive("D:", 50, 45),
            drive("E:", 100, 100),
            drive("F:", 10, 11),
        ];
        let mut notices = Vec::new();
        alerts.check_volumes(&rules, &volumes, start, &mut notices);
        alerts.check_volumes(&rules, &volumes, start + secs(30), &mut notices);
        assert!(notices.is_empty());
        for volume in &mut volumes {
            volume.sampled_at = start + secs(30);
        }
        alerts.check_volumes(&rules, &volumes, start + secs(30), &mut notices);
        assert_eq!(notices.len(), 2);
        assert!(notices[0].body.contains("D:：5.0 GB"));
        assert!(notices[1].body.contains("E:：0.0 GB"));
    }

    #[test]
    fn new_volume_at_same_letter_does_not_inherit_previous_alert() {
        let mut prefs = Prefs::default();
        let rule = prefs.alerts.rule_mut(DiskFree);
        rule.enabled = true;
        rule.duration_secs = 0;
        let day = Local::now().date_naive();
        let mut engine = Alerts::default();
        let mut notices = Vec::new();
        let start = Instant::now();
        for (offset, id, letter) in [
            (0, "first", "D:"),
            (10, "first", "E:"),
            (20, "", ""),
            (30, "second", "D:"),
        ] {
            let now = start + secs(offset);
            engine.prepare(&prefs, day);
            if !id.is_empty() {
                let drive = VolumeInfo {
                    name: letter.into(),
                    volume_id: id.into(),
                    sampled_at: now,
                    total: 100 << 30,
                    used: 99 << 30,
                    label: None,
                    file_system: None,
                    is_system: false,
                    disk_numbers: vec![],
                };
                engine.check_volumes(&prefs.alerts, &[drive], now, &mut notices);
            }
            engine.finish(now);
        }
        assert_eq!(notices.len(), 2);
        assert!(!engine.is_current(&notices[0].id));
        assert!(engine.is_current(&notices[1].id));
    }

    #[test]
    fn latency_threshold_respects_probe_limit() {
        let rules: AlertPrefs =
            serde_json::from_str(r#"{"NetworkLatency":{"Threshold":10000}}"#).unwrap();
        assert_eq!(
            rules.rule(NetworkLatency).threshold,
            crate::monitor::network::MAX_LATENCY_MS as f64
        );
    }

    #[test]
    fn preferences_restore_cost_and_gateway_presets() {
        let prefs: AlertPrefs = serde_json::from_str(
            r#"{"AiDailyCost":{"Enabled":true},"AiGatewayUnavailable":{"Enabled":true}}"#,
        )
        .unwrap();
        let cost = prefs.rule(AiDailyCost);
        assert!(cost.enabled);
        assert_eq!(cost.threshold, 5.0);
        assert_eq!(cost.duration_secs, 0);
        assert_eq!(cost.cooldown_secs, 3600);
        let gateway = prefs.rule(AiGatewayUnavailable);
        assert!(gateway.enabled);
        assert_eq!(gateway.duration_secs, 120);
        assert_eq!(gateway.cooldown_secs, 900);
        assert!(AiGatewayUnavailable.threshold().is_none());
        assert!(prefs.needs_ai() && !prefs.needs_monitor());
        let serialized = serde_json::to_string(&prefs).unwrap();
        assert_eq!(prefs, serde_json::from_str(&serialized).unwrap());
    }

    #[test]
    fn quota_recovery_and_rollover_need_real_observations() {
        let at = Instant::now();
        let mut state = State::default();
        let rule = AlertRule {
            duration_secs: 20,
            cooldown_secs: 0,
            ..AiQuotaReset.default_rule()
        };
        let low = QuotaPoint {
            observed: 1000,
            reset_at: 1100,
            remaining: 5.0,
        };
        let healthy = QuotaPoint {
            observed: 1020,
            remaining: 30.0,
            ..low
        };
        assert_eq!(state.observe_quota(low, Some(10.0), at, &rule), None);
        assert_eq!(
            state.observe_quota(healthy, Some(10.0), at + secs(20), &rule),
            None
        );
        assert_eq!(
            state.observe_quota(healthy, Some(10.0), at + secs(40), &rule),
            None
        );
        assert_eq!(
            state.observe_quota(
                QuotaPoint {
                    observed: 1040,
                    ..healthy
                },
                Some(10.0),
                at + secs(40),
                &rule
            ),
            Some(false)
        );
        let rollover = QuotaPoint {
            observed: 1105,
            reset_at: 1200,
            ..healthy
        };
        assert_eq!(
            state.observe_quota(rollover, Some(10.0), at + secs(105), &rule),
            None
        );
        assert_eq!(
            state.observe_quota(
                QuotaPoint {
                    observed: 1125,
                    ..rollover
                },
                Some(10.0),
                at + secs(125),
                &rule
            ),
            Some(true)
        );
    }

    #[test]
    fn quota_duration_uses_provider_time_and_breaks_on_missing_refresh_or_period() {
        let at = Instant::now();
        let mut alerts = Alerts::default();
        let mut prefs = Prefs::default();
        let rule = prefs.alerts.rule_mut(AiShortQuota);
        rule.enabled = true;
        rule.duration_secs = 30;
        rule.cooldown_secs = 0;
        let day = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        let mut service = Service {
            name: "Codex".into(),
            limits: vec![Quota {
                used_percent: Some(99.0),
                window_minutes: 300,
                ..Quota::default()
            }],
            ..Service::default()
        };
        let mut notices = Vec::new();
        for (observed, offset, reset, total) in [
            (1000, 0, 1450, 0),
            (1001, 30, 1450, 0),  // 30 local seconds, only 1 provider second.
            (1001, 60, 1450, 0),  // Re-reading the cache proves nothing.
            (1211, 90, 1450, 0),  // 210s source gap even though local polls are close.
            (1331, 120, 1450, 1), // 120s source cadence stays continuous.
            (1451, 150, 1800, 1), // New quota period starts its own duration.
            (0, 180, 1800, 1),    // Invalid observation breaks the new period's streak.
            (1571, 210, 1800, 1),
            (1691, 240, 1800, 2),
        ] {
            service.limits[0].observed = observed;
            service.limits[0].resets_at = reset;
            let polled = at + secs(offset);
            alerts.prepare(&prefs, day);
            alerts.check_quotas(
                &prefs.alerts,
                std::slice::from_ref(&service),
                observed.max(1),
                polled,
                &mut notices,
            );
            alerts.finish(polled);
            assert_eq!(notices.len(), total, "observation {observed}");
        }
    }

    #[test]
    fn quota_recovery_uses_provider_duration_but_monotonic_cooldown() {
        let at = Instant::now();
        let mut state = State::default();
        let rule = AlertRule {
            duration_secs: 30,
            cooldown_secs: 60,
            ..AiQuotaReset.default_rule()
        };
        for (observed, offset, remaining, expected) in [
            (1000, 0, 1.0, None),
            (1001, 30, 50.0, None),
            (1002, 60, 50.0, None),
            (1122, 90, 50.0, Some(false)),
            (1242, 95, 1.0, None),
            (1362, 100, 50.0, None),
            (1482, 120, 50.0, None), // Source time cannot expire cooldown.
            (1602, 150, 50.0, Some(false)),
            (1722, 180, 1.0, None),
            (1842, 210, 50.0, None),
            (2052, 240, 50.0, None), // A gap cancels the pending recovery.
            (2172, 270, 50.0, None),
        ] {
            let point = QuotaPoint {
                observed,
                reset_at: 3000,
                remaining,
            };
            assert_eq!(
                state.observe_quota(point, Some(10.0), at + secs(offset), &rule),
                expected,
                "observation {observed}"
            );
        }
    }

    #[test]
    fn quota_alerts_reject_expired_invalid_and_duplicate_samples() {
        let at = Instant::now();
        let mut alerts = Alerts::default();
        let mut rules = AlertPrefs::default();
        let rule = rules.rule_mut(AiShortQuota);
        rule.enabled = true;
        rule.duration_secs = 20;
        let quota = Quota {
            used_percent: Some(98.0),
            observed: 1000,
            resets_at: 1200,
            window_minutes: 300,
            ..Quota::default()
        };
        assert!(quota_point(&quota, 1200).is_none());
        assert!(quota_point(
            &Quota {
                observed: 0,
                ..quota.clone()
            },
            1000
        )
        .is_none());
        assert!(quota_point(
            &Quota {
                used_percent: Some(f64::NAN),
                ..quota.clone()
            },
            1000
        )
        .is_none());
        assert!(quota_point(
            &Quota {
                resets_at: 21_000,
                ..quota.clone()
            },
            20_000
        )
        .is_none());
        let mut service = Service {
            name: "Codex".into(),
            limits: vec![quota],
            ..Service::default()
        };
        let mut notices = Vec::new();
        alerts.check_quotas(
            &rules,
            std::slice::from_ref(&service),
            1000,
            at,
            &mut notices,
        );
        alerts.check_quotas(
            &rules,
            std::slice::from_ref(&service),
            1020,
            at + secs(20),
            &mut notices,
        );
        assert!(notices.is_empty());
        service.limits[0].observed = 1030;
        alerts.check_quotas(
            &rules,
            std::slice::from_ref(&service),
            1030,
            at + secs(30),
            &mut notices,
        );
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].key, "ai:CODEX:300:1");
    }

    #[test]
    fn quota_alert_route_renumbers_when_an_earlier_window_expires() {
        let at = Instant::now();
        let mut alerts = Alerts::default();
        let mut rules = AlertPrefs::default();
        rules.rule_mut(AiShortQuota).enabled = true;
        let first = Quota {
            used_percent: Some(98.0),
            observed: 1000,
            resets_at: 1010,
            window_minutes: 300,
            ..Quota::default()
        };
        let mut service = Service {
            name: "Claude".into(),
            limits: vec![
                first.clone(),
                Quota {
                    used_percent: Some(50.0),
                    resets_at: 1200,
                    ..first
                },
            ],
            ..Service::default()
        };
        let mut notices = Vec::new();
        alerts.check_quotas(
            &rules,
            std::slice::from_ref(&service),
            1000,
            at,
            &mut notices,
        );
        assert_eq!(notices.len(), 1);
        service.limits[1].used_percent = Some(98.0);
        service.limits[1].observed = 1010;
        alerts.check_quotas(
            &rules,
            std::slice::from_ref(&service),
            1010,
            at + secs(10),
            &mut notices,
        );
        assert_eq!(notices.len(), 2);
        assert_eq!(notices[1].key, "ai:CLAUDE:300:1");
    }

    #[test]
    fn quota_history_survives_route_change_and_removal_of_a_same_length_sibling() {
        let at = Instant::now();
        let mut alerts = Alerts::default();
        let mut rules = AlertPrefs::default();
        let rule = rules.rule_mut(AiShortQuota);
        rule.enabled = true;
        rule.duration_secs = 20;
        let mut service = Service {
            name: "Codex".into(),
            alert_account_id: Some("account-1".into()),
            limits: vec![
                Quota {
                    label: Some("5 hours".into()),
                    used_percent: Some(0.0),
                    observed: 1000,
                    resets_at: 1010,
                    window_minutes: 300,
                    ..Quota::default()
                },
                Quota {
                    label: Some("5h".into()),
                    used_percent: Some(98.0),
                    observed: 1000,
                    window_minutes: 300,
                    no_expiry: true,
                    ..Quota::default()
                },
            ],
            ..Service::default()
        };
        let mut notices = Vec::new();
        alerts.check_quotas(
            &rules,
            std::slice::from_ref(&service),
            1000,
            at,
            &mut notices,
        );
        assert!(notices.is_empty());
        service.name = "Codex #2".into();
        service.key_name = Some("Codex@account-1".into());
        service.limits.remove(0);
        service.limits[0].observed = 1030;
        alerts.check_quotas(
            &rules,
            std::slice::from_ref(&service),
            1030,
            at + secs(30),
            &mut notices,
        );
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].key, "ai:CODEX@ACCOUNT-1:300:1");
        service.alert_account_id = Some("account-2".into());
        service.key_name = Some("Codex@account-2".into());
        service.limits[0].observed = 1060;
        alerts.check_quotas(
            &rules,
            std::slice::from_ref(&service),
            1060,
            at + secs(60),
            &mut notices,
        );
        assert_eq!(notices.len(), 1);
    }

    #[test]
    fn quota_alerts_keep_same_second_accounts_separate_and_follow_current_route() {
        let at = Instant::now();
        let mut rules = AlertPrefs::default();
        rules.rule_mut(AiShortQuota).enabled = true;
        rules.rule_mut(AiQuotaReset).enabled = true;
        let mut warnings = Vec::new();
        for (healthy_id, low_id, ambiguous) in [
            (
                r#""user":"alice@example.com","name":"one","#,
                r#""user":"alice@example.com","name":"two","#,
                false,
            ),
            (
                r#""user":" ","name":"alice@example.com","#,
                r#""user":"","name":"bob@example.com","#,
                false,
            ),
            (
                r#""user":"alice@example.com","name":"one","#,
                r#""user":"alice@example.com","name":"one","#,
                true,
            ),
            ("", "", true),
        ] {
            let row = |identity: &str, remaining, observed| {
                format!(
                    r#"{{"provider":"codex",{identity}"readAt":"{observed}","windows":[{{"name":"5h","remaining":{remaining}}}]}}"#
                )
            };
            let parse = |first: String, second: String, warnings: &mut Vec<String>| {
                crate::ai::magpie::parse_quotas(
                    &format!(r#"{{"data":[{first},{second}]}}"#),
                    warnings,
                )
                .unwrap()
            };
            let mut alerts = Alerts::default();
            let mut notices = Vec::new();
            let mut expected = None;
            for (reload, reverse, observed) in [(0, false, 1000), (1, true, 1000), (2, false, 1120)]
            {
                let healthy = row(healthy_id, 61, observed);
                let low = row(low_id, 1, observed);
                let services = if reverse {
                    parse(low, healthy, &mut warnings)
                } else {
                    parse(healthy, low, &mut warnings)
                };
                let low_service = services
                    .iter()
                    .find(|s| s.limits[0].used_percent == Some(99.0))
                    .unwrap();
                let route = format!("{}:300:1", low_service.route());
                assert!(!route.contains("example.com"));
                alerts.check_quotas(
                    &rules,
                    &services,
                    observed,
                    at + secs(reload * 30),
                    &mut notices,
                );
                assert_eq!(notices.len(), 1);
                assert!(notices[0].body.contains("1.0 %"));
                assert_eq!(alerts.quota_route(&notices[0].id), Some(route.as_str()));
                if reload == 0 {
                    assert_eq!(notices[0].key, route);
                    expected = Some(route);
                } else if !ambiguous {
                    assert_eq!(expected.as_ref(), Some(&route));
                }
            }
        }
    }

    #[test]
    fn identical_windows_reordering_updates_route_without_false_recovery() {
        let mut rules = AlertPrefs::default();
        rules.rule_mut(AiShortQuota).enabled = true;
        rules.rule_mut(AiQuotaReset).enabled = true;
        let mut alerts = Alerts::default();
        let mut notices = Vec::new();
        let at = Instant::now();
        let mut service = Service {
            name: "Codex".into(),
            limits: [30.0, 99.0]
                .map(|used| Quota {
                    window_minutes: 300,
                    label: Some("5h".into()),
                    used_percent: Some(used),
                    no_expiry: true,
                    observed: 1000,
                    ..Default::default()
                })
                .to_vec(),
            ..Default::default()
        };
        alerts.check_quotas(
            &rules,
            std::slice::from_ref(&service),
            1000,
            at,
            &mut notices,
        );
        assert_eq!(notices[0].key, "ai:CODEX:300:2");
        service.limits.reverse();
        for q in &mut service.limits {
            q.observed += 30;
        }
        alerts.check_quotas(&rules, &[service], 1030, at + secs(30), &mut notices);
        assert_eq!(notices.len(), 1);
        assert_eq!(alerts.quota_route(&notices[0].id), Some("ai:CODEX:300:1"));
    }

    #[test]
    fn daily_alerts_use_gateway_totals_and_omit_all_unpriced_cost() {
        let at = Instant::now();
        let mut alerts = Alerts::default();
        let mut rules = AlertPrefs::default();
        rules.rule_mut(AiDailyTokens).enabled = true;
        rules.rule_mut(AiDailyCost).enabled = true;
        let mut usage: GatewayUsage = serde_json::from_str(
            r#"{"period":"7d","input":750000,"output":250000,"cache_read":500000,
                "cache_write":100000,"calls":3,"cost":5.25,"unpriced":3}"#,
        )
        .unwrap();
        let mut notices = Vec::new();
        alerts.check_daily_usage(&rules, &usage, at, &mut notices);
        assert!(notices.is_empty());
        usage.period = Some("today".into());
        alerts.check_daily_usage(&rules, &usage, at, &mut notices);
        alerts.check_daily_usage(&rules, &usage, at, &mut notices);
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].key, AI_OVERVIEW_ROUTE);
        assert!(notices[0].body.contains("1000000 Token"));
        usage.unpriced = Some(2);
        alerts.check_daily_usage(&rules, &usage, at + secs(30), &mut notices);
        assert_eq!(notices.len(), 2);
        assert_eq!(notices[1].key, AI_OVERVIEW_ROUTE);
        assert!(notices[1].body.contains("5.25 USD"));
    }

    #[test]
    fn daily_alerts_rearm_on_new_local_day_without_reusing_previous_sample() {
        let at = Instant::now();
        let today = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        let yesterday = today.pred_opt().unwrap();
        let mut alerts = Alerts::default();
        let mut prefs = Prefs::default();
        for kind in [AiDailyTokens, AiDailyCost] {
            let rule = prefs.alerts.rule_mut(kind);
            rule.enabled = true;
            rule.cooldown_secs = 0;
        }
        let usage = GatewayUsage {
            requested_day: Some(yesterday),
            period: Some("today".into()),
            input: Some(1_000_000),
            output: Some(0),
            cost: Some(6.0),
            ..Default::default()
        };
        let mut notices = Vec::new();
        let mut ai = AiModule::new();
        ai.today = Some(usage);
        alerts.prepare(&prefs, yesterday);
        alerts.check_ai(&prefs.alerts, &ai, yesterday, 1000, at, &mut notices);
        assert_eq!(notices.len(), 2);
        alerts.prepare(&prefs, today);
        alerts.check_ai(&prefs.alerts, &ai, today, 1001, at, &mut notices);
        assert_eq!(notices.len(), 2);

        // Poll starts before midnight, but the quota request ends and today is fetched after it.
        let day = std::cell::Cell::new(yesterday);
        let snapshot = crate::ai::magpie::read_with(
            |url| {
                if url.ends_with("/quotas") {
                    day.set(today);
                    Err("no quota".into())
                } else if url.ends_with("period=today") {
                    Ok(r#"{"period":"today","input":1000000,"output":0,"cost":6}"#.into())
                } else {
                    Err("no weekly usage".into())
                }
            },
            || day.get(),
        );
        ai.today = snapshot.today;
        alerts.check_ai(&prefs.alerts, &ai, today, 1002, at + secs(30), &mut notices);
        assert_eq!(notices.len(), 4);
    }

    #[test]
    fn missing_usage_interrupts_duration_without_rearming_a_notified_episode() {
        let at = Instant::now();
        let mut alerts = Alerts::default();
        let mut prefs = Prefs::default();
        let rule = prefs.alerts.rule_mut(AiDailyTokens);
        rule.enabled = true;
        rule.duration_secs = 60;
        rule.cooldown_secs = 0;
        let usage = GatewayUsage {
            period: Some("today".into()),
            input: Some(1_000_000),
            output: Some(0),
            ..Default::default()
        };
        let day = Local::now().date_naive();
        let mut notices = Vec::new();
        for (offset, valid, total) in [
            (0, true, 0),
            (30, false, 0),
            (60, true, 0),
            (60, true, 0),
            (120, true, 1),
            (150, false, 1),
            (180, true, 1),
            (240, true, 1),
        ] {
            let sampled_at = at + secs(offset);
            alerts.prepare(&prefs, day);
            if valid {
                alerts.check_daily_usage(&prefs.alerts, &usage, sampled_at, &mut notices);
            }
            alerts.finish(sampled_at);
            assert_eq!(notices.len(), total);
        }
    }

    #[test]
    fn gateway_usage_success_prevents_quota_failure_from_looking_offline() {
        let at = Instant::now();
        let day = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        let mut alerts = Alerts::default();
        let mut rules = AlertPrefs::default();
        let rule = rules.rule_mut(AiGatewayUnavailable);
        rule.enabled = true;
        rule.duration_secs = 0;
        let mut ai = AiModule::new();
        let mut notices = Vec::new();
        ai.today = Some(GatewayUsage {
            requested_day: Some(day),
            ..Default::default()
        });
        alerts.check_ai(&rules, &ai, day, 1000, at, &mut notices);
        ai.week = ai.today.take();
        alerts.check_ai(&rules, &ai, day, 1030, at + secs(30), &mut notices);
        assert!(notices.is_empty());
        ai.week = None;
        alerts.check_ai(&rules, &ai, day, 1060, at + secs(60), &mut notices);
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].id, (AiGatewayUnavailable, String::new()));
    }

    #[test]
    fn gateway_requires_sustained_distinct_failed_polls_and_honors_cooldown() {
        let at = Instant::now();
        let mut alerts = Alerts::default();
        let mut rules = AlertPrefs::default();
        rules.rule_mut(AiGatewayUnavailable).enabled = true;
        let mut notices = Vec::new();
        for (offset, connected, total) in [
            (0, false, 0),
            (0, false, 0),
            (60, false, 0),
            (180, false, 0), // Gap is not proof of an outage.
            (240, false, 0),
            (300, false, 1),
            (330, true, 1),
            (360, false, 1),
            (420, false, 1),
            (480, false, 1), // Sustained but still cooling down.
        ] {
            alerts.check_gateway(&rules, connected, at + secs(offset), &mut notices);
            assert_eq!(notices.len(), total);
        }
        for offset in (540..=1200).step_by(60) {
            alerts.check_gateway(&rules, false, at + secs(offset), &mut notices);
        }
        assert_eq!(notices.len(), 2);
        assert!(notices.iter().all(|notice| notice.key == AI_OVERVIEW_ROUTE));
    }
}
