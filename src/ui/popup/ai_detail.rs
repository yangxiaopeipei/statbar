use super::*;
use crate::ai::magpie::{GatewayUsage, MagpiePeriod, UsagePoint, UsageScope};
use crate::ai::model::{now_unix, Service};
use crate::ai::{
    format_count, format_grouped_int, format_local_date_smart, format_plan,
    format_remaining_time, format_reset, format_usd, mask_email, quota_windows, AiActivityMetric,
    QuotaWindow,
};
use crate::theme::contrast;
use chrono::{DateTime, Local};

const GAP: f32 = chrome::SECTION_GAP;
const HEADER_H: f32 = chrome::SECTION_HEADER_H + 4.0;
const ACCT_HEADER_H: f32 = 26.0;
const ACCT_DIVIDER_H: f32 = 12.0;
const BALANCE_H: f32 = 46.0;
const WINDOW_H: f32 = 46.0;
const ROW_H: f32 = 22.0;
const MODEL_ROW_H: f32 = 24.0;
const CARD_BOTTOM_PAD: f32 = 2.0;
const MESSAGE_H: f32 = 64.0;
const TOTALS_H: f32 = 50.0;
const EMPTY_H: f32 = HEADER_H + 30.0;
const NOTE_H: f32 = 18.0;
pub(super) const ALL_SERVICES: &str = "全部服务";
const PLOT_H: f32 = 76.0;
const PLOT_TOP_GAP: f32 = 8.0;
const X_AXIS_H: f32 = 18.0;
const Y_AXIS_W: f32 = 48.0;
const TREND_H: f32 = HEADER_H + PLOT_TOP_GAP + PLOT_H + X_AXIS_H + CARD_BOTTOM_PAD;

enum Card<'a> {
    Accounts(Vec<Account<'a>>),
    Summary(&'a GatewayUsage),
    Trend(&'a GatewayUsage, Option<f64>),
    Models(&'a [UsagePoint]),
    Empty { title: &'static str, state: UsageState<'a> },
    Message(&'a str, &'a str, bool),
}

enum UsageState<'a> {
    Loading,
    Error(&'a str),
    Unavailable,
    NoActivity { message: &'static str, period: Option<MagpiePeriod> },
}

struct Account<'a> {
    service: &'a Service,
    primary: Option<QuotaWindow<'a>>,
    windows: Vec<QuotaWindow<'a>>,
    focused: bool,
    identity: Option<(&'a str, &'a str)>,
}

impl<'a> Account<'a> {
    fn new(service: &'a Service, section: &str, focused: bool) -> Self {
        let mut windows = quota_windows(service);
        let primary = if focused && !windows.is_empty() {
            let index = windows.iter().position(|w| w.key == section).unwrap_or(0);
            Some(windows.remove(index))
        } else {
            None
        };
        let alias = service.alias.as_deref().filter(|s| focused && !s.trim().is_empty()
            && !s.eq_ignore_ascii_case(&service.name) && !s.eq_ignore_ascii_case(service.provider_name()));
        let user = service.user.as_deref().filter(|u| (!focused || service.account > 0)
            && !service.display_name().contains(*u));
        let identity = match (alias, user) {
            (Some(alias), Some(user)) => Some((alias, user)),
            (Some(name), None) | (None, Some(name)) => Some(("账号", name)),
            (None, None) => None,
        };
        Self { service, primary, windows, focused, identity }
    }

    fn separate_balance(&self) -> bool {
        self.service.balance.is_some() && if self.focused {
            self.primary.is_some() && self.service.until > 0
        } else {
            self.service.plan.is_some()
        }
    }

    fn details_height(&self) -> f32 {
        let rows = usize::from(self.identity.is_some())
            + usize::from(self.separate_balance())
            + usize::from(self.primary.is_none() && self.service.until > 0)
            + usize::from(self.service.reset_count.is_some_and(|n| n > 0));
        WINDOW_H * self.windows.len() as f32 + ROW_H * rows as f32
    }

    fn height(&self) -> f32 {
        let top = if self.primary.is_some() {
            RING_TREND_TOP
        } else if self.focused {
            BALANCE_H
        } else {
            ACCT_HEADER_H
        };
        top + self.details_height()
    }
}

impl Card<'_> {
    fn height(&self) -> f32 {
        match self {
            Self::Accounts(accounts) => accounts.iter().map(Account::height).sum::<f32>()
                + ACCT_DIVIDER_H * accounts.len().saturating_sub(1) as f32,
            Self::Summary(rep) => {
                let detail_rows = 3 + usize::from(rep.speed().is_some());
                let unpriced_h = if rep.unpriced.unwrap_or(0) > 0 { NOTE_H } else { 0.0 };
                HEADER_H + TOTALS_H + ROW_H * detail_rows as f32 + unpriced_h + CARD_BOTTOM_PAD
            }
            Self::Trend(_, Some(peak)) if *peak > 0.0 => TREND_H,
            Self::Models(models) => HEADER_H + MODEL_ROW_H * models.len() as f32 + CARD_BOTTOM_PAD,
            Self::Trend(..) | Self::Empty { .. } => EMPTY_H,
            Self::Message(..) => MESSAGE_H,
        }
    }

    fn gap(&self) -> f32 {
        // The shared ring overview already includes its bottom margin.
        match self {
            Self::Accounts(accounts) if matches!(accounts.as_slice(),
                [a] if a.primary.is_some() && a.details_height() == 0.0) => 0.0,
            _ => GAP,
        }
    }
}

pub(super) fn subscription_name(service: &Service) -> String {
    let name = private_label(service.provider_name());
    if service.account > 0 {
        format!("{name} #{}", service.account)
    } else {
        name
    }
}

pub(super) fn provider_label(ai: &AiModule, section: &str) -> Option<String> {
    ai.subscriptions().next()?;
    Some(ai.selected_service(section).map_or_else(|| ALL_SERVICES.to_owned(), subscription_name))
}

pub(super) fn settings_target(ai: &AiModule, section: &str) -> String {
    ai.selected_service(section)
        .and_then(|service| Account::new(service, section, true).primary)
        .map_or_else(|| SOURCES_KEY.to_owned(), |window| window.key)
}

fn cards<'a>(ai: &'a AiModule, prefs: &Prefs, section: &str) -> Vec<Card<'a>> {
    let mut cards = Vec::new();
    let accounts = match ai.selected_service(section) {
        Some(service) => vec![Account::new(service, section, true)],
        None => ai.subscriptions().map(|s| Account::new(s, section, false)).collect(),
    };
    let has_accounts = !accounts.is_empty();
    if has_accounts {
        cards.push(Card::Accounts(accounts));
    } else if ai.warnings.is_empty() {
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

    let request = ai.usage_request(section);
    let usage = ai.usage_for(&request);
    let loading = ai.detail_loading(&request);
    let error = ai.detail_error(&request);
    let has_any_usage = usage.is_some()
        || ai.today().is_some()
        || ai.week.is_some()
        || ai.month.is_some()
        || ai.all.is_some()
        || loading
        || error.is_some();

    if !has_any_usage && (!has_accounts || !ai.warnings.is_empty()) {
        return cards;
    }
    let quiet = usage.is_some_and(GatewayUsage::is_empty);
    let mut shortcut = quiet.then_some(request.period);
    for id in prefs.card_order(section) {
        if id == "account" || !prefs.card_visible(section, id) {
            continue;
        }
        let (title, message) = match id {
            "summary" => ("Token 用量", "0 Token · 0 次请求"),
            "trend" => ("活动走势", "暂无走势数据"),
            "models" => ("模型用量", "暂无模型明细"),
            _ => continue,
        };
        // Loading or failure applies to the whole request, not each individual section.
        let Some(report) = usage else {
            let state = if loading {
                UsageState::Loading
            } else if let Some(message) = error {
                UsageState::Error(message)
            } else {
                UsageState::Unavailable
            };
            cards.push(Card::Empty { title, state });
            break;
        };
        match id {
            "summary" if !quiet => cards.push(Card::Summary(report)),
            "trend" if !quiet => {
                let peak = observed_peak(report.series.iter().filter_map(|p| metric_value(ai.active_metric, p)));
                cards.push(Card::Trend(report, peak));
            }
            "models" if !report.models.is_empty() => cards.push(Card::Models(&report.models)),
            _ => cards.push(Card::Empty {
                title,
                state: UsageState::NoActivity { message, period: shortcut.take() },
            }),
        }
    }
    cards
}

pub(super) fn body_height(ai: &AiModule, prefs: &Prefs, section: &str) -> f32 {
    cards(ai, prefs, section)
        .iter()
        .map(|card| card.height() + card.gap())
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
    menu: Option<MenuKind>,
    hits: &mut Vec<PopupHit>,
    charts: &mut ChartInput<'_>,
) {
    let request = ai.usage_request(section);
    let ui = Detail { gfx, family, pal, prefs, scope: request.scope };
    let mut period = Some(HeaderSlot::Selector {
        label: request.period.label(),
        kind: MenuKind::AiPeriod,
        open: menu == Some(MenuKind::AiPeriod),
    });
    let mut scope = Some(HeaderSlot::Meta(ui.scope_label()));
    for card in cards(ai, prefs, section) {
        let height = card.height();
        let gap = card.gap();
        let inner = rect(x + 2.0, y, cw - 4.0, height);
        let title = match &card {
            Card::Summary(..) => Some("Token 用量"),
            Card::Trend(..) => Some("活动走势"),
            Card::Models(..) => Some("模型用量"),
            Card::Empty { title, .. } => Some(*title),
            _ => None,
        };
        if let Some(title) = title {
            // Only the first visible usage section owns the shared period control.
            let (left, right) = if matches!(card, Card::Trend(..)) {
                let metric = HeaderSlot::Selector {
                    label: ai.active_metric.label(),
                    kind: MenuKind::AiMetric,
                    open: menu == Some(MenuKind::AiMetric),
                };
                match period.take() {
                    Some(period) => (metric, period),
                    None => (HeaderSlot::Empty, metric),
                }
            } else {
                (scope.take().unwrap_or(HeaderSlot::Empty), period.take().unwrap_or(HeaderSlot::Empty))
            };
            draw_section_header(gfx, family, pal, prefs, title, left, right, inner.left, y, width(inner), hits);
        }
        match card {
            Card::Accounts(accounts) => ui.accounts(inner, &accounts, section),
            Card::Empty { state, .. } => ui.empty(inner, state, hits),
            Card::Summary(report) => ui.summary(inner, report),
            Card::Trend(report, peak) => {
                // A leading chart uses both header slots for controls. Keep its scope visible
                // even when the other usage sections have been hidden.
                ui.trend(inner, ai.active_metric, report, peak, scope.take().is_some(), charts);
            }
            Card::Models(models) => ui.models(inner, models),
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
        y += height + gap;
    }
}

struct Detail<'a> {
    gfx: &'a Graphics,
    family: Option<&'a str>,
    pal: &'a Palette,
    prefs: &'a Prefs,
    scope: UsageScope,
}

impl Detail<'_> {
    fn models(&self, r: D2D_RECT_F, models: &[UsagePoint]) {
        let pal = self.pal;
        let colors = [pal.chart_blue, pal.chart_purple, pal.chart_mint, pal.chart_amber,
            pal.chart_coral, pal.chart_pink];
        let mut value_w = 0.0f32;
        let mut name_w = 0.0f32;
        let mut peak = 1i64;
        let rows: Vec<_> = models.iter().map(|m| {
            let tokens = m.tokens();
            let value = tokens.map(format_count).unwrap_or_else(|| "—".into());
            let name = if self.scope == UsageScope::All {
                private_label(&m.model_label())
            } else {
                private_label(m.model.as_deref().unwrap_or("—"))
            };
            peak = peak.max(tokens.unwrap_or(0));
            value_w = value_w.max(measure_tabular(self.gfx, self.family, &value, 12.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD, 20.0) + 3.0);
            name_w = name_w.max(measure_ui_text(self.gfx, self.family, &name, 12.0,
                DWRITE_FONT_WEIGHT_NORMAL, 20.0));
            (name, value, tokens.unwrap_or(0))
        }).collect();

        // Comparing bars is useful only for multiple models. Give long names priority.
        let value_left = r.right - value_w.min(width(r) * 0.32);
        let bar_right = value_left - 8.0;
        let bar_w = (bar_right - r.left - name_w - 21.0).min(60.0);
        let compare = rows.len() > 1 && bar_w >= 34.0;
        let (left, right) = if compare {
            (r.left + 11.0, bar_right - bar_w - 8.0)
        } else {
            (r.left, bar_right)
        };
        for (i, (name, value, tokens)) in rows.iter().enumerate() {
            let cy = r.top + HEADER_H + MODEL_ROW_H * (i as f32 + 0.5);
            if compare {
                let col = hex_color(chart_mark(colors[i % colors.len()], pal));
                chart_dot(self.gfx, D2D_POINT_2F { x: r.left + 3.5, y: cy }, 3.0, col);
                let fraction = if *tokens == 0 { 0.0 } else { (*tokens as f32 / peak as f32).max(1.0 / bar_w) };
                draw_inline_bar(self.gfx, pal, rect(bar_right - bar_w, cy - 2.5, bar_w, 5.0), fraction, col);
            }
            draw_label(self.gfx, self.family, name, 12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
                rect(left, cy - 10.0, right - left, 20.0), hex_color(pal.ink));
            draw_label_tabular(self.gfx, self.family, value, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_TRAILING, rect(value_left, cy - 10.0, r.right - value_left, 20.0),
                hex_color(pal.ink));
        }
    }

    fn scope_label(&self) -> &'static str {
        match &self.scope {
            UsageScope::All => ALL_SERVICES,
            UsageScope::Subscription { account: None, .. } => "服务商合计",
            UsageScope::Subscription { account: Some(_), .. } => "当前订阅",
        }
    }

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

    fn accounts(&self, inner: D2D_RECT_F, accounts: &[Account<'_>], section: &str) {
        let mut offset = 0.0;
        let now = now_unix();
        for (i, account) in accounts.iter().enumerate() {
            let service = account.service;
            if i > 0 {
                self.divider(inner.left, inner.top + offset + ACCT_DIVIDER_H * 0.5, width(inner));
                offset += ACCT_DIVIDER_H;
            }
            let start = offset;
            if let Some(window) = &account.primary {
                self.quota_overview(inner, window, service);
                offset += RING_TREND_TOP;
            } else if account.focused {
                let amount = service.balance.as_deref().unwrap_or("—");
                let plan = private_label(&format_plan(service.plan.as_deref()));
                self.pair(inner, offset, "账户余额", &plan);
                draw_label_tabular(
                    self.gfx, self.family, &private_label(amount), 18.0, DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_TEXT_ALIGNMENT_LEADING, rect(inner.left, inner.top + offset + 20.0, width(inner), 26.0),
                    hex_color(self.pal.ink),
                );
                offset += BALANCE_H;
            } else {
                self.account_name(inner, offset, service);
                offset += ACCT_HEADER_H;
            }
            if let Some((label, value)) = account.identity {
                self.pair(inner, offset, &private_label(label), &private_label(value));
                offset += ROW_H;
            }
            for window in &account.windows {
                self.quota(rect(inner.left, inner.top + offset, width(inner), WINDOW_H),
                    window, window.key == section);
                offset += WINDOW_H;
            }
            if account.separate_balance() {
                if let Some(amount) = service.balance.as_deref() {
                    self.pair(inner, offset, "账户余额", &private_label(amount));
                    offset += ROW_H;
                }
            }
            if account.primary.is_none() && service.until > 0 {
                self.pair(inner, offset, "套餐有效期", &format_local_date_smart(service.until));
                offset += ROW_H;
            }
            if let Some(n) = service.reset_count.filter(|&n| n > 0) {
                if service.reset_until > now {
                    self.pair(inner, offset, &format!("重置卡 {n} 张"),
                        &format!("最早到期 {}", format_local_date_smart(service.reset_until)));
                } else {
                    self.pair(inner, offset, "重置卡", &format!("{n} 张"));
                }
                offset += ROW_H;
            }
            debug_assert_eq!(offset - start, account.height());
        }
    }

    fn quota_overview(&self, r: D2D_RECT_F, window: &QuotaWindow<'_>, service: &Service) {
        let q = window.quota;
        let remaining = q.remaining_percent().unwrap_or(0.0);
        let used = self.prefs.show_used_quota;
        let value = if used { q.display_used_percent() } else { Some(remaining) };
        let fraction = if used { q.used_percent.unwrap_or(0.0) } else { remaining };
        let color = hex_color(quota_bar_color(remaining, self.pal));
        let compact = width(r) < 252.0 * self.gfx.ui_font_scale;
        let diameter = if compact { 84.0 } else { 104.0 };
        let (cx, mut left) = hero_split(r.left, r.right, diameter);
        if compact {
            left = cx + diameter * 0.5 + 10.0;
        }
        draw_hero_ring(
            self.gfx, self.family, self.pal, cx, r.top + RING_OVERVIEW_H * 0.5, diameter,
            if compact { 8.5 } else { 10.5 }, &[(fraction as f32 / 100.0, color)],
            &format_percent_precise(value), if used { "已用额度" } else { "剩余额度" },
        );

        let plan = private_label(&format_plan(service.plan.as_deref()));
        let mut name = private_label(&window.name);
        if remaining <= 10.0 {
            name.push_str(" · 额度低");
        }
        let mut items = vec![HeroKpi {
            value: name, caption: &plan, accent: color,
            value_ink: (remaining <= 10.0).then_some(self.pal.danger),
        }];
        let reset = format_reset(q);
        items.push(HeroKpi {
            value: if q.no_expiry { "未提供".into() } else { format_remaining_time(q) },
            caption: if q.no_expiry { "重置时间" } else { &reset },
            accent: hex_color(self.pal.muted),
            value_ink: None,
        });
        let expiry_caption;
        if service.until > 0 {
            let expiry = format_local_date_smart(service.until);
            let width = measure_tabular(self.gfx, self.family, &expiry, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 16.5);
            let (date, caption) = match expiry.split_once(' ') {
                Some((date, time)) if width + 12.0 > r.right - left => {
                    expiry_caption = format!("{time} 到期");
                    (date, expiry_caption.as_str())
                }
                _ => (expiry.as_str(), "套餐有效期"),
            };
            items.push(HeroKpi {
                value: date.into(),
                caption,
                accent: hex_color(self.pal.muted),
                value_ink: None,
            });
        } else if let Some(amount) = &service.balance {
            items.push(HeroKpi {
                value: private_label(amount), caption: "账户余额",
                accent: hex_color(self.pal.muted), value_ink: None,
            });
        }
        draw_hero_kpi_stack(
            self.gfx, self.family, self.pal,
            rect(left, r.top + 8.0, r.right - left, RING_OVERVIEW_H - 16.0), &items,
        );
    }

    fn account_name(&self, inner: D2D_RECT_F, offset: f32, service: &Service) {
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
    }

    fn empty(&self, r: D2D_RECT_F, state: UsageState<'_>, hits: &mut Vec<PopupHit>) {
        let row = rect(r.left, r.top + HEADER_H, width(r), EMPTY_H - HEADER_H);
        let (message, action) = match state {
            UsageState::Loading => ("正在加载用量…", None),
            UsageState::Error(error) => (error, None),
            UsageState::Unavailable => ("用量暂不可用", None),
            UsageState::NoActivity { message, period } => (message, match period {
                Some(MagpiePeriod::Today) => Some(("查看近 7 天", MagpiePeriod::Week)),
                Some(MagpiePeriod::Week) => Some(("查看近 30 天", MagpiePeriod::Month)),
                Some(MagpiePeriod::Month) => Some(("查看累计", MagpiePeriod::All)),
                _ => None,
            }),
        };
        let mut end = row.right;
        if let Some((label, target)) = action {
            let w = measure_ui_text(self.gfx, self.family, label, 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, 24.0) + 22.0;
            let link = rect(row.right - w, row.top + 3.0, w, 24.0);
            let ink = hex_color(self.pal.accent);
            draw_label(self.gfx, self.family, label, 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_TRAILING, D2D_RECT_F { right: link.right - 14.0, ..link }, ink);
            draw_vector_icon(self.gfx, Icon::ChevronRight, 10.0, D2D_RECT_F { left: link.right - 10.0, ..link }, ink);
            hits.push(PopupHit { rect: link, action: PopupAction::SelectAiPeriod(target) });
            end = link.left - 6.0;
        }
        self.text(message, D2D_RECT_F { right: end, ..row }, 11.5,
            if matches!(state, UsageState::Error(_)) { self.pal.warning } else { self.pal.muted });
    }

    fn summary(&self, r: D2D_RECT_F, rep: &GatewayUsage) {
        let mut offset = HEADER_H;
        let total = rep.tokens();
        let cost = rep.priced_cost().map(format_usd).unwrap_or_else(|| "—".into());
        let mut count = total.map(format_grouped_int).unwrap_or_else(|| "—".into());
        let measure = |s: &str, size| {
            measure_tabular(self.gfx, self.family, s, size, DWRITE_FONT_WEIGHT_SEMI_BOLD, 26.0) + 3.0
        };
        let available = width(r) - 12.0;
        let fit = |count: &str, sizes: &[f32]| {
            sizes.iter().copied().find(|&size| measure(count, size) + measure(&cost, size) <= available)
        };
        let size = fit(&count, &[19.0, 16.0]).unwrap_or_else(|| {
            count = total.map(format_count).unwrap_or_else(|| "—".into());
            fit(&count, &[16.0, 14.0]).unwrap_or(12.0)
        });
        let cost_w = measure(&cost, size).max(available * 0.4)
            .min(available - measure(&count, size)).max(0.0);
        let count_label = if available - cost_w < 90.0 * self.gfx.ui_font_scale {
            "不含缓存"
        } else {
            "总量（不含缓存）"
        };
        for (value, label, left, w, align) in [
            (&count, count_label, r.left, available - cost_w, DWRITE_TEXT_ALIGNMENT_LEADING),
            (&cost, "估算费用", r.right - cost_w, cost_w, DWRITE_TEXT_ALIGNMENT_TRAILING),
        ] {
            draw_label_tabular(self.gfx, self.family, value, size, DWRITE_FONT_WEIGHT_SEMI_BOLD,
                align, rect(left, r.top + offset, w, 26.0), hex_color(self.pal.ink));
            draw_label(self.gfx, self.family, label, 11.0, DWRITE_FONT_WEIGHT_NORMAL, align,
                rect(left, r.top + offset + 26.0, w, 18.0), hex_color(self.pal.muted));
        }
        offset += TOTALS_H;

        let mut row = |label, value: String| {
            draw_pair_row(self.gfx, self.family, label, &value, r.left, r.top + offset, width(r),
                hex_color(self.pal.muted), hex_color(self.pal.ink), false);
            offset += ROW_H;
        };
        let fmt = |v: Option<i64>| v.map(format_count).unwrap_or_else(|| "—".into());
        row("输入 / 输出", format!("{} / {}", fmt(rep.input), fmt(rep.output)));
        row("缓存读取 / 写入", format!("{} / {}", fmt(rep.cache_read), fmt(rep.cache_write)));
        row("请求数", rep.calls.map(format_grouped_int).unwrap_or_else(|| "—".into()));
        if let Some(speed) = rep.speed() {
            row("平均速度", format!("{speed:.1} tok/s"));
        }
        if rep.unpriced.unwrap_or(0) > 0 {
            self.text("部分请求未计价，估算费用不完整。",
                rect(r.left, r.top + offset, width(r), NOTE_H), 10.5, self.pal.muted);
        }
    }

    fn quota(&self, r: D2D_RECT_F, window: &QuotaWindow<'_>, selected: bool) {
        let q = window.quota;
        let remaining = q.remaining_percent().unwrap_or(0.0);
        let (value, fraction) = if self.prefs.show_used_quota {
            (format!("已用 {}", format_percent_precise(q.display_used_percent())), q.used_percent.unwrap_or(0.0))
        } else {
            (format!("剩余 {}", format_percent_precise(Some(remaining))), remaining)
        };
        let mut name = private_label(&window.name);
        let ink = if remaining <= 10.0 {
            name.push_str(" · 额度低");
            self.pal.danger
        } else if selected {
            self.pal.accent
        } else {
            self.pal.ink
        };
        let value_w = (measure_tabular(self.gfx, self.family, &value, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, 20.0) + 3.0)
            .min(width(r) * 0.6);
        let name_w = measure_ui_text(self.gfx, self.family, &name, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 20.0);
        let bar_l = r.left + (112.0 * self.gfx.ui_font_scale).max(name_w + 9.0);
        let bar_r = r.right - (82.0 * self.gfx.ui_font_scale).max(value_w + 8.0);
        let show_bar = bar_r - bar_l >= 40.0;
        let name_end = if show_bar { bar_l } else { r.right - value_w };
        draw_label(self.gfx, self.family, &name, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING, rect(r.left, r.top, name_end - r.left - 6.0, 20.0), hex_color(ink));
        if show_bar {
            draw_inline_bar(self.gfx, self.pal, rect(bar_l, r.top + 7.5, bar_r - bar_l, 5.0),
                fraction as f32 / 100.0, hex_color(quota_bar_color(remaining, self.pal)));
        }
        draw_label_tabular(self.gfx, self.family, &value, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_TRAILING, rect(r.right - value_w, r.top, value_w, 20.0), hex_color(self.pal.ink));

        let hint = format_remaining_time(q);
        let reset = format_reset(q);
        let time_w = measure_tabular(self.gfx, self.family, &reset, 11.0, DWRITE_FONT_WEIGHT_NORMAL, 18.0) + 2.0;
        let muted = hex_color(self.pal.muted);
        draw_label_tabular(self.gfx, self.family, &hint, 11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
            rect(r.left, r.top + 19.0, width(r) - time_w - 6.0, 18.0), muted);
        draw_label_tabular(self.gfx, self.family, &reset, 11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING,
            rect(r.right - time_w, r.top + 19.0, time_w, 18.0), muted);
    }

    fn trend(
        &self,
        r: D2D_RECT_F,
        metric: AiActivityMetric,
        report: &GatewayUsage,
        peak: Option<f64>,
        show_scope: bool,
        charts: &mut ChartInput<'_>,
    ) {
        let Some(peak) = peak.filter(|&v| v > 0.0) else {
            let value = match peak {
                Some(_) if metric == AiActivityMetric::Cost && report.unpriced.unwrap_or(0) > 0 => "有请求未计价".into(),
                Some(v) => format_metric_value(metric, v, true),
                None => "暂无走势数据".into(),
            };
            let message = if show_scope { format!("{} · {value}", self.scope_label()) } else { value };
            draw_label(
                self.gfx, self.family,
                &message,
                12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F { top: r.top + HEADER_H, ..r }, hex_color(self.pal.muted),
            );
            return;
        };

        let buckets = report.sorted_series();
        let values: Vec<_> = buckets.iter().map(|pt| metric_value(metric, pt)).collect();
        let bucket = report.bucket_kind();
        let hourly = bucket == "hour";
        let axis_label = match (show_scope, bucket) {
            (true, _) => self.scope_label(),
            (_, "hour") => "每小时",
            (_, "week") => "每周",
            _ => "每天",
        };
        let axis_w = if show_scope { Y_AXIS_W.max(52.0 * self.gfx.ui_font_scale) } else { Y_AXIS_W };
        let plot_y = r.top + HEADER_H + PLOT_TOP_GAP;
        let plot_left = r.left + axis_w + 6.0;
        let plot_rect = rect(plot_left, plot_y, (r.right - plot_left).max(40.0), PLOT_H);
        let x_axis_top = plot_rect.bottom;
        let (hover_x, keyboard) = charts.select(plot_rect, buckets.len());
        let selected_idx = keyboard.or_else(|| {
            hover_x.map(|x| {
                let fraction = (x - plot_rect.left) / width(plot_rect).max(1.0);
                ((fraction * buckets.len() as f32) as usize).min(buckets.len() - 1)
            })
        });

        let plot_w = width(plot_rect).max(1.0);

        // Use each gridline as the vertical center of its label, including the two endpoints.
        const TICK_H: f32 = 14.0;
        let y_ticks = [
            (plot_rect.top + 0.5, format_metric_value(metric, peak, false)),
            (
                (plot_rect.top + plot_rect.bottom) * 0.5,
                format_metric_value(metric, peak * 0.5, false),
            ),
            (plot_rect.bottom - 0.5, "0".into()),
        ];
        for (y, label) in y_ticks {
            self.divider(plot_rect.left, y, plot_w);
            draw_label_tabular(
                self.gfx,
                self.family,
                &label,
                10.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                rect(r.left, y - TICK_H * 0.5, axis_w, TICK_H),
                hex_color(self.pal.muted),
            );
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
        let hover_slot_fill = hex_with_alpha(self.pal.ink, 0.12);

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
                let bh = ((v / peak) as f32 * (PLOT_H - 2.0)).clamp(2.0, PLOT_H - 2.0);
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

        if let Some(i) = selected_idx {
            let time = format_bucket_tooltip_time(buckets[i], i, buckets.len(), hourly);
            let value = values[i].map(|v| format_metric_value(metric, v, true))
                .unwrap_or_else(|| "暂无数据".into());
            let text = format!("{time} · {value}");
            let px = plot_rect.left + (i as f32 + 0.5) * slot_w;
            let py = values[i].map(|v| plot_rect.bottom - (v / peak) as f32 * PLOT_H);
            draw_chart_tooltip(self.gfx, self.family, self.pal, plot_rect, px, py, active_fill, &text);
        }

        // X-axis tick labels
        draw_label(self.gfx, self.family, axis_label, 10.0, DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING, rect(r.left, x_axis_top + 2.0, axis_w, X_AXIS_H - 2.0),
            hex_color(self.pal.muted));
        let tick_w = 42.0;
        let mut ticks = x_tick_indices(buckets.len());
        if ticks.len() == 4 && plot_w < 4.5 * tick_w {
            ticks = vec![0, buckets.len() / 2, buckets.len() - 1];
        }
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

pub(super) fn private_label(text: &str) -> String {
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
    let preferred = pal.quota_color(remaining);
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
        let [Card::Accounts(accounts), Card::Empty { state: UsageState::Unavailable, .. }] = view.as_slice()
        else {
            panic!("an account without a usage report is not a zero-usage account");
        };
        assert_eq!(ai.subscriptions().map(Service::provider_name).collect::<Vec<_>>(), ["First", "Second", "Third"]);
        assert_eq!(provider_label(&ai, "ai:THIRD:43200:1").as_deref(), Some("Third"));
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].service.name, "Third");
        assert_eq!(accounts[0].windows.len(), 3);
        assert_eq!(accounts[0].primary.as_ref().unwrap().key, "ai:THIRD:43200:1");
        assert_eq!(settings_target(&ai, "ai:THIRD:43200:1"), "ai:THIRD:43200:1");
    }

    #[test]
    fn switching_subscription_selects_its_quota() {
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
        ai.active_subscription = Some(crate::ai::Subscription::Account(ai.services[1].selection_id()));
        let view = cards(&ai, &prefs, OVERVIEW);
        let Card::Accounts(accounts) = &view[0]
        else {
            panic!("accounts card");
        };
        assert_eq!(provider_label(&ai, OVERVIEW).as_deref(), Some("OpenRouter"));
        assert_eq!(settings_target(&ai, "ai:CODEX:300:1"), SOURCES_KEY);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].service.name, "OpenRouter");
    }

    #[test]
    fn quota_summary_trend_and_all_model_rows_use_one_subscription() {
        use crate::ai::Subscription;
        let prefs = Prefs::default();
        let mut ai = AiModule::new();
        ai.services = crate::ai::magpie::parse_quotas(r#"{"data":[
            {"provider":"cursor","user":"one@example.com","windows":[{"name":"weekly","remaining":40}]},
            {"provider":"cursor","user":"two@example.com","windows":[{"name":"weekly","remaining":60}]}
        ]}"#, &mut Vec::new()).unwrap();
        ai.week = Some(GatewayUsage { input: Some(500), output: Some(20), ..Default::default() });
        let route = quota_windows(&ai.services[1])[0].key.clone();
        ai.sync_subscription_for_section(&route);
        assert!(matches!(cards(&ai, &prefs, &route).as_slice(),
            [Card::Accounts(..), Card::Empty { state: UsageState::Unavailable, .. }]));

        let point = UsagePoint { input: Some(10), output: Some(3), ..Default::default() };
        ai.set_preview_report(&route, GatewayUsage {
            input: Some(90), output: Some(27), calls: Some(9), cost: Some(0.25),
            series: vec![point.clone(); 9], models: vec![point; 9], ..Default::default()
        });
        let view = cards(&ai, &prefs, &route);
        let [Card::Accounts(accounts), Card::Summary(summary),
            Card::Trend(trend, Some(13.0)), Card::Models(models)] = view.as_slice()
        else { panic!("expected all four scoped cards") };
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].primary.as_ref().unwrap().key, route);
        assert_eq!(summary.tokens(), Some(117));
        assert_eq!(summary.priced_cost(), Some(0.25));
        assert_eq!(trend.series.iter().filter_map(UsagePoint::tokens).sum::<i64>(), 117);
        assert_eq!(models.len(), 9);
        assert_eq!(models.iter().filter_map(UsagePoint::tokens).sum::<i64>(), 117);

        ai.active_subscription = Some(Subscription::Account(ai.services[0].selection_id()));
        assert_eq!(settings_target(&ai, &route), quota_windows(&ai.services[0])[0].key);
        ai.set_preview_report(&route, GatewayUsage { calls: Some(0), ..Default::default() });
        assert!(matches!(cards(&ai, &prefs, &route).as_slice(), [
            Card::Accounts(..),
            Card::Empty { title: "Token 用量", state: UsageState::NoActivity {
                message: "0 Token · 0 次请求", period: Some(MagpiePeriod::Week),
            } },
            Card::Empty { title: "活动走势", state: UsageState::NoActivity { period: None, .. } },
            Card::Empty { title: "模型用量", state: UsageState::NoActivity { period: None, .. } },
        ]));
        ai.active_subscription = Some(Subscription::All);
        assert_eq!(settings_target(&ai, &route), SOURCES_KEY);
        assert_eq!(provider_label(&ai, &route).as_deref(), Some(ALL_SERVICES));
        let all = cards(&ai, &prefs, &route);
        assert!(matches!(&all[0], Card::Accounts(accounts) if accounts.len() == 2));
        assert!(matches!(&all[1], Card::Summary(r) if r.tokens() == Some(520)));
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
                    cost: Some(0.0),
                    ..Default::default()
                };
                7
            ],
            ..Default::default()
        });
        ai.set_preview_report(OVERVIEW, ai.week.clone().unwrap());
        assert!(matches!(
            cards(&ai, &prefs, OVERVIEW).as_slice(),
            [Card::Accounts(..), Card::Summary(..), Card::Trend(..), Card::Empty {
                title: "模型用量", state: UsageState::NoActivity { message: "暂无模型明细", period: None },
            }]
        ));
        prefs.move_card(OVERVIEW, "trend", "summary", false);
        assert!(matches!(cards(&ai, &prefs, OVERVIEW)[1], Card::Trend(..)));
        prefs.toggle_card(OVERVIEW, "summary");
        assert_eq!(cards(&ai, &prefs, OVERVIEW).len(), 3);
        prefs.toggle_card(OVERVIEW, "models");
        for (metric, expected, height) in [
            (AiActivityMetric::Cost, Some(0.0), EMPTY_H),
            (AiActivityMetric::Speed, None, EMPTY_H),
            (AiActivityMetric::Tokens, Some(15.0), TREND_H),
        ] {
            ai.active_metric = metric;
            let view = cards(&ai, &prefs, OVERVIEW);
            assert!(matches!(view.as_slice(), [Card::Accounts(..), Card::Trend(_, peak)] if *peak == expected));
            assert_eq!(view[1].height(), height);
        }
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
        assert!(measure_ui_text(&gfx, None, "部分请求未计价，估算费用不完整。", 10.5, DWRITE_FONT_WEIGHT_NORMAL, NOTE_H) <= inner);
        let zero = measure_ui_text(&gfx, None, "0 Token · 0 次请求", 11.5, DWRITE_FONT_WEIGHT_NORMAL, 30.0);
        let link = measure_ui_text(&gfx, None, "查看近 30 天", 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, 24.0) + 22.0;
        assert!(zero + 6.0 + link <= 244.0 - 2.0 * CARD_PAD - 4.0);
    }

    #[test]
    fn private_label_masks_email_in_account_name() {
        assert_eq!(
            private_label("账号 alice@example.com"),
            "账号 a***@example.com"
        );
    }

    #[test]
    fn provider_selector_masks_emails_and_only_collapses_redundant_account_names() {
        let prefs = Prefs::default();
        let mut ai = AiModule::new();
        let service = Service {
            provider: "Codex".into(),
            name: "Codex".into(),
            plan: Some("Plus".into()),
            limits: vec![Quota { used_percent: Some(25.0), no_expiry: true, ..Quota::default() }],
            ..Service::default()
        };
        ai.services.push(service.clone());
        ai.services.push(Service { provider: "Expired".into(), ..Service::default() });
        let single = body_height(&ai, &prefs, OVERVIEW);
        assert_eq!(provider_label(&ai, OVERVIEW).as_deref(), Some("Codex"));
        ai.services.push(Service {
            provider: "alice@example.com".into(), name: "alice@example.com".into(),
            balance: Some("$10".into()), ..Service::default()
        });
        assert_eq!(body_height(&ai, &prefs, OVERVIEW), single);
        ai.services[0].alias = Some("工作账号".into());
        assert_eq!(body_height(&ai, &prefs, OVERVIEW), single + ROW_H + GAP);
        ai.services.push(service);
        assert_eq!(body_height(&ai, &prefs, OVERVIEW), single + ROW_H + GAP);
        ai.active_subscription = Some(crate::ai::Subscription::Account(ai.services[2].selection_id()));
        assert_eq!(provider_label(&ai, OVERVIEW).as_deref(), Some("a***@example.com"));
    }

    #[test]
    fn theme_chart_and_quota_bar_marks_have_contrast() {
        for mode in [1, 2] {
            for scheme in &crate::theme::SCHEMES {
                let pal = crate::theme::palette_with_scheme(mode, scheme.id);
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
