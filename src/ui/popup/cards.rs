use super::*;

/// One layout for window measurement, drawing and hit testing, including variable-height cards.
pub(super) struct BodyLayout {
    pub height: f32,
    offsets: Vec<(&'static str, f32)>,
}

impl BodyLayout {
    pub fn top(&self, card: &str, origin: f32) -> Option<f32> {
        self.offsets
            .iter()
            .find(|c| c.0 == card)
            .map(|c| origin + c.1)
    }

    fn fixed(height: f32) -> Self {
        Self {
            height,
            offsets: Vec::new(),
        }
    }
}

pub(super) fn body_layout(
    key: &str,
    monitor: &MonitorModule,
    weather: &WeatherModule,
    power: &PowerModule,
    ai: &AiModule,
    prefs: &Prefs,
    page: usize,
    cw: f32,
) -> BodyLayout {
    if key.starts_with("ai:") {
        return BodyLayout::fixed(ai_detail::body_height(ai, prefs, key));
    }
    if key == "power:@all" {
        return BodyLayout::fixed(devices::devices_height(power, prefs, page, cw));
    }
    if (key.starts_with("system:") && monitor.latest.is_none())
        || (key.starts_with("power:") && power.data.is_none())
        || (key == "weather" && weather.data.is_none())
    {
        return BodyLayout::fixed(72.0);
    }
    let mut layout = BodyLayout::fixed(0.0);
    for id in prefs.card_order(key) {
        if !prefs.card_visible(key, id) {
            continue;
        }
        let height = match (key, id) {
            (_, "processes") => process_card_height(monitor, prefs.process_count(key)),
            ("system:CPU", "trend") => CPU_TREND_CARD_HEIGHT,
            ("system:CPU", "cores") => {
                let cores =
                    aggregate_cores(monitor.latest.as_ref().unwrap(), monitor.core_topology());
                let mut classes: Vec<_> = cores.iter().map(|c| c.1).collect();
                classes.sort_unstable();
                classes.dedup();
                84.0 + classes.len().max(1) as f32 * 22.0
            }
            ("system:CPU", "hardware") => 104.0,
            ("system:MEM", "memory") => 136.0,
            ("system:MEM", "commit") => 74.0,
            ("system:MEM", "trend") => 112.0,
            ("system:GPU", "trend") => {
                150.0 + gpu_switcher_height(monitor.latest.as_ref().unwrap())
            }
            ("system:GPU", "vram") => 90.0,
            ("system:GPU", "engines") => {
                let snap = monitor.latest.as_ref().unwrap();
                let engines = snap
                    .gpu_at(monitor.active_gpu)
                    .map(|g| &g.engines)
                    .unwrap_or(&snap.engines);
                42.0 + format_gpu_engines(engines).len().max(1) as f32 * 24.0
            }
            ("system:DISK", _) => disks::height(monitor, id),
            ("system:NET", "trend") => 180.0,
            ("system:NET", "totals") => 44.0,
            ("system:NET", _) => network::height(monitor, id),
            ("weather", "current") => 140.0,
            ("weather", "hourly") => {
                let f = weather.data.as_ref().unwrap();
                if f.current_hour_index().map_or(0, |i| i + 1) >= f.hourly.time.len() {
                    continue;
                }
                124.0
            }
            ("weather", "daily") => {
                42.0 + weather.data.as_ref().unwrap().daily.time.len().min(5) as f32 * 28.0
            }
            ("power:pc", "battery") => 116.0,
            ("power:pc", "watts") => 128.0,
            ("power:pc", "capacity") => {
                let info = power.data.as_ref().unwrap();
                if !info.no_battery() && info.health().is_some() {
                    120.0
                } else {
                    64.0
                }
            }
            ("power:pc", "devices") | (_, "others") => {
                let id = &key[6..];
                let mut count = power
                    .data
                    .as_ref()
                    .unwrap()
                    .devices
                    .iter()
                    .filter(|d| {
                        !prefs.is_battery_removed(&d.id) && d.connected != Some(false) && d.id != id
                    })
                    .count();
                if count == 0 {
                    continue;
                }
                if id == "pc" {
                    count = count.min(2);
                }
                38.0 + count as f32 * 34.0
            }
            (_, "device") => 96.0,
            (_, "info") => {
                if !power
                    .data
                    .as_ref()
                    .unwrap()
                    .devices
                    .iter()
                    .any(|d| d.id == key[6..])
                {
                    continue;
                }
                20.0 + (2 + usize::from(power.sampled_at.is_some())) as f32 * 24.0
            }
            (_, "trend") if power.history.get(&key[6..]).is_some_and(|s| !s.is_empty()) => 112.0,
            _ => continue,
        };
        if height > 0.0 {
            layout.offsets.push((id, layout.height));
            layout.height += height + 8.0;
        }
    }
    layout.height += if key == "weather" {
        if weather.failed {
            48.0
        } else {
            28.0
        }
    } else {
        4.0
    };
    layout
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hide_and_reorder_use_the_same_height_and_offsets() {
        let mut prefs = Prefs::default();
        let mut monitor = MonitorModule::new();
        monitor.sample();
        monitor.apps_loading = true;
        let weather = WeatherModule::new(&prefs);
        let power = PowerModule::new();
        let ai = AiModule::new();
        let key = "system:MEM";
        let layout = |p: &Prefs| body_layout(key, &monitor, &weather, &power, &ai, p, 0, 338.0);
        let before = layout(&prefs);
        prefs.move_card(key, "trend", "commit", false);
        prefs.toggle_card(key, "processes");
        let after = layout(&prefs);
        assert_eq!(after.top("processes", 0.0), None);
        assert_eq!(after.top("trend", 10.0), Some(154.0));
        assert_eq!(after.top("commit", 10.0), Some(274.0));
        assert_eq!(before.height - after.height, 80.0);
    }
}
