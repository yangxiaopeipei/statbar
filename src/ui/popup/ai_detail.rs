use super::*;
use crate::ai::magpie::{GatewayUsage, MagpiePeriod, UsagePoint};
use crate::ai::model::{now_unix, Service};
use crate::ai::{
    format_count, format_grouped_int, format_local_date_smart, format_plan,
    format_remaining_time, format_reset, format_usd, mask_email, quota_windows, AiActivityMetric,
    QuotaWindow,
};
use crate::theme::contrast;
use chrono::{DateTime, Local};

const GAP: f32 = 8.0;
const HEADER_H: f32 = 32.0;
const PROVIDER_COLS: usize = 3;
const ACCT_HEADER_H: f32 = 26.0;
const ACCT_DIVIDER_H: f32 = 12.0;
const WINDOW_H: f32 = 70.0;
const ROW_H: f32 = 22.0;
const CARD_BOTTOM_PAD: f32 = 8.0;
const MESSAGE_H: f32 = 64.0;
const HERO_H: f32 = 32.0;
const GRID_H: f32 = 68.0;
const SUMMARY_DIV_H: f32 = 10.0;
const NOTE_H: f32 = 18.0;
const USAGE_NOTE: &str = "仅计 Magpie，总量不含缓存读写";
const PLOT_H: f32 = 96.0;
const X_AXIS_H: f32 = 18.0;
const Y_AXIS_W: f32 = 48.0;
const TREND_H: f32 = HEADER_H + 2.0 * tabs::ROW_H + NOTE_H + PLOT_H + X_AXIS_H + CARD_BOTTOM_PAD;

enum Card<'a> {
    Accounts {
        providers: Vec<&'a str>,
        active_provider: &'a str,
        accounts: Vec<(&'a Service, Vec<QuotaWindow<'a>>)>,
    },
    Summary {
        period: MagpiePeriod,
        report: Option<&'a GatewayUsage>,
        loading: bool,
        error: Option<&'a str>,
    },
    Trend {
        period: MagpiePeriod,
        metric: AiActivityMetric,
        report: Option<&'a GatewayUsage>,
        loading: bool,
    },
    Models {
        period: MagpiePeriod,
        models: &'a [UsagePoint],
    },
    Message(&'a str, &'a str, bool),
}

fn show_user_row(service: &Service, provider_accounts: usize) -> bool {
    service
        .user
        .as_deref()
        .is_some_and(|u| (provider_accounts > 1 || service.account > 0) && !service.display_name().contains(u))
}

fn has_separate_balance_row(service: &Service) -> bool {
    service.plan.as_deref().is_some_and(|p| !p.trim().is_empty()) && service.balance.is_some()
}

fn extra_account_rows(service: &Service) -> usize {
    usize::from(has_separate_balance_row(service))
        + usize::from(service.until > 0)
        + usize::from(service.reset_count.is_some_and(|n| n > 0))
}

impl Card<'_> {
    fn height(&self) -> f32 {
        match self {
            Self::Accounts {
                providers,
                accounts,
                ..
            } => {
                let mut h = HEADER_H;
                if providers.len() > 1 {
                    let rows = providers.len().div_ceil(PROVIDER_COLS);
                    h += rows as f32 * tabs::ROW_H + 4.0;
                }
                for (idx, (service, windows)) in accounts.iter().enumerate() {
                    if idx > 0 {
                        h += ACCT_DIVIDER_H;
                    }
                    h += ACCT_HEADER_H;
                    if show_user_row(service, accounts.len()) {
                        h += ROW_H;
                    }
                    h += WINDOW_H * windows.len() as f32;
                    h += ROW_H * extra_account_rows(service) as f32;
                }
                h + CARD_BOTTOM_PAD
            }
            Self::Summary { report, .. } => {
                let Some(rep) = report else {
                    return MESSAGE_H;
                };
                let detail_rows = 2 + usize::from(rep.speed().is_some());
                let unpriced_h = if rep.unpriced.unwrap_or(0) > 0 { NOTE_H } else { 0.0 };
                HEADER_H
                    + HERO_H
                    + GRID_H
                    + SUMMARY_DIV_H
                    + ROW_H * detail_rows as f32
                    + unpriced_h
                    + NOTE_H
                    + CARD_BOTTOM_PAD
            }
            Self::Trend { .. } => TREND_H,
            Self::Models { models, .. } => HEADER_H + ROW_H * models.len() as f32 + CARD_BOTTOM_PAD,
            Self::Message(..) => MESSAGE_H,
        }
    }
}

fn cards<'a>(ai: &'a AiModule, prefs: &Prefs, section: &str) -> Vec<Card<'a>> {
    let mut cards = Vec::new();
    let providers = ai.providers();
    if let Some(active_provider) = ai.resolve_provider(section) {
        let selected_route = section.rsplitn(3, ':').nth(2);
        let mut accounts: Vec<(&Service, Vec<QuotaWindow<'_>>)> = ai
            .services
            .iter()
            .filter(|s| s.provider_name().eq_ignore_ascii_case(active_provider))
            .filter_map(|s| {
                let mut windows = quota_windows(s);
                if windows.is_empty() && s.balance.is_none() {
                    return None;
                }
                windows.sort_by_key(|w| w.key != section);
                Some((s, windows))
            })
            .collect();
        if let Some(route) = selected_route {
            accounts.sort_by_key(|(s, _)| s.route() != route);
        }
        if !accounts.is_empty() {
            cards.push(Card::Accounts {
                providers,
                active_provider,
                accounts,
            });
        }
    }
    if cards.is_empty() && ai.warnings.is_empty() {
        cards.push(if ai.is_loading() {
            Card::Message("正在连接 Magpie…", "正在获取账号额度和用量数据。", false)
        } else {
            Card::Message("暂无有效额度", "请在 Magpie 中添加订阅账号后刷新。", false)
        });
    }
    for warning in &ai.warnings {
        let (title, hint) = warning.split_once(" · ").unwrap_or(("Magpie", warning));
        cards.push(Card::Message(title, hint, true));
    }

    let period = ai.resolved_period();
    let report = ai.usage_for(period);
    let loading = ai.is_loading_period(period);
    let error = ai.period_error(period);
    let has_any_usage = report.is_some()
        || ai.today().is_some()
        || ai.week.is_some()
        || ai.month.is_some()
        || ai.all.is_some()
        || loading
        || error.is_some();

    for id in prefs.card_order(section) {
        if !prefs.card_visible(section, id) {
            continue;
        }
        match id {
            "summary" if report.is_some() || loading || error.is_some() => {
                cards.push(Card::Summary {
                    period,
                    report,
                    loading,
                    error,
                });
            }
            "trend" if has_any_usage => {
                cards.push(Card::Trend {
                    period,
                    metric: ai.active_metric,
                    report,
                    loading,
                });
            }
            "models" => {
                if let Some(rep) = report.filter(|r| !r.models.is_empty()) {
                    cards.push(Card::Models {
                        period,
                        models: &rep.models[..rep.models.len().min(6)],
                    });
                }
            }
            _ => {}
        }
    }
    cards
}

pub(super) fn body_height(ai: &AiModule, prefs: &Prefs, section: &str) -> f32 {
    cards(ai, prefs, section)
        .iter()
        .map(|card| card.height() + GAP)
        .sum()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_ai_detail(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    ai: &AiModule,
    prefs: &Prefs,
    section: &str,
    x: f32,
    mut y: f32,
    cw: f32,
    hits: &mut Vec<PopupHit>,
    charts: &mut ChartInput<'_>,
) {
    let ui = Detail { gfx, family, pal };
    for card in cards(ai, prefs, section) {
        let height = card.height();
        draw_card(gfx, pal, rect(x, y, cw, height));
        let inner = rect(x + CARD_PAD, y, cw - CARD_PAD * 2.0, height);
        match card {
            Card::Accounts {
                providers,
                active_provider,
                accounts,
            } => ui.accounts(inner, &providers, active_provider, &accounts, section, prefs, hits),
            Card::Summary {
                period,
                report,
                loading,
                error,
            } => ui.summary(inner, period, report, loading, error),
            Card::Trend {
                period,
                metric,
                report,
                loading,
            } => ui.trend(inner, period, metric, report, loading, hits, charts),
            Card::Models { period, models } => {
                draw_card_header(
                    gfx,
                    family,
                    pal,
                    "模型用量",
                    &format!("{} · Token", period.label()),
                    inner.left,
                    y + 6.0,
                    width(inner),
                );
                for (i, model) in models.iter().enumerate() {
                    ui.pair(
                        inner,
                        HEADER_H + ROW_H * i as f32,
                        &private_label(&model.model_label()),
                        &model.tokens().map(format_count).unwrap_or_else(|| "—".into()),
                    );
                }
            }
            Card::Message(title, hint, is_warning) => {
                ui.text(
                    &private_label(title),
                    rect(inner.left, y + 7.0, width(inner), 23.0),
                    13.0,
                    if is_warning { pal.warning } else { pal.ink },
                );
                ui.text(
                    &private_label(hint),
                    rect(inner.left, y + 31.0, width(inner), 24.0),
                    11.5,
                    pal.muted,
                );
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
        draw_label(
            self.gfx,
            self.family,
            text,
            size,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            r,
            hex_color(color),
        );
    }

    fn pair(&self, r: D2D_RECT_F, offset: f32, left: &str, right: &str) {
        let color = hex_color(self.pal.muted);
        draw_pair_row(
            self.gfx,
            self.family,
            left,
            right,
            r.left,
            r.top + offset,
            width(r),
            color,
            color,
            false,
        );
    }

    fn divider(&self, left: f32, y: f32, w: f32) {
        if let Ok(b) = self.gfx.brush(hex_color(self.pal.line)) {
            unsafe {
                self.gfx.dc_target.DrawLine(
                    D2D_POINT_2F { x: left, y },
                    D2D_POINT_2F { x: left + w, y },
                    &b,
                    1.0,
                    None,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn accounts(
        &self,
        inner: D2D_RECT_F,
        providers: &[&str],
        active_provider: &str,
        accounts: &[(&Service, Vec<QuotaWindow<'_>>)],
        section: &str,
        prefs: &Prefs,
        hits: &mut Vec<PopupHit>,
    ) {
        let meta = if providers.len() > 1 {
            format!("{} 个服务", providers.len())
        } else {
            String::new()
        };
        draw_card_header(
            self.gfx,
            self.family,
            self.pal,
            "订阅账号",
            &meta,
            inner.left,
            inner.top + 6.0,
            width(inner),
        );
        let mut offset = HEADER_H;
        if providers.len() > 1 {
            for chunk in providers.chunks(PROVIDER_COLS) {
                let items: Vec<_> = chunk
                    .iter()
                    .map(|&p| {
                        (
                            private_label(p),
                            p.eq_ignore_ascii_case(active_provider),
                            PopupAction::SelectAiProvider(p.to_string()),
                        )
                    })
                    .collect();
                tabs::draw_row(
                    self.gfx,
                    self.family,
                    self.pal,
                    rect(inner.left, inner.top + offset, width(inner), tabs::HEIGHT),
                    &items,
                    hits,
                );
                offset += tabs::ROW_H;
            }
            offset += 4.0;
        }

        let now = now_unix();
        for (idx, (service, windows)) in accounts.iter().enumerate() {
            if idx > 0 {
                self.divider(inner.left, inner.top + offset + ACCT_DIVIDER_H * 0.5, width(inner));
                offset += ACCT_DIVIDER_H;
            }
            let plan = format_plan(service.plan.as_deref());
            let header_meta = if !plan.is_empty() {
                plan
            } else if let Some(amount) = service.balance.as_deref() {
                format!("余额 {amount}")
            } else {
                String::new()
            };
            let name = private_label(service.display_name());
            let meta = private_label(&header_meta);
            let meta_w = if meta.is_empty() {
                0.0
            } else {
                (measure_ui_text(self.gfx, self.family, &meta, 11.5, DWRITE_FONT_WEIGHT_NORMAL, 22.0) + 6.0)
                    .min(width(inner) * 0.55)
            };
            draw_label(
                self.gfx,
                self.family,
                &name,
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                rect(inner.left, inner.top + offset + 1.0, (width(inner) - meta_w).max(40.0), 22.0),
                hex_color(self.pal.ink),
            );
            if !meta.is_empty() {
                draw_label(
                    self.gfx,
                    self.family,
                    &meta,
                    11.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                    rect(inner.right - meta_w, inner.top + offset + 1.0, meta_w, 22.0),
                    hex_color(self.pal.muted),
                );
            }
            offset += ACCT_HEADER_H;

            if show_user_row(service, accounts.len()) {
                if let Some(user) = service.user.as_deref() {
                    self.pair(inner, offset, &private_label(user), "");
                    offset += ROW_H;
                }
            }
            for window in windows {
                self.quota(
                    rect(inner.left, inner.top + offset, width(inner), WINDOW_H),
                    window,
                    window.key == section,
                    prefs.show_used_quota,
                );
                offset += WINDOW_H;
            }
            if has_separate_balance_row(service) {
                if let Some(amount) = service.balance.as_deref() {
                    self.pair(inner, offset, "账户余额", &private_label(amount));
                    offset += ROW_H;
                }
            }
            if service.until > 0 {
                self.pair(
                    inner,
                    offset,
                    "套餐有效期",
                    &format_local_date_smart(service.until),
                );
                offset += ROW_H;
            }
            if let Some(n) = service.reset_count.filter(|&n| n > 0) {
                let expiry = if service.reset_until > now {
                    format!("最早到期 {}", format_local_date_smart(service.reset_until))
                } else {
                    String::new()
                };
                self.pair(inner, offset, &format!("重置卡 {n} 张"), &expiry);
                offset += ROW_H;
            }
        }
    }

    fn summary(
        &self,
        r: D2D_RECT_F,
        period: MagpiePeriod,
        report: Option<&GatewayUsage>,
        loading: bool,
        error: Option<&str>,
    ) {
        draw_card_header(
            self.gfx,
            self.family,
            self.pal,
            "Token 用量",
            period.label(),
            r.left,
            r.top + 6.0,
            width(r),
        );
        let Some(rep) = report else {
            let msg = if loading {
                "正在加载用量…"
            } else {
                error.unwrap_or("暂无这段时间的用量")
            };
            self.text(
                msg,
                rect(r.left, r.top + 32.0, width(r), 24.0),
                11.5,
                if error.is_some() && !loading {
                    self.pal.warning
                } else {
                    self.pal.muted
                },
            );
            return;
        };

        let mut offset = HEADER_H;
        let total = rep.tokens();
        let hero = total.map(format_count).unwrap_or_else(|| "—".into());
        draw_label_tabular(
            self.gfx,
            self.family,
            &hero,
            22.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            rect(r.left, r.top + offset, width(r) * 0.56, HERO_H),
            hex_color(self.pal.ink),
        );
        if let Some(exact) = total.filter(|&n| n >= 1_000) {
            draw_label_tabular(
                self.gfx,
                self.family,
                &format!("{} Tokens", format_grouped_int(exact)),
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                rect(
                    r.left + width(r) * 0.44,
                    r.top + offset + 6.0,
                    width(r) * 0.56,
                    22.0,
                ),
                hex_color(self.pal.muted),
            );
        }
        offset += HERO_H;

        let col_gap = 12.0;
        let col_w = (width(r) - col_gap) * 0.5;
        let cells = [
            ("输入", rep.input),
            ("输出", rep.output),
            ("缓存读取", rep.cache_read),
            ("缓存写入", rep.cache_write),
        ];
        for (idx, (label, val)) in cells.into_iter().enumerate() {
            let cx = r.left + (idx % 2) as f32 * (col_w + col_gap);
            let cy = r.top + offset + (idx / 2) as f32 * 34.0;
            self.text(label, rect(cx, cy, col_w, 15.0), 11.0, self.pal.muted);
            let val_str = val.map(format_count).unwrap_or_else(|| "—".into());
            draw_label_tabular(
                self.gfx,
                self.family,
                &val_str,
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                rect(cx, cy + 15.0, col_w, 18.0),
                hex_color(self.pal.ink),
            );
        }
        offset += GRID_H;

        self.divider(r.left, r.top + offset + 4.0, width(r));
        offset += SUMMARY_DIV_H;

        let calls = rep
            .calls
            .map(format_grouped_int)
            .unwrap_or_else(|| "—".into());
        draw_pair_row(
            self.gfx,
            self.family,
            "请求数",
            &calls,
            r.left,
            r.top + offset,
            width(r),
            hex_color(self.pal.muted),
            hex_color(self.pal.ink),
            false,
        );
        offset += ROW_H;

        let cost = rep
            .priced_cost()
            .map(format_usd)
            .unwrap_or_else(|| "—".into());
        draw_pair_row(
            self.gfx,
            self.family,
            "估算费用",
            &cost,
            r.left,
            r.top + offset,
            width(r),
            hex_color(self.pal.muted),
            hex_color(self.pal.ink),
            true,
        );
        offset += ROW_H;

        if let Some(spd) = rep.speed() {
            draw_pair_row(
                self.gfx,
                self.family,
                "平均速度",
                &format!("{spd:.1} tok/s"),
                r.left,
                r.top + offset,
                width(r),
                hex_color(self.pal.muted),
                hex_color(self.pal.ink),
                false,
            );
            offset += ROW_H;
        }
        if rep.unpriced.unwrap_or(0) > 0 {
            self.text(
                "部分请求未计价，估算费用不完整。",
                rect(r.left, r.top + offset, width(r), NOTE_H),
                10.5,
                self.pal.muted,
            );
            offset += NOTE_H;
        }
        self.text(
            USAGE_NOTE,
            rect(r.left, r.top + offset, width(r), NOTE_H),
            10.5,
            self.pal.muted,
        );
    }

    fn quota(
        &self,
        r: D2D_RECT_F,
        window: &QuotaWindow<'_>,
        selected: bool,
        used_first: bool,
    ) {
        let Some(used) = window.quota.used_percent else {
            return;
        };
        let remaining = window.quota.remaining_percent().unwrap_or(0.0);
        let display_used = window.quota.display_used_percent().unwrap_or(used);
        let (primary, fraction) = if used_first {
            (
                format!("已用 {}", format_percent_precise(Some(display_used))),
                used.clamp(0.0, 100.0),
            )
        } else {
            (
                format!("剩余 {}", format_percent_precise(Some(remaining))),
                remaining.clamp(0.0, 100.0),
            )
        };
        let mut name = private_label(&window.name);
        if remaining <= 10.0 {
            name.push_str(" · 额度低");
        }
        draw_label(
            self.gfx,
            self.family,
            &name,
            12.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            rect(r.left, r.top, width(r) - 122.0, 22.0),
            hex_color(if remaining <= 10.0 {
                self.pal.warning
            } else if selected {
                self.pal.accent
            } else {
                self.pal.ink
            }),
        );
        draw_label_tabular(
            self.gfx,
            self.family,
            &primary,
            14.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            rect(r.right - 120.0, r.top, 120.0, 22.0),
            hex_color(self.pal.ink),
        );
        let bar_col = quota_bar_color(remaining, self.pal);
        draw_segmented_bar(
            self.gfx,
            rect(r.left, r.top + 26.0, width(r), 6.0),
            hex_color(self.pal.quota_track),
            &[(fraction as f32 / 100.0, hex_color(bar_col))],
        );
        let hint = format_remaining_time(window.quota);
        let reset = format_reset(window.quota);
        let text_width = |s| measure_ui_text(self.gfx, self.family, s, 12.0, DWRITE_FONT_WEIGHT_NORMAL, 20.0);
        if text_width(&hint) + 8.0 + text_width(&reset) <= width(r) {
            self.pair(r, 39.0, &hint, &reset);
        } else {
            self.text(&hint, rect(r.left, r.top + 33.0, width(r), 18.0), 12.0, self.pal.muted);
            self.text(&reset, rect(r.left, r.top + 51.0, width(r), 18.0), 12.0, self.pal.muted);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn trend(
        &self,
        r: D2D_RECT_F,
        period: MagpiePeriod,
        metric: AiActivityMetric,
        report: Option<&GatewayUsage>,
        loading: bool,
        hits: &mut Vec<PopupHit>,
        charts: &mut ChartInput<'_>,
    ) {
        draw_card_header(
            self.gfx,
            self.family,
            self.pal,
            "活动走势",
            "",
            r.left,
            r.top + 6.0,
            width(r),
        );
        let mut y = r.top + HEADER_H;
        let metric_items: Vec<_> = AiActivityMetric::ALL
            .into_iter()
            .map(|m| (m.label().to_string(), m == metric, PopupAction::SelectAiMetric(m)))
            .collect();
        tabs::draw_row(
            self.gfx,
            self.family,
            self.pal,
            rect(r.left, y, width(r), tabs::HEIGHT),
            &metric_items,
            hits,
        );
        y += tabs::ROW_H;

        let period_items: Vec<_> = MagpiePeriod::ALL
            .into_iter()
            .map(|p| (p.label().to_string(), p == period, PopupAction::SelectAiPeriod(p)))
            .collect();
        tabs::draw_row(
            self.gfx,
            self.family,
            self.pal,
            rect(r.left, y, width(r), tabs::HEIGHT),
            &period_items,
            hits,
        );
        y += tabs::ROW_H;

        let readout_rect = rect(r.left, y, width(r), NOTE_H);
        y += NOTE_H;
        let plot_left = r.left + Y_AXIS_W + 6.0;
        let plot_rect = rect(plot_left, y, (r.right - plot_left).max(40.0), PLOT_H);
        let x_axis_top = plot_rect.bottom;

        let Some(rep) = report else {
            let msg = if loading { "正在加载…" } else { "暂无数据" };
            draw_label(
                self.gfx,
                self.family,
                msg,
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                rect(r.left, y, width(r), PLOT_H),
                hex_color(self.pal.muted),
            );
            return;
        };

        let bucket_kind = rep.bucket_kind();
        let hourly = bucket_kind == "hour";
        let granularity = match bucket_kind {
            "hour" => "按小时统计",
            "week" => "按周统计",
            _ => "按天统计",
        };
        let buckets = rep.sorted_series();
        let values: Vec<Option<f64>> = buckets
            .iter()
            .map(|pt| metric_value(metric, pt))
            .collect();

        if !values.iter().any(Option::is_some) {
            draw_label(
                self.gfx,
                self.family,
                granularity,
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                readout_rect,
                hex_color(self.pal.muted),
            );
            draw_label(
                self.gfx,
                self.family,
                "暂无数据",
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                rect(r.left, y, width(r), PLOT_H),
                hex_color(self.pal.muted),
            );
            return;
        }

        let maximum = values.iter().flatten().copied().fold(0.0f64, f64::max);
        let peak = if maximum > 0.0 { maximum } else { 1.0 };

        let (hover_x, keyboard) = charts.select(plot_rect, buckets.len());
        let plot_w = width(plot_rect).max(1.0);
        let selected_idx = keyboard.or_else(|| {
            hover_x.map(|hx| {
                (((hx - plot_rect.left) / plot_w * buckets.len() as f32).floor() as isize)
                    .clamp(0, buckets.len() as isize - 1) as usize
            })
        });

        if let Some(i) = selected_idx {
            let time_lbl = format_bucket_tooltip_time(buckets[i], i, buckets.len(), hourly);
            let val_lbl = values[i]
                .map(|v| format_metric_value(metric, v, true))
                .unwrap_or_else(|| "暂无数据".into());
            draw_label_tabular(
                self.gfx,
                self.family,
                &format!("{time_lbl} · {val_lbl}"),
                11.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                readout_rect,
                hex_color(self.pal.ink),
            );
        } else {
            draw_label(
                self.gfx,
                self.family,
                granularity,
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                readout_rect,
                hex_color(self.pal.muted),
            );
        }

        // Y-axis ticks (peak, peak/2, 0)
        let y_ticks = [
            (plot_rect.top - 2.0, format_metric_value(metric, peak, false)),
            (
                plot_rect.top + PLOT_H * 0.5 - 7.0,
                format_metric_value(metric, peak * 0.5, false),
            ),
            (plot_rect.bottom - 13.0, "0".into()),
        ];
        for (ty, label) in y_ticks {
            draw_label_tabular(
                self.gfx,
                self.family,
                &label,
                10.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                rect(r.left, ty, Y_AXIS_W, 14.0),
                hex_color(self.pal.muted),
            );
        }

        // 3 horizontal hairline dividers matching XStats UsageBarChart
        for gy in [plot_rect.top + 0.5, plot_rect.top + PLOT_H * 0.5, plot_rect.bottom - 0.5] {
            self.divider(plot_rect.left, gy, plot_w);
        }

        // Bars
        let slot_w = plot_w / buckets.len() as f32;
        let bar_gap = if slot_w >= 8.0 { 2.0 } else { 1.0 };
        let bar_w = (slot_w - bar_gap).clamp(2.0, 18.0);
        let base_hex = chart_color(self.pal);
        let hc = crate::theme::system_high_contrast();
        let bar_fill = if hc {
            hex_color(base_hex)
        } else {
            hex_with_alpha(base_hex, 0.82)
        };
        let active_fill = hex_color(if contrast(self.pal.accent, self.pal.card) >= 3.0 {
            self.pal.accent
        } else {
            base_hex
        });
        let hover_slot_fill = hex_with_alpha(self.pal.accent, 0.12);

        for (i, val) in values.iter().enumerate() {
            let slot_left = plot_rect.left + i as f32 * slot_w;
            let is_sel = selected_idx == Some(i);
            if is_sel {
                if let Ok(b) = self.gfx.brush(hover_slot_fill) {
                    unsafe {
                        self.gfx.dc_target.FillRectangle(
                            &D2D_RECT_F {
                                left: slot_left,
                                top: plot_rect.top,
                                right: slot_left + slot_w,
                                bottom: plot_rect.bottom,
                            },
                            &b,
                        );
                    }
                }
            }
            if let Some(v) = val.filter(|&v| v > 0.0) {
                let bh = ((v / peak) as f32 * (PLOT_H - 2.0)).max(2.0).min(PLOT_H - 2.0);
                let bx = slot_left + (slot_w - bar_w) * 0.5;
                let bar = D2D_RECT_F {
                    left: bx,
                    top: plot_rect.bottom - 1.0 - bh,
                    right: bx + bar_w,
                    bottom: plot_rect.bottom - 1.0,
                };
                if let Ok(b) = self.gfx.brush(if is_sel { active_fill } else { bar_fill }) {
                    unsafe {
                        self.gfx
                            .dc_target
                            .FillRoundedRectangle(&round_rect(bar, 2.0f32.min(bar_w * 0.5)), &b);
                    }
                }
            }
        }

        // X-axis tick labels
        let ticks = x_tick_indices(buckets.len());
        let tick_w = 42.0;
        for (pos, &idx) in ticks.iter().enumerate() {
            let lbl = format_bucket_axis_time(buckets[idx], idx, buckets.len(), hourly);
            let center = plot_rect.left + (idx as f32 + 0.5) * slot_w;
            let (left, align) = if ticks.len() == 1 {
                (plot_rect.left, DWRITE_TEXT_ALIGNMENT_CENTER)
            } else if pos == 0 {
                (plot_rect.left, DWRITE_TEXT_ALIGNMENT_LEADING)
            } else if pos + 1 == ticks.len() {
                (plot_rect.right - tick_w, DWRITE_TEXT_ALIGNMENT_TRAILING)
            } else {
                (
                    (center - tick_w * 0.5).clamp(plot_rect.left, plot_rect.right - tick_w),
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )
            };
            let w_box = if ticks.len() == 1 { plot_w } else { tick_w };
            draw_label_tabular(
                self.gfx,
                self.family,
                &lbl,
                10.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                align,
                rect(left, x_axis_top + 2.0, w_box, X_AXIS_H - 2.0),
                hex_color(self.pal.muted),
            );
        }
    }
}

fn metric_value(metric: AiActivityMetric, pt: &UsagePoint) -> Option<f64> {
    match metric {
        AiActivityMetric::Tokens => pt.tokens().map(|n| n as f64),
        AiActivityMetric::Cost => pt.valid_cost(),
        AiActivityMetric::Calls => pt.valid_calls().map(|n| n as f64),
        AiActivityMetric::Speed => pt.speed(),
    }
}

fn format_metric_value(metric: AiActivityMetric, value: f64, exact: bool) -> String {
    match metric {
        AiActivityMetric::Tokens => {
            let count = value.round().max(0.0) as i64;
            if exact {
                format!("{} Tokens", format_grouped_int(count))
            } else {
                format_count(count)
            }
        }
        AiActivityMetric::Calls => {
            let count = value.round().max(0.0) as i64;
            if exact {
                format!("{} 请求", format_grouped_int(count))
            } else {
                format_count(count)
            }
        }
        AiActivityMetric::Cost => {
            if exact {
                format_usd(value)
            } else if value >= 100.0 {
                format!("${value:.0}")
            } else if value >= 1.0 {
                format!("${value:.1}")
            } else {
                format!("${value:.2}")
            }
        }
        AiActivityMetric::Speed => {
            if exact {
                format!("{value:.1} tok/s")
            } else {
                format!("{value:.0}/s")
            }
        }
    }
}

fn format_bucket_axis_time(pt: &UsagePoint, idx: usize, total: usize, hourly: bool) -> String {
    if let Some(dt) = pt
        .time
        .as_deref()
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
        .map(|dt| dt.with_timezone(&Local))
    {
        return dt.format(if hourly { "%H:%M" } else { "%m/%d" }).to_string();
    }
    if total == 7 {
        if idx == 0 {
            return "6 天前".into();
        }
        if idx == 6 {
            return "今天".into();
        }
        return format!("{} 天前", 6 - idx);
    }
    format!("{}", idx + 1)
}

fn format_bucket_tooltip_time(pt: &UsagePoint, idx: usize, total: usize, hourly: bool) -> String {
    if let Some(dt) = pt
        .time
        .as_deref()
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
        .map(|dt| dt.with_timezone(&Local))
    {
        return dt
            .format(if hourly { "%m/%d %H:%M" } else { "%m/%d" })
            .to_string();
    }
    format_bucket_axis_time(pt, idx, total, hourly)
}

fn x_tick_indices(count: usize) -> Vec<usize> {
    if count == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![0];
    }
    let mut out = if count == 7 {
        vec![0, 2, 4, 6]
    } else if count <= 4 {
        (0..count).collect()
    } else {
        vec![0, count / 2, count - 1]
    };
    out.sort_unstable();
    out.dedup();
    out
}

fn private_label(text: &str) -> String {
    text.split_whitespace()
        .map(mask_email)
        .collect::<Vec<_>>()
        .join(" ")
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

fn width(r: D2D_RECT_F) -> f32 {
    r.right - r.left
}

fn quota_bar_color(remaining: f64, pal: &Palette) -> &str {
    let preferred = if remaining <= 10.0 {
        pal.danger
    } else if remaining <= 20.0 {
        pal.chart_coral
    } else if remaining < 40.0 {
        pal.warning
    } else if remaining < 80.0 {
        pal.chart_blue
    } else {
        pal.chart_mint
    };
    [preferred, pal.accent, pal.ink]
        .into_iter()
        .find(|color| contrast(color, pal.quota_track) >= 3.0 && contrast(color, pal.card) >= 3.0)
        .unwrap_or(pal.ink)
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
    use crate::ai::model::Quota;
    const OVERVIEW: &str = "ai:@overview";

    #[test]
    fn accounts_group_by_provider_and_select_clicked_provider_and_window() {
        let mut ai = AiModule::new();
        let prefs = Prefs::default();
        for name in ["First", "Second", "Third"] {
            ai.services.push(Service {
                provider: name.into(),
                name: name.into(),
                limits: [300, 1440, 10080, 43200]
                    .map(|minutes| Quota {
                        window_minutes: minutes,
                        used_percent: Some(60.0),
                        resets_at: now_unix() + 3600,
                        ..Quota::default()
                    })
                    .to_vec(),
                ..Service::default()
            });
        }
        let view = cards(&ai, &prefs, "ai:THIRD:43200:1");
        assert_eq!(view.len(), 1);
        let Card::Accounts {
            providers,
            active_provider,
            accounts,
        } = &view[0]
        else {
            panic!("accounts card first");
        };
        assert_eq!(providers, &["First", "Second", "Third"]);
        assert_eq!(*active_provider, "Third");
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].0.name, "Third");
        assert_eq!(accounts[0].1.len(), 4);
        assert_eq!(accounts[0].1[0].key, "ai:THIRD:43200:1");
    }

    #[test]
    fn switching_active_provider_filters_without_refetch() {
        let mut ai = AiModule::new();
        let prefs = Prefs::default();
        ai.services = vec![
            Service {
                provider: "Codex".into(),
                name: "Codex".into(),
                limits: vec![Quota {
                    window_minutes: 300,
                    used_percent: Some(30.0),
                    resets_at: now_unix() + 3600,
                    ..Default::default()
                }],
                ..Default::default()
            },
            Service {
                provider: "OpenRouter".into(),
                name: "OpenRouter".into(),
                balance: Some("$-0.04".into()),
                ..Default::default()
            },
        ];
        ai.active_provider = Some("OpenRouter".into());
        let view = cards(&ai, &prefs, OVERVIEW);
        let Card::Accounts {
            active_provider,
            accounts,
            ..
        } = &view[0]
        else {
            panic!("accounts card");
        };
        assert_eq!(*active_provider, "OpenRouter");
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].0.name, "OpenRouter");
    }

    #[test]
    fn gateway_cards_respect_layout_order_and_visibility() {
        let mut ai = AiModule::new();
        let mut prefs = Prefs::default();
        ai.services = vec![
            Service {
                provider: "OpenRouter".into(),
                name: "OpenRouter".into(),
                balance: Some("$1".into()),
                ..Default::default()
            };
            2
        ];
        ai.week = Some(GatewayUsage {
            series: vec![
                UsagePoint {
                    input: Some(10),
                    output: Some(5),
                    ..Default::default()
                };
                7
            ],
            ..Default::default()
        });
        assert!(matches!(
            cards(&ai, &prefs, OVERVIEW).as_slice(),
            [Card::Accounts { .. }, Card::Summary { .. }, Card::Trend { .. }]
        ));
        prefs.move_card(OVERVIEW, "trend", "summary", false);
        assert!(matches!(cards(&ai, &prefs, OVERVIEW)[1], Card::Trend { .. }));
        prefs.toggle_card(OVERVIEW, "summary");
        assert_eq!(cards(&ai, &prefs, OVERVIEW).len(), 2);
    }

    #[test]
    fn gateway_error_is_not_duplicated_by_an_empty_state() {
        let mut ai = AiModule::new();
        let prefs = Prefs::default();
        assert_eq!(body_height(&ai, &prefs, OVERVIEW), MESSAGE_H + GAP);
        ai.warnings.push("Magpie · 连接失败".into());
        assert_eq!(body_height(&ai, &prefs, OVERVIEW), MESSAGE_H + GAP);
        let day = Local::now().date_naive();
        ai.today = Some(GatewayUsage {
            requested_day: day.pred_opt(),
            ..Default::default()
        });
        assert_eq!(body_height(&ai, &prefs, OVERVIEW), MESSAGE_H + GAP);
        ai.today.as_mut().unwrap().requested_day = Some(day);
        assert!(body_height(&ai, &prefs, OVERVIEW) > MESSAGE_H + TREND_H);
    }

    #[test]
    fn narrow_usage_card_fits_countdown_reset_and_note_at_max_font_size() {
        let mut gfx = Graphics::new().unwrap();
        gfx.ui_font_scale = 14.0 / 12.0;
        let inner = 244.0 - 4.0 * CARD_PAD;
        for text in ["23 小时 59 分后", "12/27 21:42 重置"] {
            assert!(measure_ui_text(&gfx, None, text, 12.0, DWRITE_FONT_WEIGHT_NORMAL, 18.0)
                <= inner);
        }
        assert!(measure_ui_text(&gfx, None, USAGE_NOTE, 10.5, DWRITE_FONT_WEIGHT_NORMAL, NOTE_H) <= inner);
    }

    #[test]
    fn private_label_masks_email_in_account_name() {
        assert_eq!(
            private_label("账号 alice@example.com"),
            "账号 a***@example.com"
        );
    }

    #[test]
    fn theme_chart_and_quota_bar_marks_have_contrast() {
        for mode in [1, 2] {
            for scheme in 0..=3 {
                let pal = crate::theme::palette_with_scheme(mode, scheme);
                let mark = chart_color(&pal);
                assert!(contrast(mark, pal.card) >= 3.0);
                assert!(contrast(mark, pal.quota_track) >= 3.0);
                for rem in [5.0, 15.0, 30.0, 60.0, 90.0] {
                    let bar = quota_bar_color(rem, &pal);
                    assert!(contrast(bar, pal.card) >= 3.0);
                    assert!(contrast(bar, pal.quota_track) >= 3.0);
                }
            }
        }
    }
}
