use super::{toggle_vec, InvalidFields, Prefs};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub(super) struct PopupLayout {
    order: Vec<String>,
    hidden: Vec<String>,
    process_count: Option<usize>,
}

fn valid_process_count(count: u64) -> bool {
    matches!(count, 3 | 5 | 6 | 8 | 10)
}

pub(super) fn repair_layouts(root: &mut Map<String, Value>, invalid: &mut InvalidFields) {
    let Some(layouts) = root.get_mut("PopupLayouts") else {
        return;
    };
    let Some(layouts) = layouts.as_object_mut() else {
        root.remove("PopupLayouts");
        invalid.record("PopupLayouts".into());
        return;
    };
    layouts.retain(|key, value| {
        let Some(layout) = value.as_object_mut() else {
            invalid.record(format!("PopupLayouts.{key}"));
            return false;
        };
        layout.retain(|field, value| match field.as_str() {
            "Order" | "Hidden" => {
                let Some(cards) = value.as_array_mut() else {
                    invalid.record(format!("PopupLayouts.{key}.{field}"));
                    return false;
                };
                let mut i = 0;
                cards.retain(|card| {
                    let valid = card.is_string();
                    if !valid {
                        invalid.record(format!("PopupLayouts.{key}.{field}[{i}]"));
                    }
                    i += 1;
                    valid
                });
                true
            }
            "ProcessCount" => {
                let valid = value.is_null() || value.as_u64().is_some_and(valid_process_count);
                if !valid {
                    invalid.record(format!("PopupLayouts.{key}.{field}"));
                }
                valid
            }
            _ => true,
        });
        true
    });
}

// All AI services and the tray overview share one detail layout.
fn layout_key(key: &str) -> &str {
    if key.starts_with("ai:") {
        "ai:@overview"
    } else {
        key
    }
}

/// The first card is always present, even when loading an older or edited configuration.
pub fn popup_cards(key: &str) -> &'static [(&'static str, &'static str)] {
    match layout_key(key) {
        "system:CPU" => &[
            ("trend", "实时占用与趋势"),
            ("cores", "核心负载"),
            ("processes", "CPU 占用排行"),
            ("hardware", "处理器信息"),
        ],
        "system:MEM" => &[
            ("memory", "内存总览"),
            ("trend", "占用历史"),
            ("composition", "内存构成"),
            ("commit", "已提交内存"),
            ("processes", "内存占用排行"),
        ],
        "system:GPU" => &[
            ("trend", "实时占用与趋势"),
            ("vram", "显存使用"),
            ("engines", "图形引擎"),
            ("hardware", "显卡信息"),
        ],
        "system:DISK" => &[
            ("trend", "读写速度与趋势"),
            ("disks", "物理硬盘"),
            ("volumes", "磁盘分区"),
            ("processes", "磁盘读写排行"),
        ],
        "system:NET" => &[
            ("trend", "网速与趋势"),
            ("totals", "累计流量"),
            ("quality", "网络诊断"),
            ("interfaces", "网卡与地址"),
        ],
        "weather" => &[
            ("current", "当前天气"),
            ("hourly", "逐小时预报"),
            ("daily", "五日预报"),
        ],
        "power:pc" => &[
            ("battery", "电量总览"),
            ("devices", "外设电量"),
            ("watts", "电量或功耗历史"),
            ("capacity", "电源与电池详情"),
        ],
        "power:@all" => &[],
        k if k.starts_with("power:") => &[
            ("device", "设备电量"),
            ("info", "设备信息"),
        ],
        "ai:@overview" => &[
            ("account", "订阅账号"),
            ("summary", "Token 用量"),
            ("trend", "活动走势"),
            ("models", "模型用量"),
        ],
        _ => &[],
    }
}

impl Prefs {
    pub fn card_order(&self, key: &str) -> Vec<&'static str> {
        let mut order: Vec<_> = popup_cards(key).iter().map(|c| c.0).collect();
        if let Some(layout) = self.popup_layouts.get(layout_key(key)) {
            if let Some(rest) = order.get_mut(1..) {
                rest.sort_by_key(|id| {
                    layout
                        .order
                        .iter()
                        .position(|c| c == id)
                        .unwrap_or(usize::MAX)
                });
            }
        }
        order
    }

    pub fn card_visible(&self, key: &str, card: &str) -> bool {
        let Some(i) = popup_cards(key).iter().position(|c| c.0 == card) else {
            return false;
        };
        i == 0
            || !self
                .popup_layouts
                .get(layout_key(key))
                .is_some_and(|layout| layout.hidden.iter().any(|c| c == card))
    }

    pub fn toggle_card(&mut self, key: &str, card: &str) {
        if popup_cards(key).iter().skip(1).any(|c| c.0 == card) {
            let layout = self
                .popup_layouts
                .entry(layout_key(key).into())
                .or_default();
            toggle_vec(&mut layout.hidden, card);
        }
    }

    pub fn move_card(&mut self, key: &str, card: &str, target: &str, after: bool) {
        let mut order = self.card_order(key);
        let Some(from) = order.iter().position(|&id| id == card) else {
            return;
        };
        if from == 0 || card == target {
            return;
        }
        let moved = order.remove(from);
        let Some(to) = order.iter().position(|&id| id == target) else {
            return;
        };
        order.insert((to + usize::from(after)).max(1), moved);
        self.popup_layouts
            .entry(layout_key(key).into())
            .or_default()
            .order = order.into_iter().map(String::from).collect();
    }

    pub fn reset_cards(&mut self, key: &str) {
        self.popup_layouts.remove(layout_key(key));
    }

    pub const DEFAULT_PROCESS_COUNT: usize = 6;

    pub fn process_count(&self, key: &str) -> usize {
        self.popup_layouts
            .get(key)
            .and_then(|layout| layout.process_count)
            .filter(|&n| valid_process_count(n as u64))
            .unwrap_or(Self::DEFAULT_PROCESS_COUNT)
    }

    pub fn set_process_count(&mut self, key: &str, count: usize) {
        self.popup_layouts
            .entry(key.into())
            .or_default()
            .process_count = Some(count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_order_is_local_and_survives_save_without_touching_taskbar() {
        let mut p = Prefs::default();
        let key = "system:CPU";
        let metrics = p.metrics.clone();
        p.move_card(key, "hardware", "cores", false);
        p.toggle_card(key, "cores");
        p.set_process_count(key, 10);
        p.toggle_card(key, "trend");
        p.move_card(key, "trend", "cores", true);
        let mut p: Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(
            p.card_order(key),
            ["trend", "hardware", "cores", "processes"]
        );
        assert!(!p.card_visible(key, "cores"));
        assert!(p.card_visible(key, "trend"));
        assert_eq!(p.process_count(key), 10);
        assert_eq!(p.process_count("system:MEM"), 6);
        assert_eq!(p.metrics, metrics);
        assert!(p.item_order.is_empty());
        p.reset_cards(key);
        assert_eq!(
            p.card_order(key),
            ["trend", "cores", "processes", "hardware"]
        );
        assert!(p.card_visible(key, "cores"));
        assert_eq!(p.process_count(key), 6);
    }

    #[test]
    fn popup_layout_ignores_unknown_duplicate_or_invalid_saved_values() {
        let p: Prefs = serde_json::from_str(r#"{"PopupLayouts":{"system:MEM":{
            "Order":["trend","trend","removed","memory"],"Hidden":["memory"],"ProcessCount":1000}}}"#).unwrap();
        assert!(p.card_visible("system:MEM", "memory"));
        assert_eq!(
            p.card_order("system:MEM"),
            ["memory", "trend", "composition", "commit", "processes"]
        );
        assert_eq!(p.process_count("system:MEM"), 6);
    }

    #[test]
    fn invalid_popup_fields_preserve_usable_fields_and_other_layouts() {
        let (prefs, invalid) = super::super::decode_settings(br#"{
            "City":"Oslo",
            "PopupLayouts": {
                "system:CPU":{"Order":[null,"hardware",7,"cores"],"Hidden":["cores",false],"ProcessCount":-1},
                "system:MEM":{"Hidden":["commit"],"ProcessCount":"8"},
                "system:DISK":{"Order":true,"ProcessCount":10},
                "system:GPU":"bad layout"
            }
        }"#).unwrap();
        assert_eq!(invalid.count, 7);
        assert_eq!(prefs.city, "Oslo");
        assert_eq!(prefs.card_order("system:CPU"), ["trend", "hardware", "cores", "processes"]);
        assert!(!prefs.card_visible("system:CPU", "cores"));
        assert!(!prefs.card_visible("system:MEM", "commit"));
        assert_eq!(prefs.process_count("system:CPU"), 6);
        assert_eq!(prefs.process_count("system:MEM"), 6);
        assert_eq!(prefs.process_count("system:DISK"), 10);
        assert!(prefs.card_visible("system:GPU", "engines"));
    }

    #[test]
    fn quota_views_share_layout_but_peripherals_are_independent() {
        let mut p = Prefs::default();
        p.toggle_card("ai:account:300:1", "trend");
        p.toggle_card("power:mouse", "info");
        assert!(!p.card_visible("ai:@overview", "trend"));
        assert!(p.card_visible("power:keyboard", "info"));
        assert!(!p.card_visible("power:mouse", "info"));
        assert!(!p.card_visible("power:mouse", "processes"));
    }

    #[test]
    fn old_power_layouts_ignore_removed_cards() {
        let p: Prefs = serde_json::from_str(r#"{"PopupLayouts":{
            "power:pc":{"Order":["processes","capacity","watts"],"ProcessCount":8},
            "power:mouse":{"Order":["trend","info"]}
        }}"#).unwrap();
        assert_eq!(p.card_order("power:pc"), ["battery", "capacity", "watts", "devices"]);
        assert_eq!(p.card_order("power:mouse"), ["device", "info"]);
        assert!(!p.card_visible("power:pc", "processes"));
        assert!(!p.card_visible("power:mouse", "trend"));
        assert!(p.card_visible("system:CPU", "processes"));
    }
}
