use super::*;
use crate::ai::magpie::{GatewayUsage, UsagePoint};
use crate::ai::model::{now_unix, Quota, Service};
use crate::ai::{
    format_count, format_grouped_int, format_plan, format_remaining_time, format_reset,
    format_local_date, mask_email, quota_windows, QuotaWindow,
};
use crate::theme::contrast;
use chrono::{Datelike, Local, TimeZone};

const GAP: f32 = 8.0;
const HEADER_H: f32 = 36.0;
const WINDOW_H: f32 = 64.0;
const ROW_H: f32 = 23.0;
const SUMMARY_H: f32 = 150.0;
const TREND_H: f32 = 122.0;
const MESSAGE_H: f32 = 64.0;

enum Card<'a> {
    Account(&'a Service, Vec<QuotaWindow<'a>>),
    Summary(Option<&'a GatewayUsage>, Option<&'a GatewayUsage>),
    Trend([i64; 7]),
    Models(&'a [UsagePoint]),
    Message(&'a str, &'a str),
}

impl Card<'_> {
    fn height(&self) -> f32 {
        match self {
            Self::Account(service, windows) => {
                let rows = usize::from(service.reset_count.is_some_and(|n| n > 0))
                    + usize::from(service.account > 0 && service.user.is_some());
                HEADER_H + WINDOW_H * windows.len() as f32 + ROW_H * rows as f32 + GAP
            }
            Self::Summary(..) => SUMMARY_H,
            Self::Trend(_) => TREND_H,
            Self::Models(models) => HEADER_H + ROW_H * models.len() as f32 + GAP,
            Self::Message(..) => MESSAGE_H,
        }
    }
}

fn cards<'a>(ai: &'a AiModule, prefs: &Prefs, section: &str) -> Vec<Card<'a>> {
    let mut cards = Vec::new();
    let selected_route = section.rsplitn(3, ':').nth(2);
    for service in &ai.services {
        let mut windows = quota_windows(service);
        if windows.is_empty() && service.balance.is_none() { continue; }
        windows.sort_by_key(|w| w.key != section);
        let card = Card::Account(service, windows);
        if selected_route.is_some_and(|key| key == service.route()) {
            cards.insert(0, card);
        } else {
            cards.push(card);
        }
    }
    if cards.is_empty() && ai.warnings.is_empty() {
        cards.push(if ai.is_loading() {
            Card::Message("正在读取 Magpie…", "正在获取账号额度和网关用量。")
        } else {
            Card::Message("暂无有效额度", "请在 Magpie 中添加订阅账号后刷新。")
        });
    }
    for warning in &ai.warnings {
        let (title, hint) = warning.split_once(" · ").unwrap_or(("Magpie", warning));
        cards.push(Card::Message(title, hint));
    }
    // Usage is gateway-wide, not a per-account counter.
    let today = ai.today();
    let week = ai.week.as_ref();
    for id in prefs.card_order(section) {
        if !prefs.card_visible(section, id) { continue; }
        match id {
            "summary" if today.is_some() || week.is_some() => cards.push(Card::Summary(today, week)),
            "trend" => {
                if let Some(days) = ai.week.as_ref().and_then(GatewayUsage::daily_tokens) {
                    cards.push(Card::Trend(days));
                }
            }
            "models" => {
                if let Some(week) = ai.week.as_ref().filter(|w| !w.models.is_empty()) {
                    cards.push(Card::Models(&week.models[..week.models.len().min(5)]));
                }
            }
            _ => {}
        }
    }
    cards
}

pub(super) fn body_height(ai: &AiModule, prefs: &Prefs, section: &str) -> f32 {
    cards(ai, prefs, section).iter().map(|card| card.height() + GAP).sum()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_ai_detail(
    gfx: &Graphics, family: Option<&str>, pal: &Palette, ai: &AiModule, prefs: &Prefs,
    section: &str, x: f32, mut y: f32, cw: f32, hits: &mut Vec<PopupHit>, charts: &mut ChartInput<'_>,
) {
    let ui = Detail { gfx, family, pal };
    for card in cards(ai, prefs, section) {
        let height = card.height();
        draw_card(gfx, pal, rect(x, y, cw, height));
        let inner = rect(x + CARD_PAD, y, cw - CARD_PAD * 2.0, height);
        match card {
            Card::Account(service, windows) => {
                let meta = match &service.balance {
                    Some(amount) => format!("余额 {amount}"),
                    None => format_plan(service.plan.as_deref()),
                };
                draw_card_header(gfx, family, pal, &private_label(&service.name), &private_label(&meta),
                    inner.left, y + 7.0, width(inner));
                let mut offset = HEADER_H;
                if let Some(user) = service.user.as_deref().filter(|_| service.account > 0) {
                    ui.pair(inner, offset, &private_label(user), "");
                    offset += ROW_H;
                }
                for window in &windows {
                    ui.quota(rect(inner.left, y + offset, width(inner), WINDOW_H),
                        window, window.key == section, prefs.show_used_quota, hits);
                    offset += WINDOW_H;
                }
                if let Some(n) = service.reset_count.filter(|&n| n > 0) {
                    let expiry = if service.reset_until > now_unix() {
                        format!("最早到期 {}", format_local_date(service.reset_until))
                    } else { String::new() };
                    ui.pair(inner, offset, &format!("重置卡 {n} 张"), &expiry);
                }
            }
            Card::Summary(today, week) => ui.summary(inner, today, week),
            Card::Trend(days) => ui.trend(rect(inner.left, y + 7.0, width(inner), TREND_H), &days, charts),
            Card::Models(models) => {
                draw_card_header(gfx, family, pal, "近 7 天模型排行", "Token", inner.left, y + 7.0, width(inner));
                for (i, model) in models.iter().enumerate() {
                    ui.pair(inner, HEADER_H + ROW_H * i as f32, &private_label(model.model.as_deref().unwrap_or("")),
                        &model.tokens().map(format_count).unwrap_or_else(|| "—".into()));
                }
            }
            Card::Message(title, hint) => {
                ui.text(&private_label(title), rect(inner.left, y + 7.0, width(inner), 23.0), 13.0,
                    if ai.warnings.is_empty() { pal.ink } else { pal.warning });
                ui.text(&private_label(hint), rect(inner.left, y + 31.0, width(inner), 24.0), 11.5, pal.muted);
            }
        }
        y += height + GAP;
    }
}

struct Detail<'a> {
    gfx: &'a Graphics,
    family: Option<&'a str>,
    pal: &'a Palette,
}

impl Detail<'_> {
    fn text(&self, text: &str, r: D2D_RECT_F, size: f32, color: &str) {
        draw_label(self.gfx, self.family, text, size, DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING, r, hex_color(color));
    }

    fn pair(&self, r: D2D_RECT_F, offset: f32, left: &str, right: &str) {
        let color = hex_color(self.pal.muted);
        draw_pair_row(self.gfx, self.family, left, right, r.left, r.top + offset, width(r), color, color, false);
    }

    fn summary(&self, r: D2D_RECT_F, today: Option<&GatewayUsage>, week: Option<&GatewayUsage>) {
        let partial = [today, week].into_iter().flatten().any(|v| v.unpriced.unwrap_or(0) > 0);
        draw_card_header(self.gfx, self.family, self.pal, "Magpie 网关用量",
            if partial { "部分请求未计价" } else { "" }, r.left, r.top + 7.0, width(r));
        let r = D2D_RECT_F { top: r.top + 24.0, ..r };
        let col = (width(r) - 16.0) * 0.5;
        let stats = [("今日 Token", today), ("近 7 天 Token", week)];
        for (i, (label, report)) in stats.into_iter().enumerate() {
            let x = r.left + i as f32 * (col + 16.0);
            let count = report.and_then(GatewayUsage::tokens).map(format_count).unwrap_or_else(|| "—".into());
            self.text(label, rect(x, r.top + 9.0, col, 18.0), 11.5, self.pal.muted);
            draw_label_tabular(self.gfx, self.family, &count, 20.0, DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING, rect(x, r.top + 28.0, col, 29.0), hex_color(self.pal.ink));
            if let Some(report) = report {
                let calls = report.calls.map(format_grouped_int).unwrap_or_else(|| "—".into());
                let cost = report.priced_cost().map(|c| format!("US${c:.4}")).unwrap_or_else(|| "—".into());
                let priced = if report.unpriced.unwrap_or(0) > 0 { "已计价" } else { "费用" };
                let speed = report.speed().map(|v| format!("{v:.1} tok/s")).unwrap_or_else(|| "—".into());
                for (row, text) in [format!("请求 {calls}"), format!("{priced} {cost}"), format!("速度 {speed}")].iter().enumerate() {
                    self.text(text, rect(x, r.top + 57.0 + row as f32 * 20.0, col, 20.0), 11.5, self.pal.muted);
                }
            }
        }
    }

    fn quota(&self, r: D2D_RECT_F, window: &QuotaWindow<'_>, selected: bool, used_first: bool, hits: &mut Vec<PopupHit>) {
        let Some(used) = window.quota.used_percent else { return };
        let remaining = 100.0 - used;
        let (primary, fraction) = if used_first {
            (format!("已用 {}", format_percent_precise(Some(used))), used)
        } else {
            (format!("剩余 {}", format_percent_precise(Some(remaining))), remaining)
        };
        let mut name = private_label(&window.name);
        if remaining <= 10.0 { name.push_str(" · 额度低"); }
        draw_label(self.gfx, self.family, &name, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING, rect(r.left, r.top, width(r) - 126.0, 24.0),
            hex_color(if remaining <= 10.0 { self.pal.warning } else if selected { self.pal.accent } else { self.pal.ink }));
        draw_label_tabular(self.gfx, self.family, &primary, 15.0, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_TRAILING, rect(r.right - 122.0, r.top, 122.0, 24.0), hex_color(self.pal.ink));
        draw_segmented_bar(self.gfx, rect(r.left, r.top + 27.0, width(r), 6.0),
            hex_color(self.pal.quota_track), &[(fraction as f32 / 100.0, hex_color(chart_color(self.pal)))]);
        let hint = format_remaining_time(window.quota);
        let reset = format_reset(window.quota);
        let Some(value) = quota_reset_copy(window.quota, now_unix()) else {
            self.pair(r, 38.0, &hint, &reset);
            return;
        };
        let label = format!("{reset} · 复制");
        let Ok(format) = self.gfx.text_format(self.family, self.gfx.ui_size(12.0, 20.0),
            DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER) else {
            self.pair(r, 38.0, &hint, &reset);
            return;
        };
        let hit_w = (self.gfx.measure_text_width(&label, &format) + 6.0).min(width(r) * 0.72);
        let hit = rect(r.right - hit_w, r.top + 38.0, hit_w, 20.0);
        let accent = if contrast(self.pal.accent, self.pal.card) >= 4.5 { self.pal.accent } else { self.pal.ink };
        draw_pair_row(self.gfx, self.family, &hint, &label, r.left, hit.top, width(r),
            hex_color(self.pal.muted), hex_color(accent), false);
        hits.push(PopupHit { rect: hit, action: PopupAction::Copy(value) });
    }

    fn trend(&self, r: D2D_RECT_F, days: &[i64; 7], charts: &mut ChartInput<'_>) {
        let peak = *days.iter().max().unwrap();
        self.pair(r, 0.0, "近 7 天 Token 趋势", &format!("峰值 {}", format_count(peak)));
        let values = days.map(|n| if n >= 0 { n as f64 } else { f64::NAN });
        let labels: Vec<_> = days.iter().enumerate().map(|(i, &n)| {
            let day = if i == 6 { "今天".into() } else { format!("{} 天前", 6 - i) };
            if n >= 0 { format!("{day} · {} Token", format_grouped_int(n)) } else { format!("{day} · 无数据") }
        }).collect();
        let plot = rect(r.left + 3.0, r.top + 25.0, width(r) - 6.0, 55.0);
        let color = hex_color(chart_color(self.pal));
        draw_trend(self.gfx, self.family, self.pal, plot, &values, None, 0.0, peak as f64,
            color, color, &labels, charts);
        self.pair(r, 84.0, "6 天前", if days.iter().any(|&n| n < 0) { "有缺段 · 今天" } else { "今天" });
    }
}

fn quota_reset_copy(quota: &Quota, now: i64) -> Option<String> {
    if quota.no_expiry || !quota.valid(now) { return None; }
    let date = Local.timestamp_opt(quota.resets_at, 0).single()?;
    (1..=9999).contains(&date.year()).then(|| date.format("%Y-%m-%d %H:%M:%S").to_string())
}

fn private_label(text: &str) -> String {
    text.split_whitespace().map(mask_email).collect::<Vec<_>>().join(" ")
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

fn width(r: D2D_RECT_F) -> f32 {
    r.right - r.left
}

fn chart_color(pal: &Palette) -> &str {
    [pal.chart_blue, pal.accent, pal.ink]
        .into_iter()
        .find(|color| contrast(color, pal.quota_track) >= 3.0 && contrast(color, pal.card) >= 3.0)
        .unwrap_or(pal.ink)
}

#[cfg(test)]
mod tests {
    use super::*;
    const OVERVIEW: &str = "ai:@overview";

    #[test]
    fn all_services_and_windows_share_one_view_with_the_selected_one_first() {
        let mut ai = AiModule::new();
        let prefs = Prefs::default();
        for name in ["First", "Second", "Third"] {
            ai.services.push(Service {
                name: name.into(),
                limits: [300, 1440, 10080, 43200].map(|minutes| Quota {
                    window_minutes: minutes, used_percent: Some(100.0), resets_at: now_unix() + 3600,
                    ..Quota::default()
                }).to_vec(),
                ..Service::default()
            });
        }
        let view = cards(&ai, &prefs, "ai:THIRD:43200:1");
        assert_eq!(view.len(), 3);
        let Card::Account(service, windows) = &view[0] else { panic!("account first") };
        assert_eq!(service.name, "Third");
        assert_eq!(windows.len(), 4);
        assert_eq!(windows[0].key, "ai:THIRD:43200:1");
        assert_eq!(body_height(&ai, &prefs, OVERVIEW), (HEADER_H + WINDOW_H * 4.0 + GAP * 2.0) * 3.0);
    }

    #[test]
    fn gateway_totals_are_not_repeated_per_account_and_respect_layout() {
        let mut ai = AiModule::new();
        let mut prefs = Prefs::default();
        ai.services = vec![Service { balance: Some("$1".into()), ..Default::default() }; 2];
        ai.week = Some(GatewayUsage {
            series: vec![UsagePoint { input: Some(0), output: Some(0), ..Default::default() }; 7],
            ..Default::default()
        });
        assert!(matches!(cards(&ai, &prefs, OVERVIEW).as_slice(),
            [Card::Account(..), Card::Account(..), Card::Summary(None, Some(_)), Card::Trend(_)]));
        prefs.move_card(OVERVIEW, "trend", "summary", false);
        assert!(matches!(cards(&ai, &prefs, OVERVIEW)[2], Card::Trend(_)));
        prefs.toggle_card(OVERVIEW, "summary");
        assert_eq!(cards(&ai, &prefs, OVERVIEW).len(), 3);
    }

    #[test]
    fn gateway_error_is_not_duplicated_by_an_empty_state() {
        let mut ai = AiModule::new();
        let prefs = Prefs::default();
        assert_eq!(body_height(&ai, &prefs, OVERVIEW), MESSAGE_H + GAP);
        ai.warnings.push("Magpie · 连接失败".into());
        assert_eq!(body_height(&ai, &prefs, OVERVIEW), MESSAGE_H + GAP);
        let day = Local::now().date_naive();
        ai.today = Some(GatewayUsage { requested_day: day.pred_opt(), ..Default::default() });
        assert_eq!(body_height(&ai, &prefs, OVERVIEW), MESSAGE_H + GAP);
        ai.today.as_mut().unwrap().requested_day = Some(day);
        assert_eq!(body_height(&ai, &prefs, OVERVIEW), SUMMARY_H + MESSAGE_H + GAP * 2.0);
    }

    #[test]
    fn reset_copy_only_accepts_valid_future_timestamps_and_keeps_local_seconds() {
        let ts = 1_893_456_013;
        let expected = Local.timestamp_opt(ts, 0).single().unwrap().format("%Y-%m-%d %H:%M:%S").to_string();
        let mut quota = Quota { used_percent: Some(50.0), resets_at: ts, ..Quota::default() };
        assert_eq!(quota_reset_copy(&quota, ts - 1).as_deref(), Some(expected.as_str()));
        assert!(quota_reset_copy(&quota, ts).is_none());
        quota.used_percent = Some(f64::NAN);
        assert!(quota_reset_copy(&quota, ts - 1).is_none());
        assert_eq!(private_label("账号 alice@example.com"), "账号 a***@example.com");
    }

    #[test]
    fn theme_chart_mark_has_contrast() {
        for mode in [1, 2] {
            for scheme in 0..=3 {
                let pal = crate::theme::palette_with_scheme(mode, scheme);
                let mark = chart_color(&pal);
                assert!(contrast(mark, pal.card) >= 3.0);
                assert!(contrast(mark, pal.quota_track) >= 3.0);
            }
        }
    }
}
