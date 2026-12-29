use super::*;

fn short_name(name: &str) -> String {
    name.trim()
        .replace("NVIDIA GeForce ", "")
        .replace("NVIDIA ", "")
        .replace("AMD Radeon(TM) ", "Radeon ")
        .replace("AMD Radeon ", "Radeon ")
        .replace("Intel(R) ", "Intel ")
        .replace("(TM)", "")
        .replace(" Laptop GPU", "")
}

fn label(snap: &Snapshot, index: usize) -> String {
    let name = short_name(&snap.gpus[index].name);
    if name.is_empty() {
        return format!("显卡 {}", index + 1);
    }
    // Put the distinguishing number first so it survives ellipsis on narrow displays.
    if snap.gpus.iter().enumerate().any(|(i, gpu)| i != index && short_name(&gpu.name) == name) {
        format!("{} · {name}", index + 1)
    } else {
        name
    }
}

pub(super) fn active_label(monitor: &MonitorModule) -> Option<String> {
    let snap = monitor.latest.as_ref()?;
    (snap.gpus.len() > 1).then(|| label(snap, monitor.active_gpu.min(snap.gpus.len() - 1)))
}

pub(super) struct OptionRow {
    label: String,
    detail: String,
    pub selected: bool,
    pub action: PopupAction,
}

impl MenuKind {
    pub(super) fn options(self, monitor: &MonitorModule, ai: &AiModule, key: &str) -> Vec<OptionRow> {
        match self {
            Self::Gpu if key == "system:GPU" => {
                let Some(snap) = monitor.latest.as_ref().filter(|s| s.gpus.len() > 1) else {
                    return Vec::new();
                };
                snap.gpus
                    .iter()
                    .enumerate()
                    .map(|(i, gpu)| OptionRow {
                        label: label(snap, i),
                        detail: format_percent(gpu.load),
                        selected: i == monitor.active_gpu,
                        action: PopupAction::SelectGpu(gpu.luid.clone()),
                    })
                    .collect()
            }
            Self::AiProvider if key.starts_with("ai:") => {
                use crate::ai::Subscription;
                let active = ai.selected_service(key).map(|s| s.selection_id());
                let mut rows: Vec<_> = ai.subscriptions().map(|service| {
                    let id = service.selection_id();
                    let mut label = ai_detail::subscription_name(service);
                    let alias = service.alias.as_deref().filter(|s| !s.trim().is_empty());
                    if let Some(hint) = alias.or_else(|| service.user.as_deref().filter(|_| service.account > 0)) {
                        let hint = ai_detail::private_label(hint);
                        if hint != label {
                            label = format!("{label} · {hint}");
                        }
                    }
                    OptionRow {
                        label,
                        detail: String::new(),
                        selected: active.as_ref() == Some(&id),
                        action: PopupAction::SelectAiSubscription(Subscription::Account(id)),
                    }
                }).collect();
                if !rows.is_empty() {
                    rows.push(OptionRow {
                        label: ai_detail::ALL_SERVICES.into(),
                        detail: String::new(),
                        selected: active.is_none(),
                        action: PopupAction::SelectAiSubscription(Subscription::All),
                    });
                }
                rows
            }
            Self::AiMetric if key.starts_with("ai:") => crate::ai::AiActivityMetric::ALL
                .into_iter()
                .map(|metric| OptionRow {
                    label: metric.label().into(),
                    detail: String::new(),
                    selected: metric == ai.active_metric,
                    action: PopupAction::SelectAiMetric(metric),
                })
                .collect(),
            Self::AiPeriod if key.starts_with("ai:") => {
                let active = ai.resolved_period();
                crate::ai::magpie::MagpiePeriod::ALL
                    .into_iter()
                    .map(|period| OptionRow {
                        label: period.label().into(),
                        detail: String::new(),
                        selected: period == active,
                        action: PopupAction::SelectAiPeriod(period),
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_trigger(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    name: &str,
    bounds: D2D_RECT_F,
    kind: MenuKind,
    open: bool,
    hits: &mut Vec<PopupHit>,
) {
    let available = bounds.right - bounds.left;
    if available < 24.0 {
        return;
    }
    let header = kind.in_title_bar();
    let measure = |s: &str, size| {
        measure_ui_text(gfx, family, s, size, DWRITE_FONT_WEIGHT_SEMI_BOLD, bounds.bottom - bounds.top)
    };
    let normal_width = if header { measure(name, 12.0) + 28.0 } else { available };
    let compact = normal_width > available;
    let name =
        if compact && kind == MenuKind::Gpu { name.strip_suffix(" Graphics").unwrap_or(name) } else { name };
    let size = if !header {
        11.5
    } else if compact {
        11.0
    } else {
        12.0
    };
    let leading = if header { 6.0 } else { 0.0 };
    let trailing = if compact {
        14.0
    } else if header {
        20.0
    } else {
        16.0
    };
    let width = if compact { measure(name, size) + leading + trailing + 2.0 } else { normal_width };
    let width = width.max(52.0).min(available);
    let rect = D2D_RECT_F { right: bounds.left + width, ..bounds };
    let ink = if crate::theme::system_high_contrast() {
        pal.ink
    } else if open {
        pal.accent
    } else {
        pal.muted
    };
    let arrow = if open { Icon::ChevronUp } else { Icon::ChevronDown };
    let icon = if width >= leading + trailing + 14.0 {
        draw_label(
            gfx,
            family,
            name,
            size,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F { left: rect.left + leading, right: rect.right - trailing, ..rect },
            hex_color(ink),
        );
        let cx = rect.right - trailing * 0.5;
        D2D_RECT_F { left: cx - 6.0, right: cx + 6.0, ..rect }
    } else {
        rect
    };
    draw_vector_icon(gfx, arrow, 10.0, icon, hex_color(ink));
    hits.push(PopupHit { rect, action: PopupAction::ToggleMenu(kind) });
}

impl DetailPopup {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_selector(
        &self,
        gfx: &Graphics,
        prefs: &Prefs,
        options: &[OptionRow],
        pal: &Palette,
        light: bool,
        shell: D2D_RECT_F,
        trigger: D2D_RECT_F,
        hits: &mut Vec<PopupHit>,
    ) -> D2D_RECT_F {
        let family = prefs.typeface.as_deref();
        let count = options.len();
        let pad = 6.0;
        let mut row_h = 32.0;
        let below = shell.bottom - trigger.bottom - 12.0;
        let above = trigger.top - shell.top - 12.0;
        let upwards = below < count as f32 * row_h + 2.0 * pad && above > below;
        // Keep an upward period menu clear of the title bar on a short, quiet day.
        if upwards && matches!(options.first().map(|o| &o.action), Some(PopupAction::SelectAiPeriod(_))) {
            let body_space = trigger.top - shell.top - layout::HEADER_BAR - 4.0 - 2.0 * pad;
            row_h = (body_space / count as f32).clamp(26.0, row_h);
        }
        let available = (if upwards { above } else { below } - 2.0 * pad).max(0.0);
        let visible = count.min((available / row_h) as usize);
        if visible == 0 {
            return D2D_RECT_F::default();
        }
        let first = self.menu_focus.saturating_sub(visible / 2).min(count - visible);
        let widest = options
            .iter()
            .map(|option| measure_ui_text(gfx, family, &option.label, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, row_h))
            .fold(0.0f32, f32::max);
        let has_load = options.iter().any(|o| !o.detail.is_empty());
        let value_w = if has_load {
            measure_ui_text(gfx, family, "100%", 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, row_h) + 6.0
        } else {
            0.0
        };
        let min_width = if has_load { 182.0 } else { 116.0 };
        let width = (widest + value_w + 60.0).max(min_width).min(shell.right - shell.left - 16.0);
        let height = 2.0 * pad + visible as f32 * row_h;
        let top = if upwards { trigger.top - 4.0 - height } else { trigger.bottom + 4.0 };
        let anchor = if trigger.left + trigger.right > shell.left + shell.right {
            trigger.right - width
        } else {
            trigger.left
        };
        let left = anchor.clamp(shell.left + 8.0, (shell.right - width - 8.0).max(shell.left + 8.0));
        let menu = D2D_RECT_F { left, top, right: left + width, bottom: top + height };
        draw_menu_surface(gfx, pal, light, menu);
        for (i, option) in options.iter().enumerate() {
            // Offscreen options stay in keyboard order but never accept pointer input.
            let mut row = D2D_RECT_F::default();
            if (first..first + visible).contains(&i) {
                let y = top + pad + (i - first) as f32 * row_h;
                row = D2D_RECT_F {
                    left: menu.left + pad,
                    top: y,
                    right: menu.right - pad - if visible < count { 6.0 } else { 0.0 },
                    bottom: y + row_h,
                };
                let active = option.selected;
                let fg = if active { pal.accent } else { pal.ink };
                if active {
                    draw_vector_icon(
                        gfx,
                        Icon::Check,
                        12.0,
                        D2D_RECT_F { left: row.left + 4.0, right: row.left + 20.0, ..row },
                        hex_color(fg),
                    );
                }
                let weight = if active { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
                let value_left = row.right - 8.0 - value_w;
                draw_label(
                    gfx,
                    family,
                    &option.label,
                    12.0,
                    weight,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    D2D_RECT_F { left: row.left + 24.0, right: value_left - 8.0, ..row },
                    hex_color(fg),
                );
                if has_load {
                    draw_label_tabular(
                        gfx,
                        family,
                        &option.detail,
                        11.5,
                        weight,
                        DWRITE_TEXT_ALIGNMENT_TRAILING,
                        D2D_RECT_F { left: value_left, right: row.right - 8.0, ..row },
                        hex_color(if active { fg } else { pal.muted }),
                    );
                }
                if self.menu_hovered == Some(i) {
                    let pressed = self.menu_pressed == Some(MenuTarget::Item(i));
                    button::draw_feedback(
                        gfx,
                        pal,
                        row,
                        Feedback::pointer(pressed, active),
                        None,
                    );
                }
                if self.keyboard_focus && i == self.menu_focus {
                    button::draw_feedback(gfx, pal, row, Feedback::Focus, None);
                }
            }
            hits.push(PopupHit { rect: row, action: option.action.clone() });
        }
        if visible < count {
            draw_scroll_indicator(gfx, pal, menu, first as f32 * row_h, (count - visible) as f32 * row_h);
        }
        menu
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::stats::GpuAdapterSnap;

    fn adapter(id: &str, name: &str, load: Option<f64>) -> GpuAdapterSnap {
        GpuAdapterSnap {
            luid: id.into(),
            name: name.into(),
            vendor_id: 0,
            load,
            temp_c: None,
            power_w: None,
            video_memory: None,
            video_memory_total: None,
            shared_video: None,
            engines: Default::default(),
        }
    }

    #[test]
    fn gpu_selector_stays_in_header_and_switches_by_adapter_id() {
        let mut monitor = MonitorModule::new();
        monitor.sample();
        let discrete = adapter("A", "NVIDIA GeForce RTX 5060 Laptop GPU", Some(5.0));
        let integrated = adapter("B", "Intel(R) Graphics", Some(19.0));
        monitor.latest.as_mut().unwrap().gpus = vec![discrete];
        monitor.active_gpu = 0;
        let gfx = Graphics::new().unwrap();
        let prefs = Prefs::default();
        let weather = WeatherModule::new(&prefs);
        let power = PowerModule::new();
        let ai = AiModule::new();
        let mut popup = DetailPopup::new("STATIC");
        popup.ensure_window(std::ptr::null());
        popup.active_key = Some("system:GPU".into());
        let render =
            |p: &mut DetailPopup, monitor: &MonitorModule| p.render(&gfx, monitor, &weather, &power, &ai, &prefs);
        let trend = |p: &DetailPopup| {
            p.hits.iter().find(|hit| hit.action == PopupAction::ToggleMenu(MenuKind::History)).unwrap().rect
        };
        render(&mut popup, &monitor);
        assert_eq!(active_label(&monitor), None);
        assert!(!popup.hits.iter().any(|h| h.action == PopupAction::ToggleMenu(MenuKind::Gpu)));
        let single = (popup.phys_h, trend(&popup));
        monitor.latest.as_mut().unwrap().gpus.push(integrated);
        render(&mut popup, &monitor);
        assert_eq!((popup.phys_h, trend(&popup)), single);
        assert_eq!(active_label(&monitor).as_deref(), Some("RTX 5060"));
        let trigger = popup.hits.iter().find(|h| h.action == PopupAction::ToggleMenu(MenuKind::Gpu)).unwrap().rect;
        assert!(trigger.bottom < popup.viewport.top);
        let scale = popup.dpi / 96.0;
        let center = |r: D2D_RECT_F| {
            (((r.left + r.right) * 0.5 * scale).round() as i32, ((r.top + r.bottom) * 0.5 * scale).round() as i32)
        };
        let (x, y) = center(trigger);
        popup.pointer_down(x, y);
        assert_eq!(popup.pointer_up(x, y), PopupAction::ToggleMenu(MenuKind::Gpu));
        popup.open_menu(MenuKind::Gpu, monitor.active_gpu);
        render(&mut popup, &monitor);
        assert_eq!(popup.menu_hits.len(), 2);
        assert_eq!(popup.focused_menu_action(), PopupAction::SelectGpu("A".into()));
        let (x, y) = center(popup.menu_hits[1].rect);
        popup.pointer_down(x, y);
        assert_eq!(popup.pointer_up(x, y), PopupAction::SelectGpu("B".into()));
        popup.close_menu();
        assert!(monitor.select_gpu_by_luid("B"));
        render(&mut popup, &monitor);
        assert_eq!(active_label(&monitor).as_deref(), Some("Intel Graphics"));
        assert_eq!(monitor.percent_for("system:GPU"), Some(19.0));
        popup.open_menu(MenuKind::Gpu, monitor.active_gpu);
        render(&mut popup, &monitor);
        popup.move_menu_focus(1);
        assert_eq!(popup.focused_menu_action(), PopupAction::SelectGpu("A".into()));
        popup.close_menu();
        assert_eq!(popup.focused_action(), PopupAction::ToggleMenu(MenuKind::Gpu));

        // A device list change between press and release must not select a new occupant.
        popup.open_menu(MenuKind::Gpu, monitor.active_gpu);
        render(&mut popup, &monitor);
        popup.pointer_down(x, y);
        monitor.latest.as_mut().unwrap().gpus.swap(0, 1);
        render(&mut popup, &monitor);
        assert!(!popup.is_menu_open());
        assert_eq!(popup.pointer_up(x, y), PopupAction::None);
    }

    #[test]
    fn compact_dropdown_keeps_duplicate_gpus_distinct_and_reachable() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};
        let mut monitor = MonitorModule::new();
        monitor.sample();
        monitor.latest.as_mut().unwrap().gpus =
            (0..9).map(|i| adapter(&i.to_string(), "NVIDIA GeForce RTX 5060 Laptop GPU", None)).collect();
        assert!(monitor.select_gpu_by_luid("8"));
        assert_eq!(active_label(&monitor).as_deref(), Some("9 · RTX 5060"));
        let mut gfx = Graphics::new().unwrap();
        gfx.ui_font_scale = 14.0 / 12.0;
        let prefs = Prefs::default();
        let pal = palette_with_scheme(2, 0);
        let shell = D2D_RECT_F { left: 0.0, top: 0.0, right: 244.0, bottom: 190.0 };
        let trigger = D2D_RECT_F { left: 8.0, top: 7.0, right: 70.0, bottom: 37.0 };
        let mut popup = DetailPopup::new("STATIC");
        popup.open_menu(MenuKind::Gpu, monitor.active_gpu);
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        for index in [8, 0, 1] {
            let mut hits = Vec::new();
            gfx.paint_dc_buffered(dc, 488, 380, 192.0, |g, _, _| {
                let options = MenuKind::Gpu.options(&monitor, &AiModule::new(), "system:GPU");
                let menu = popup.draw_selector(g, &prefs, &options, &pal, false, shell, trigger, &mut hits);
                assert_eq!(layout::intersects(menu, shell), Some(menu));
                let row = hits[index].rect;
                assert_eq!(layout::intersects(row, menu), Some(row));
                assert!(hits.iter().any(|h| h.rect == D2D_RECT_F::default()));
            })
            .unwrap();
            popup.menu_hits = hits;
            assert_eq!(popup.focused_menu_action(), PopupAction::SelectGpu(index.to_string()));
            assert!(popup.scroll_by(48.0));
        }
        unsafe {
            let _ = DeleteDC(dc);
        }
    }

    #[test]
    fn quiet_day_shortcut_keeps_the_account_and_returns_focus_to_the_period_selector() {
        use crate::ai::magpie::{GatewayUsage, MagpiePeriod, UsagePoint};
        use crate::ai::Subscription;

        let mut ai = AiModule::new();
        ai.services = crate::ai::magpie::parse_quotas(r#"{"data":[
            {"provider":"codex","user":"demo@example.com","plan":"self_serve_business_prolite",
             "windows":[{"name":"weekly","remaining":54}]}
        ]}"#, &mut Vec::new()).unwrap();
        let key = crate::ai::quota_windows(&ai.services[0])[0].key.clone();
        let selected = Subscription::Account(ai.services[0].selection_id());
        ai.sync_subscription_for_section(&key);
        let monitor = MonitorModule::new();
        let mut prefs = Prefs::default();
        let gfx = Graphics::new().unwrap();
        let weather = WeatherModule::new(&prefs);
        let power = PowerModule::new();
        let mut popup = DetailPopup::new("STATIC");
        popup.ensure_window(std::ptr::null());
        popup.active_key = Some(key.clone());
        let render = |p: &mut DetailPopup, ai: &AiModule, prefs: &Prefs| {
            p.render(&gfx, &monitor, &weather, &power, ai, prefs);
        };
        render(&mut popup, &ai, &prefs);
        assert!(popup.hits.iter().any(|h| h.action == PopupAction::OpenSettings(key.clone())));
        ai.active_subscription = Some(Subscription::All);
        render(&mut popup, &ai, &prefs);
        assert!(popup.hits.iter().any(|h| h.action == PopupAction::OpenSettings(SOURCES_KEY.into())));
        ai.sync_subscription_for_section(&key);
        let selector = PopupAction::ToggleMenu(MenuKind::AiPeriod);
        let mut periods = MagpiePeriod::ALL.into_iter().peekable();
        while let Some(period) = periods.next() {
            ai.active_period = Some(period);
            ai.set_preview_report(&key, GatewayUsage {
                requested_day: Some(chrono::Local::now().date_naive()), calls: Some(0), ..Default::default()
            });
            render(&mut popup, &ai, &prefs);
            assert_eq!(ai.active_subscription.as_ref(), Some(&selected));
            let link = popup.hits.iter().find(|h| matches!(h.action, PopupAction::SelectAiPeriod(_)));
            let Some(&next) = periods.peek() else {
                assert!(link.is_none());
                break;
            };
            let link = link.unwrap().rect;
            let scale = popup.dpi / 96.0;
            let x = ((link.left + link.right) * 0.5 * scale).round() as i32;
            let y = ((link.top + link.bottom) * 0.5 * scale).round() as i32;
            popup.pointer_down(x, y);
            assert_eq!(popup.pointer_up(x, y), PopupAction::SelectAiPeriod(next));
            popup.focus_next(true);
            assert_eq!(popup.focused_action(), selector);
            popup.focus_next(false);
            assert_eq!(popup.focused_action(), PopupAction::SelectAiPeriod(next));
            ai.active_period = Some(next);
            ai.set_preview_report(&key, GatewayUsage {
                calls: Some(1), input: Some(5), output: Some(1),
                models: vec![UsagePoint { model: Some("example".into()), ..Default::default() }],
                ..Default::default()
            });
            render(&mut popup, &ai, &prefs);
            assert_eq!(popup.focused_action(), selector);
        }

        ai.active_period = Some(MagpiePeriod::Week);
        for id in ["models", "trend", "summary"] {
            prefs.move_card(&key, id, "account", true);
            render(&mut popup, &ai, &prefs);
            let periods: Vec<_> = popup.hits.iter().filter(|h| h.action == selector).collect();
            assert_eq!(periods.len(), 1);
            assert_eq!(periods[0].rect.top, popup.viewport.top + RING_TREND_TOP);
            prefs.toggle_card(&key, id);
        }
        render(&mut popup, &ai, &prefs);
        assert!(!popup.hits.iter().any(|h| h.action == selector));
    }

    #[test]
    fn ai_menus_follow_account_refresh_and_share_the_active_usage_period() {
        use crate::ai::magpie::{GatewayUsage, MagpiePeriod, UsagePoint};
        use crate::ai::model::Service;
        use crate::ai::{AiActivityMetric, Subscription};

        let mut ai = AiModule::new();
        for (index, provider) in ["Codex", "Antigravity", "Codex"].into_iter().enumerate() {
            ai.services.push(Service {
                provider: provider.into(),
                name: provider.into(),
                account: if index == 1 { 0 } else { 1 + index / 2 },
                user: Some(format!("account{index}@example.com")),
                alert_account_id: Some(index.to_string()),
                balance: Some("$5".into()),
                ..Default::default()
            });
        }
        ai.active_subscription = Some(Subscription::Account("1".into()));
        ai.week = Some(GatewayUsage {
            models: vec![UsagePoint { model: Some("demo".into()), ..Default::default() }],
            ..Default::default()
        });
        ai.active_metric = AiActivityMetric::Cost;
        let monitor = MonitorModule::new();
        let prefs = Prefs::default();
        let gfx = Graphics::new().unwrap();
        let weather = WeatherModule::new(&prefs);
        let power = PowerModule::new();
        let mut popup = DetailPopup::new("STATIC");
        popup.ensure_window(std::ptr::null());
        let key = "ai:@overview";
        ai.set_preview_report(key, ai.week.clone().unwrap());
        popup.active_key = Some(key.into());
        let render = |popup: &mut DetailPopup, ai: &AiModule, prefs: &Prefs| {
            popup.render(&gfx, &monitor, &weather, &power, ai, prefs);
        };
        render(&mut popup, &ai, &prefs);
        let trigger = |kind| PopupAction::ToggleMenu(kind);
        for (kind, active, next) in [
            (
                MenuKind::AiMetric,
                PopupAction::SelectAiMetric(AiActivityMetric::Cost),
                PopupAction::SelectAiMetric(AiActivityMetric::Calls),
            ),
            (
                MenuKind::AiPeriod,
                PopupAction::SelectAiPeriod(MagpiePeriod::Week),
                PopupAction::SelectAiPeriod(MagpiePeriod::Month),
            ),
            (
                MenuKind::AiProvider,
                PopupAction::SelectAiSubscription(Subscription::Account("1".into())),
                PopupAction::SelectAiSubscription(Subscription::Account("2".into())),
            ),
        ] {
            popup.focus = Some(Focus::Action(trigger(kind), 0));
            popup.keyboard_focus = true;
            popup.reveal_focus = true;
            render(&mut popup, &ai, &prefs);
            popup.toggle_menu(kind, &monitor, &ai, &prefs);
            render(&mut popup, &ai, &prefs);
            assert_eq!(popup.focused_menu_action(), active);
            assert!(layout::intersects(popup.menu_rect, popup.menu_trigger).is_none());
            popup.move_menu_focus(1);
            assert_eq!(popup.focused_menu_action(), next);
            popup.close_menu();
            assert_eq!(popup.focused_action(), trigger(kind));
        }
        popup.toggle_menu(MenuKind::AiProvider, &monitor, &ai, &prefs);
        render(&mut popup, &ai, &prefs);
        assert_eq!(popup.menu_hits.len(), 4);
        assert_eq!(popup.menu_hits[3].action, PopupAction::SelectAiSubscription(Subscription::All));
        ai.services.clear();
        render(&mut popup, &ai, &prefs);
        assert!(!popup.is_menu_open());
        assert!(!popup.hits.iter().any(|h| h.action == trigger(MenuKind::AiProvider)));
        assert!(popup.hits.iter().any(|h| h.action == PopupAction::RefreshCurrent));

        let mut prefs = prefs;
        for hidden in ["trend", "summary"] {
            prefs.toggle_card(key, hidden);
            render(&mut popup, &ai, &prefs);
            assert_eq!(popup.hits.iter().filter(|h| h.action == trigger(MenuKind::AiPeriod)).count(), 1);
            assert!(!popup.hits.iter().any(|h| h.action == trigger(MenuKind::AiMetric)));
        }
        ai.active_period = Some(MagpiePeriod::Month);
        render(&mut popup, &ai, &prefs);
        assert!(popup.hits.iter().any(|h| h.action == trigger(MenuKind::AiPeriod)));
    }
}
