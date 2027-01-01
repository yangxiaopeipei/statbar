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

    fn push(&mut self, id: &'static str, height: f32) {
        if height > 0.0 {
            self.offsets.push((id, self.height));
            let gap = if id == "memory" { RING_OVERVIEW_GAP } else { chrome::SECTION_GAP };
            self.height += height + gap;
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
) -> BodyLayout {
    if key.starts_with("ai:") {
        return BodyLayout::fixed(ai_detail::body_height(ai, prefs, key));
    }
    if (key.starts_with("system:") && monitor.latest.is_none())
        || (key.starts_with("power:") && power.data.is_none())
        || (key == "weather" && weather.data.is_none())
    {
        return BodyLayout::fixed(72.0);
    }
    let mut layout = BodyLayout::fixed(0.0);
    let entry_key = key;
    let expanded = devices::expanded_id(key);
    // The entry point selects a device, while the PC preferences order the shared sections.
    let key = if key.starts_with("power:") {
        if devices::peripherals_only(key, power) {
            return BodyLayout::fixed(devices::devices_height(power, prefs, page, expanded));
        }
        "power:pc"
    } else {
        key
    };
    for id in prefs.card_order(key) {
        let visible = prefs.card_visible(key, id)
            || (key == "power:pc" && id == "devices" && devices::show_devices(entry_key, prefs));
        if !visible {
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
                78.0 + classes.len().max(1) as f32 * 22.0
            }
            ("system:CPU", "hardware") => CPU_HARDWARE_HEIGHT,
            ("system:MEM", "memory") => RING_OVERVIEW_H,
            ("system:MEM", "composition") => MEM_COMPOSITION_HEIGHT,
            ("system:MEM", "commit") => MEM_COMMIT_HEIGHT,
            ("system:MEM", "trend") => TREND_HEIGHT,
            ("system:GPU", "trend") => GPU_TREND_CARD_HEIGHT,
            ("system:GPU", "vram") => GpuMemory::for_adapter(monitor.latest.as_ref().unwrap(), monitor.active_gpu).height(),
            ("system:GPU", "engines") => {
                let snap = monitor.latest.as_ref().unwrap();
                let engines = snap
                    .gpu_at(monitor.active_gpu)
                    .map(|g| &g.engines)
                    .unwrap_or(&snap.engines);
                32.0 + format_gpu_engines(engines).len().max(1) as f32 * 24.0
            }
            ("system:GPU", "hardware") => GPU_HARDWARE_HEIGHT,
            ("system:DISK", _) => disks::height(monitor, id),
            ("system:NET", "trend") => network::TREND_HEIGHT,
            ("system:NET", "totals") => network::TOTALS_HEIGHT,
            ("system:NET", _) => network::height(monitor, prefs, id),
            ("weather", "current") => 126.0,
            ("weather", "hourly") => {
                let f = weather.data.as_ref().unwrap();
                if f.current_hour_index().map_or(0, |i| i + 1) >= f.hourly.time.len() {
                    continue;
                }
                118.0
            }
            ("weather", "daily") => {
                32.0 + weather.data.as_ref().unwrap().daily.time.len().min(5) as f32 * 28.0
            }
            ("power:pc", "battery") => 88.0,
            ("power:pc", "devices") => {
                let info = power.data.as_ref().unwrap();
                if info.scan_failed || info.visible_devices(prefs).next().is_some() {
                    chrome::SECTION_HEADER_H + devices::devices_height(power, prefs, page, expanded)
                } else {
                    continue;
                }
            }
            ("power:pc", "watts") => {
                let info = power.data.as_ref().unwrap();
                if info.no_battery() { 114.0 } else { 96.0 }
            }
            ("power:pc", "capacity") => power_capacity_height(power),
            _ => continue,
        };
        layout.push(id, height);
    }
    layout.height += if key == "weather" {
        if weather.failed {
            20.0
        } else {
            0.0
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
        let layout = |p: &Prefs| body_layout(key, &monitor, &weather, &power, &ai, p, 0);
        let before = layout(&prefs);
        assert_eq!(before.top("trend", 0.0), Some(RING_TREND_TOP));
        prefs.move_card(key, "commit", "trend", false);
        prefs.toggle_card(key, "processes");
        let after = layout(&prefs);
        assert_eq!(after.top("processes", 0.0), None);
        let gap = chrome::SECTION_GAP;
        assert_eq!(after.top("commit", 10.0), Some(10.0 + RING_TREND_TOP));
        assert_eq!(
            after.top("trend", 10.0),
            Some(10.0 + RING_TREND_TOP + MEM_COMMIT_HEIGHT + gap)
        );
        assert_eq!(before.height - after.height, process_card_height(&monitor, prefs.process_count(key)) + gap);
    }
}
