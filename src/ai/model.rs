use std::time::{SystemTime, UNIX_EPOCH};

const MAX_VALID_TIMESTAMP: i64 = 253_402_300_799;

#[derive(Debug, Clone, Default)]
pub struct Quota {
    pub used_percent: Option<f64>,
    pub used_over_100: Option<f64>,
    pub window_minutes: i32,
    pub resets_at: i64,
    pub label: Option<String>,
    pub observed: i64,
    pub no_expiry: bool,
}

impl Quota {
    pub fn valid(&self, now: i64) -> bool {
        self.used_percent.is_some_and(|u| (0.0..=100.0).contains(&u))
            && (self.no_expiry || (self.resets_at > now && self.resets_at <= MAX_VALID_TIMESTAMP))
    }

    pub fn remaining_percent(&self) -> Option<f64> {
        self.used_percent.map(|u| (100.0 - u).clamp(0.0, 100.0))
    }

    pub fn display_used_percent(&self) -> Option<f64> {
        self.used_over_100.or(self.used_percent)
    }

    pub fn window_name(&self) -> String {
        match self.window_minutes {
            300 => "5 小时额度".into(),
            10080 => "周额度".into(),
            1440 => "日额度".into(),
            43200 => "月额度".into(),
            m if m > 0 && m % 1440 == 0 => format!("{} 天额度", m / 1440),
            m if m > 0 && m % 60 == 0 => format!("{} 小时额度", m / 60),
            m if m > 0 => format!("{m} 分钟额度"),
            _ => match self.label.as_deref() {
                Some("Free models") => "免费模型".into(),
                Some(label) if !label.is_empty() => label.into(),
                _ => "订阅额度".into(),
            },
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Service {
    pub provider: String,
    // The gateway filters on its original identifier, not the localized display name.
    pub usage_provider: String,
    pub name: String,
    pub alias: Option<String>,
    pub plan: Option<String>,
    pub balance: Option<String>,
    pub limits: Vec<Quota>,
    pub key_name: Option<String>,
    pub alert_account_id: Option<String>,
    pub ambiguous_alert_group: Option<String>,
    pub account: usize,
    pub user: Option<String>,
    pub until: i64,
    pub reset_count: Option<i32>,
    pub reset_until: i64,
}

impl Service {
    pub fn available(&self, now: i64) -> bool {
        self.balance.is_some() || self.limits.iter().any(|q| q.valid(now))
    }

    pub fn selection_id(&self) -> String {
        // The stable account ID survives a change between one and several accounts.
        self.alert_account_id.clone().unwrap_or_else(|| self.route())
    }

    pub fn route(&self) -> String {
        let key = self.key_name.as_deref().unwrap_or(&self.name);
        format!("ai:{}", key.to_ascii_uppercase())
    }

    pub fn provider_name(&self) -> &str {
        if !self.provider.is_empty() {
            &self.provider
        } else if self.account > 0 {
            self.name.split_once(" #").map_or(self.name.as_str(), |(p, _)| p)
        } else {
            &self.name
        }
    }

    pub fn display_name(&self) -> &str {
        self.alias
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.name)
    }
}

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
