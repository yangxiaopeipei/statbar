use super::{valid_target, Prefs, SERVICES};
use crate::monitor::network::Service;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::net::Ipv6Addr;

pub const MAX_CUSTOM_SERVICES: usize = 10;
pub const SERVICE_URL_MAX: usize = 1024;
pub const SERVICE_NAME_MAX: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CustomService {
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub enabled: bool,
}

#[derive(Clone, Copy)]
pub enum ServiceItem<'a> {
    Preset(&'static Service),
    Custom(&'a CustomService),
}

impl<'a> ServiceItem<'a> {
    pub fn key(self) -> &'a str {
        match self {
            Self::Preset(s) => s.id,
            Self::Custom(s) => &s.url,
        }
    }

    pub fn enabled(self, prefs: &Prefs) -> bool {
        match self {
            Self::Preset(s) => prefs.service_enabled(s.id),
            Self::Custom(s) => s.enabled,
        }
    }
}

pub fn normalize_service_name(input: &str) -> Result<String, &'static str> {
    let name = input.trim();
    if name.chars().any(char::is_control) {
        return Err("显示名称不能包含控制字符。");
    }
    if name.chars().count() > SERVICE_NAME_MAX {
        return Err("显示名称最多 64 个字符。");
    }
    Ok(name.to_owned())
}

const BAD_HOST: &str = "请输入有效的 IP 或英文域名。";
const BAD_PORT: &str = "端口应为 1 到 65535 之间的整数。";
const TOO_LONG: &str = "地址过长，请缩短后重试。";

/// Canonical URLs double as probe keys. Keep paths case-sensitive.
pub fn normalize_service_url(input: &str) -> Result<String, &'static str> {
    if input.len() > SERVICE_URL_MAX {
        return Err(TOO_LONG);
    }
    let input = input.trim_matches(' ');
    if input.is_empty() {
        return Err("请输入测速地址。");
    }
    if input.chars().any(|c| c.is_whitespace() || c.is_control()) || input.contains('\\') {
        return Err("地址不能包含空白或反斜杠。");
    }
    if input.contains(['?', '#']) {
        return Err("请移除查询参数和片段。");
    }
    let (scheme, rest, default_port) = match input.split_once("://") {
        None => ("https", input, 443),
        Some((protocol, rest)) if protocol.eq_ignore_ascii_case("https") => ("https", rest, 443),
        Some((protocol, rest)) if protocol.eq_ignore_ascii_case("http") => ("http", rest, 80),
        _ => return Err("仅支持 HTTP 或 HTTPS 地址。"),
    };
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    if authority.contains('@') {
        return Err("地址不能包含账号或密码。");
    }
    if path.contains(['<', '>', '"', '{', '}', '|', '^', '`'])
        || path.split('%').skip(1).any(|tail| {
            !tail
                .get(..2)
                .is_some_and(|pair| pair.bytes().all(|b| b.is_ascii_hexdigit()))
        })
    {
        return Err("路径包含无效字符或编码。");
    }
    let (host, port) = if let Some(ip) = authority.strip_prefix('[') {
        let (ip, suffix) = ip.split_once(']').ok_or(BAD_HOST)?;
        let port = if suffix.is_empty() {
            None
        } else {
            Some(suffix.strip_prefix(':').ok_or(BAD_PORT)?)
        };
        (ip, port)
    } else if authority.matches(':').count() > 1 {
        (authority, None)
    } else {
        authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)))
    };
    if !valid_target(host) {
        return Err(BAD_HOST);
    }
    let host = if authority.starts_with('[') || host.contains(':') {
        format!("[{}]", host.parse::<Ipv6Addr>().map_err(|_| BAD_HOST)?)
    } else {
        host.trim_end_matches('.').to_ascii_lowercase()
    };
    let mut url = format!("{scheme}://{host}");
    if let Some(port) = port {
        if !port.bytes().all(|b| b.is_ascii_digit()) {
            return Err(BAD_PORT);
        }
        let port = port
            .parse::<u16>()
            .ok()
            .filter(|&n| n != 0)
            .ok_or(BAD_PORT)?;
        if port != default_port {
            url.push_str(&format!(":{port}"));
        }
    }
    url.push('/');
    url.push_str(path);
    if url.len() > SERVICE_URL_MAX {
        return Err(TOO_LONG);
    }
    Ok(url)
}

impl Prefs {
    /// Retain disabled rows so toggling a service never changes its position.
    pub fn ordered_services(&self) -> Vec<ServiceItem<'_>> {
        let mut items: Vec<_> = SERVICES
            .iter()
            .map(ServiceItem::Preset)
            .chain(self.custom_services.iter().map(ServiceItem::Custom))
            .collect();
        // Place saved rows first, leaving new services in their original relative order.
        let mut next = 0;
        for key in &self.service_order {
            let remaining = &mut items[next..];
            if let Some(i) = remaining.iter().position(|item| item.key() == key) {
                remaining[..=i].rotate_right(1);
                next += 1;
            }
        }
        items
    }

    pub fn move_service(&mut self, key: &str, target: &str, after: bool) -> bool {
        let mut items = self.ordered_services();
        let (Some(from), Some(to)) = (
            items.iter().position(|item| item.key() == key),
            items.iter().position(|item| item.key() == target),
        ) else {
            return false;
        };
        let insert = to + usize::from(after) - usize::from(from < to);
        if from == to || from == insert {
            return false;
        }
        let moved = items.remove(from);
        items.insert(insert, moved);
        self.service_order = items
            .into_iter()
            .map(|item| item.key().to_owned())
            .collect();
        true
    }

    pub fn replace_service_order_key(&mut self, old: &str, new: Option<&str>) {
        if let Some(new) = new {
            if let Some(key) = self.service_order.iter_mut().find(|k| k.as_str() == old) {
                *key = new.to_owned();
            }
        } else {
            self.service_order.retain(|key| key != old);
        }
    }

    pub fn validate_service_url(
        &self,
        input: &str,
        editing: Option<&str>,
    ) -> Result<String, &'static str> {
        let url = normalize_service_url(input)?;
        if let Some(host) = url
            .strip_prefix("https://")
            .and_then(|s| s.strip_suffix('/'))
        {
            if SERVICES.iter().any(|service| service.host == host) {
                return Err("预设中已有此地址，请开启对应服务。");
            }
        }
        if self
            .custom_services
            .iter()
            .any(|s| Some(s.url.as_str()) != editing && s.url == url)
        {
            return Err("此地址已在列表中。");
        }
        if editing.is_none() && self.custom_services.len() >= MAX_CUSTOM_SERVICES {
            return Err("最多可添加 10 个自定义地址。");
        }
        Ok(url)
    }

    /// Apply the same uniqueness rules on load as in the editor. First valid entry wins.
    pub(super) fn normalize_custom_services(&mut self) -> bool {
        let entries = std::mem::take(&mut self.custom_services);
        let original_len = entries.len();
        let mut invalid_name = false;
        for mut item in entries {
            if self.custom_services.len() == MAX_CUSTOM_SERVICES {
                break;
            }
            if let Ok(url) = self.validate_service_url(&item.url, None) {
                item.url = url;
                item.name = normalize_service_name(&item.name).unwrap_or_else(|_| {
                    invalid_name = true;
                    String::new()
                });
                self.custom_services.push(item);
            }
        }
        if !self.service_order.is_empty() {
            let mut known: std::collections::HashSet<_> = SERVICES
                .iter()
                .map(|s| s.id)
                .chain(self.custom_services.iter().map(|s| s.url.as_str()))
                .collect();
            self.service_order.retain(|key| known.remove(key.as_str()));
        }
        invalid_name || self.custom_services.len() != original_len
    }
}

/// A malformed service must not invalidate unrelated settings or implicitly enable requests.
pub(super) fn repair_entries(root: &mut Map<String, Value>) -> bool {
    let Some(field) = root.get_mut("CustomServices") else {
        return false;
    };
    let Some(entries) = field.as_array_mut() else {
        root.remove("CustomServices");
        return true;
    };
    let len = entries.len();
    let mut invalid_name = false;
    entries.retain_mut(|item| {
        let Some(item) = item.as_object_mut() else {
            return false;
        };
        if item.get("Name").is_some_and(|name| !name.is_string()) {
            item.remove("Name");
            invalid_name = true;
        }
        item.get("Url").is_some_and(Value::is_string)
            && item.get("Enabled").is_some_and(Value::is_boolean)
    });
    invalid_name || entries.len() != len
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::decode_settings;

    fn keys(prefs: &Prefs) -> Vec<&str> {
        prefs
            .ordered_services()
            .into_iter()
            .map(ServiceItem::key)
            .collect()
    }

    #[test]
    fn mixed_service_order_survives_toggles_edits_and_reload() {
        let (mut prefs, invalid) = decode_settings(
            br#"{
            "NetworkServices":["google"],
            "CustomServices":[{"Url":"one.test","Enabled":true},{"Url":"two.test","Enabled":false}]
        }"#,
        )
        .unwrap();
        assert_eq!(invalid.count, 0);
        let one = "https://one.test/";
        let two = "https://two.test/";
        let default: Vec<_> = SERVICES.iter().map(|s| s.id).chain([one, two]).collect();
        assert_eq!(keys(&prefs), default);
        assert!(!prefs.move_service("github", "google", true));
        assert!(!prefs.move_service("google", "github", false));
        assert!(!prefs.move_service("google", "google", true));
        assert!(!prefs.move_service("missing", "google", false));
        assert!(prefs.move_service(two, "google", false));
        assert!(prefs.move_service("google", one, true));
        prefs.custom_services[1].enabled = true;
        prefs.toggle_service("google");
        let (mut prefs, invalid) = decode_settings(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(invalid.count, 0);
        assert_eq!(*keys(&prefs).last().unwrap(), "google");
        let enabled: Vec<_> = prefs
            .ordered_services()
            .into_iter()
            .filter(|s| s.enabled(&prefs))
            .map(ServiceItem::key)
            .collect();
        assert_eq!(enabled, [two, one]);

        let new = "https://two.test/status";
        prefs.replace_service_order_key(two, Some(new));
        prefs.custom_services[1].url = new.into();
        assert_eq!(keys(&prefs)[0], new);
        prefs.replace_service_order_key(new, None);
        let removed = prefs.custom_services.remove(1);
        assert!(!prefs.service_order.iter().any(|key| key == new));
        prefs.custom_services.push(removed);
        assert_eq!(*keys(&prefs).last().unwrap(), new);
    }

    #[test]
    fn invalid_or_partial_order_keeps_other_settings_and_appends_missing_services() {
        let (prefs, invalid) = decode_settings(
            br#"{
            "City":"Oslo","ServiceOrder":["github",42,"github","removed","https://one.test/"],
            "CustomServices":[{"Url":"ONE.test","Enabled":false}]
        }"#,
        )
        .unwrap();
        assert_eq!(invalid.summary(), "ServiceOrder");
        assert_eq!(prefs.city, "Oslo");
        assert_eq!(prefs.service_order, ["github", "https://one.test/"]);
        assert_eq!(&keys(&prefs)[..3], ["github", "https://one.test/", "google"]);
        assert_eq!(keys(&prefs).len(), SERVICES.len() + 1);
        assert!(!prefs.ordered_services().iter().any(|s| s.enabled(&prefs)));

        let (prefs, invalid) = decode_settings(br#"{"ServiceOrder":false,"Interval":1}"#).unwrap();
        assert_eq!(invalid.summary(), "ServiceOrder");
        assert_eq!(prefs.interval, 1);
        assert!(prefs.service_order.is_empty());
    }

    #[test]
    fn service_name_is_optional_single_line_and_counts_unicode_characters() {
        assert_eq!(normalize_service_name(" \t ").unwrap(), "");
        assert_eq!(normalize_service_name("　家里 NAS  ").unwrap(), "家里 NAS");
        let name = "🌐".repeat(SERVICE_NAME_MAX);
        assert_eq!(normalize_service_name(&name).unwrap(), name);
        assert!(normalize_service_name(&(name + "测")).is_err());
        for invalid in ["one\ntwo", "a\0b", "a\tb"] {
            assert!(normalize_service_name(invalid).is_err());
        }
    }

    #[test]
    fn canonicalizes_service_urls_preserving_the_requested_path() {
        for (input, expected) in [
            ("Example.Test.", "https://example.test/"),
            (
                "HTTPS://EXAMPLE.TEST:443/Health%20Check",
                "https://example.test/Health%20Check",
            ),
            ("http://localhost:80", "http://localhost/"),
            (
                "http://127.0.0.1:8080/status",
                "http://127.0.0.1:8080/status",
            ),
            ("example.test:8443/path/", "https://example.test:8443/path/"),
            ("2001:0DB8::1", "https://[2001:db8::1]/"),
            ("https://[::1]:8443/OK", "https://[::1]:8443/OK"),
        ] {
            assert_eq!(
                normalize_service_url(input).as_deref(),
                Ok(expected),
                "{input}"
            );
            assert_eq!(normalize_service_url(expected).as_deref(), Ok(expected));
        }
    }

    #[test]
    fn rejects_invalid_targets_and_private_url_components() {
        for input in [
            "",
            " ",
            "ftp://example.test/",
            "https://",
            "https:///path",
            "bad host",
            "user:pass@example.test",
            "https://user@example.test",
            "https://example.test?a=1",
            "example.test/#frag",
            "example.test\\path",
            "example.test/foo\nbar",
            "example.test/%2",
            "example.test:",
            "example.test:+80",
            "example.test:0",
            "example.test:65536",
            "https://[example.test]",
            "[::1]next",
            "::",
            "0.0.0.0",
            "1.2.3.999",
        ] {
            assert!(normalize_service_url(input).is_err(), "{input:?}");
        }
        let mut url = "https://test/".to_owned();
        url.push_str(&"x".repeat(SERVICE_URL_MAX - url.len()));
        assert_eq!(normalize_service_url(&url).as_deref(), Ok(url.as_str()));
        assert!(normalize_service_url(&(url + "x")).is_err());
    }

    #[test]
    fn custom_services_respect_duplicates_and_allow_edits_at_capacity() {
        let mut prefs = Prefs::default();
        assert!(prefs.validate_service_url("GITHUB.com:443/", None).is_err());
        assert!(prefs
            .validate_service_url("github.com/status", None)
            .is_ok());
        for i in 0..=MAX_CUSTOM_SERVICES {
            prefs.custom_services.push(CustomService {
                url: format!("https://test/{i}"),
                name: String::new(),
                enabled: false,
            });
        }
        assert!(prefs.normalize_custom_services());
        assert_eq!(prefs.custom_services.len(), MAX_CUSTOM_SERVICES);
        let editing = Some("https://test/0");
        assert!(prefs.validate_service_url("test/0", editing).is_ok());
        assert!(prefs.validate_service_url("test/1", editing).is_err());
        assert!(prefs.validate_service_url("test/new", None).is_err());
        assert!(prefs.validate_service_url("test/new", editing).is_ok());
    }
}
