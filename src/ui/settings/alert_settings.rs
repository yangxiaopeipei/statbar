use super::*;
use crate::alerts::{AlertPrefs, AlertRule};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlertField {
    Threshold,
    Duration,
    Cooldown,
}

impl AlertField {
    fn label(self) -> &'static str {
        match self {
            Self::Threshold => "触发值",
            Self::Duration => "持续时间",
            Self::Cooldown => "提醒间隔",
        }
    }

    fn editor_text(self, rule: &AlertRule) -> String {
        match self {
            Self::Threshold => rule.threshold.to_string(),
            Self::Duration => rule.duration_secs.to_string(),
            Self::Cooldown => rule.cooldown_secs.to_string(),
        }
    }

    fn display(self, kind: AlertKind, rule: &AlertRule) -> String {
        match self {
            Self::Threshold => {
                let value = self.editor_text(rule);
                match kind.threshold().map(|s| s.unit) {
                    Some("%") => format!("{value}%"),
                    Some(unit) => format!("{value} {unit}"),
                    None => value,
                }
            }
            Self::Duration if rule.duration_secs == 0 => "立即".into(),
            Self::Cooldown if rule.cooldown_secs == 0 => "不限".into(),
            Self::Duration => format!("{} 秒", rule.duration_secs),
            Self::Cooldown => format!("{} 秒", rule.cooldown_secs),
        }
    }

    fn hint(self, kind: AlertKind) -> String {
        match self {
            Self::Threshold => kind.threshold().map_or_else(String::new, |s| {
                if kind == AlertKind::AiDailyTokens {
                    format!("输入 {}–{} {}（整数）", s.min, s.max, s.unit)
                } else {
                    format!("输入 {}–{} {}", s.min, s.max, s.unit)
                }
            }),
            Self::Duration => format!("0–{} 秒，0 表示立即提醒", AlertPrefs::MAX_DURATION_SECS),
            Self::Cooldown => format!("0–{} 秒，0 表示不限", AlertPrefs::MAX_COOLDOWN_SECS),
        }
    }

    fn parse(self, kind: AlertKind, raw: &str) -> Option<Value> {
        let raw = raw.trim();
        match self {
            Self::Threshold => {
                let spec = kind.threshold()?;
                let value: f64 = if kind == AlertKind::AiDailyTokens {
                    raw.parse::<u64>().ok()? as f64
                } else {
                    raw.parse().ok()?
                };
                (spec.min..=spec.max)
                    .contains(&value)
                    .then_some(Value::Threshold(value))
            }
            Self::Duration | Self::Cooldown => {
                let seconds = raw.parse::<u64>().ok()?;
                let max = if self == Self::Duration {
                    AlertPrefs::MAX_DURATION_SECS
                } else {
                    AlertPrefs::MAX_COOLDOWN_SECS
                };
                (seconds <= max).then_some(Value::Seconds(seconds))
            }
        }
    }
}

#[derive(Debug, PartialEq)]
enum Value {
    Threshold(f64),
    Seconds(u64),
}

pub(super) struct Draft {
    kind: AlertKind,
    field: AlertField,
    pub(super) text: String,
    pub(super) error: Option<String>,
}

impl SettingsWindow {
    pub(super) fn park_alert_edit(&mut self) {
        if let Some(draft) = self.alert_edit.take() {
            let key = (draft.kind, draft.field);
            self.parked_alert_group[usize::from(draft.kind.is_ai())] = Some(key);
            self.parked_alert_edits.insert(key, draft);
        }
    }

    pub(super) fn resume_alert_group(&mut self) {
        if let Some(key) = self.parked_alert_group[usize::from(self.alert_ai)].take() {
            self.alert_edit = self.parked_alert_edits.remove(&key);
            self.reveal_edit_pending = self.alert_edit.is_some();
        }
    }

    pub(super) fn select_alert_group(&mut self, ai: bool) {
        if self.alert_ai == ai {
            return;
        }
        self.park_alert_edit();
        self.hide_edit();
        self.focus_edit_pending = false;
        self.reveal_edit_pending = false;
        self.alert_ai = ai;
        self.resume_alert_group();
        self.scroll_y = 0.0;
        self.input.focus = Some(input::Target::Button(SettingsAction::SelectAlertGroup(ai)));
        self.feedback = None;
    }

    pub(super) fn begin_alert_edit(&mut self, kind: AlertKind, field: AlertField, prefs: &Prefs) {
        if field == AlertField::Threshold && kind.threshold().is_none() {
            return;
        }
        if !self.alert_edit.as_ref().is_some_and(|draft| (draft.kind, draft.field) == (kind, field)) {
            self.park_alert_edit();
            self.hide_edit();
            self.alert_edit = Some(self.parked_alert_edits.remove(&(kind, field)).unwrap_or_else(|| Draft {
                kind,
                field,
                text: field.editor_text(prefs.alerts.rule(kind)),
                error: None,
            }));
            self.parked_alert_group[usize::from(kind.is_ai())] = None;
        }
        self.reveal_edit_pending = true;
        self.input.focus = Some(input::Target::Edit);
    }

    pub(super) fn end_alert_edit(&mut self) {
        if let Some(draft) = self.alert_edit.take() {
            self.input.focus = Some(input::Target::Button(SettingsAction::EditAlert(
                draft.kind,
                draft.field,
            )));
        }
        self.focus_edit_pending = false;
        self.reveal_edit_pending = false;
        self.hide_edit();
    }

    pub(super) fn save_alert_edit(
        &mut self,
        kind: AlertKind,
        field: AlertField,
        prefs: &mut Prefs,
    ) -> bool {
        if !self.can_submit_edit(EditPurpose::AlertValue(kind, field)) {
            return false;
        }
        let raw = self.read_edit_text();
        let Some(value) = field.parse(kind, &raw) else {
            if let Some(draft) = &mut self.alert_edit {
                draft.error = Some(format!("输入无效：{}", field.hint(kind)));
            }
            self.reveal_edit_pending = true;
            return false;
        };
        let rule = prefs.alerts.rule(kind);
        let unchanged = match (field, &value) {
            (AlertField::Threshold, Value::Threshold(value)) => rule.threshold == *value,
            (AlertField::Duration, Value::Seconds(value)) => rule.duration_secs == *value,
            (AlertField::Cooldown, Value::Seconds(value)) => rule.cooldown_secs == *value,
            _ => unreachable!(),
        };
        let saved = !unchanged
            && self.commit_setting(prefs, |p| {
                let rule = p.alerts.rule_mut(kind);
                match (field, value) {
                    (AlertField::Threshold, Value::Threshold(value)) => rule.threshold = value,
                    (AlertField::Duration, Value::Seconds(value)) => rule.duration_secs = value,
                    (AlertField::Cooldown, Value::Seconds(value)) => rule.cooldown_secs = value,
                    _ => unreachable!(),
                }
            });
        if unchanged || saved {
            self.end_alert_edit();
        }
        saved
    }
}

pub(super) fn edit_feedback_height(width: f32) -> f32 {
    if width < 400.0 { 44.0 } else { 30.0 }
}

fn field_buttons(
    g: &Graphics, family: Option<&str>, kind: AlertKind, rule: &AlertRule, row: D2D_RECT_F,
) -> Vec<(AlertField, String, D2D_RECT_F)> {
    let mut buttons: Vec<_> = [AlertField::Threshold, AlertField::Duration, AlertField::Cooldown]
        .into_iter()
        .filter(|&field| field != AlertField::Threshold || kind.threshold().is_some())
        .map(|field| (field, format!("{} · {}", field.label(), field.display(kind, rule)), row))
        .collect();
    let width = row.right - row.left;
    // Pack from the end so duration and cooldown stay together when the threshold wraps.
    let mut cols = buttons.len();
    while cols > 1 {
        let available = (width + 8.0) / cols as f32 - 8.0;
        if buttons[buttons.len() - cols..].iter().all(|(_, label, _)| {
            text_width(g, family, label, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 16.0 <= available
        }) {
            break;
        }
        cols -= 1;
    }
    for (i, group) in buttons.rchunks_mut(cols).rev().enumerate() {
        let stride = (width + 8.0) / group.len() as f32;
        for (j, (_, _, rect)) in group.iter_mut().enumerate() {
            rect.left += j as f32 * stride;
            rect.right = rect.left + stride - 8.0;
            rect.top += i as f32 * 40.0;
            rect.bottom += i as f32 * 40.0;
        }
    }
    buttons
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    prefs: &Prefs,
    ai: bool,
    edit: Option<&Draft>,
    x: f32,
    w: f32,
    mut y: f32,
    view_rect: D2D_RECT_F,
    feedback: Option<&str>,
    hits: &mut Vec<HitRegion>,
    desired_edit: &mut Option<(EditPurpose, D2D_RECT_F, String)>,
) -> f32 {
    let nav = D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + 90.0,
    };
    draw_card(g, pal, nav);
    let left = x + 14.0;
    let right = nav.right - 14.0;
    draw_choice_setting(
        g,
        family,
        pal,
        "提醒类别",
        &["系统与设备", "AI"],
        usize::from(ai),
        left,
        y + 8.0,
        right - left,
        hits,
        |i| SettingsAction::SelectAlertGroup(i == 1),
    );
    let description = if ai {
        "数据来自 Magpie。今日 Token 含全部输入输出，费用只算有定价的请求。点数值修改，按回车或保存生效。"
    } else {
        "达到条件时发送系统通知。点数值修改，按回车或保存生效。"
    };
    draw_wrapped_text(
        g,
        family,
        description,
        11.5,
        D2D_RECT_F {
            left,
            top: y + 48.0,
            right,
            bottom: nav.bottom - 4.0,
        },
        pal.muted,
    );
    y = nav.bottom + 14.0;

    if !ai {
        y = draw_low_battery_card(g, family, pal, prefs, x, w, y, hits);
        if let Some(message) = feedback {
            draw_text_line(
                g,
                family,
                message,
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F {
                    left: x + 2.0,
                    top: y - 12.0,
                    right,
                    bottom: y + 10.0,
                },
                hex_color(feedback_color(pal, message)),
            );
            y += 18.0;
        }
    }

    y = section_label(
        g,
        family,
        pal,
        if ai {
            "AI 提醒规则"
        } else {
            "系统提醒规则"
        },
        x,
        y,
    );
    for kind in AlertKind::ALL
        .into_iter()
        .filter(|&kind| kind.is_ai() == ai)
    {
        let rule = prefs.alerts.rule(kind);
        let active = edit.filter(|draft| draft.kind == kind);
        let fields = field_buttons(g, family, kind, rule,
            D2D_RECT_F { left, top: y + 55.0, right, bottom: y + 89.0 });
        let fields_bottom = fields.last().unwrap().2.bottom;
        let bottom = fields_bottom + if active.is_some() { 35.0 + edit_feedback_height(w) } else { 11.0 };
        draw_card(
            g,
            pal,
            D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom,
            },
        );
        draw_toggle_setting(
            g,
            family,
            pal,
            kind.label(),
            rule.enabled,
            left,
            y + 6.0,
            right - left,
            hits,
            SettingsAction::ToggleAlert(kind),
        );
        draw_row_divider(g, pal, left, y + 46.0, right - left);

        for (field, label, rect) in fields {
            let selected = active.is_some_and(|draft| draft.field == field);
            button::text(g, family, pal, rect, &label, ButtonStyle::choice(selected));
            hits.push(HitRegion {
                rect,
                action: SettingsAction::EditAlert(kind, field),
            });
        }
        if let Some(draft) = active {
            let save = D2D_RECT_F {
                left: right - 64.0,
                top: fields_bottom + 5.0,
                right,
                bottom: fields_bottom + 35.0,
            };
            let cancel = D2D_RECT_F {
                left: save.left - 72.0,
                right: save.left - 8.0,
                ..save
            };
            let input = D2D_RECT_F {
                left,
                right: cancel.left - 8.0,
                ..save
            };
            *desired_edit = Some((
                EditPurpose::AlertValue(kind, draft.field),
                input,
                draft.text.clone(),
            ));
            button::text(g, family, pal, cancel, "取消", ButtonStyle::Normal);
            button::text(g, family, pal, save, "保存", ButtonStyle::submit(rect_fits(input, view_rect)));
            hits.push(HitRegion {
                rect: cancel,
                action: SettingsAction::CancelAlertEdit,
            });
            hits.push(HitRegion {
                rect: save,
                action: SettingsAction::SaveAlert(kind, draft.field),
            });
            let hint = draft.field.hint(kind);
            draw_wrapped_text(
                g,
                family,
                draft.error.as_deref().unwrap_or(&hint),
                11.5,
                D2D_RECT_F { left, top: save.bottom + 2.0, right, bottom: bottom - 3.0 },
                if draft.error.is_some() { pal.danger } else { pal.muted },
            );
        }
        y = bottom + 10.0;
    }
    y
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_alert_buttons_keep_values_and_units_visible() {
        let mut gfx = Graphics::new().unwrap();
        gfx.ui_font_scale = 14.0 / 12.0;
        let prefs = Prefs::default();
        let row = D2D_RECT_F { left: 14.0, top: 55.0, right: 352.0, bottom: 89.0 };
        for kind in AlertKind::ALL {
            let fields = field_buttons(&gfx, None, kind, prefs.alerts.rule(kind), row);
            if kind == AlertKind::AiDailyTokens {
                assert_eq!(fields[0].2, row);
                assert!(fields[1].2.top > row.bottom);
            }
            for pair in fields.windows(2) {
                assert!(pair[0].2.right < pair[1].2.left || pair[0].2.bottom < pair[1].2.top);
            }
            for (_, label, rect) in fields {
                let width = text_width(&gfx, None, &label, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD);
                assert!(width + 16.0 <= rect.right - rect.left, "{label}");
            }
        }
    }

    #[test]
    fn threshold_validation_respects_rules_and_units() {
        let parse = |kind, raw: &str| AlertField::Threshold.parse(kind, raw);
        assert_eq!(
            parse(AlertKind::CpuLoad, "100"),
            Some(Value::Threshold(100.0))
        );
        assert_eq!(parse(AlertKind::CpuLoad, "101"), None);
        assert_eq!(parse(AlertKind::CpuLoad, "NaN"), None);
        let temperature = AlertKind::GpuTemperature;
        let spec = temperature.threshold().unwrap();
        assert_eq!(parse(temperature, &spec.max.to_string()), Some(Value::Threshold(spec.max)));
        assert_eq!(parse(temperature, &(spec.max + 1.0).to_string()), None);
        assert_eq!(AlertField::Threshold.hint(temperature), format!("输入 {}–{} °C", spec.min, spec.max));
        assert_eq!(
            parse(AlertKind::AiShortQuota, "1.25"),
            Some(Value::Threshold(1.25))
        );
        assert_eq!(
            parse(AlertKind::AiDailyTokens, "1500000"),
            Some(Value::Threshold(1_500_000.0))
        );
        assert_eq!(parse(AlertKind::AiDailyTokens, "1.5"), None);
        assert_eq!(
            parse(AlertKind::AiDailyCost, "5.25"),
            Some(Value::Threshold(5.25))
        );
        assert_eq!(parse(AlertKind::AiDailyCost, "-1"), None);
        assert_eq!(parse(AlertKind::AiGatewayUnavailable, "100"), None);
        assert_eq!(parse(AlertKind::AiQuotaReset, "100"), None);
    }

    #[test]
    fn time_fields_accept_zero_and_enforce_their_own_maximum() {
        let kind = AlertKind::CpuLoad;
        assert_eq!(
            AlertField::Duration.parse(kind, "0"),
            Some(Value::Seconds(0))
        );
        assert_eq!(AlertField::Cooldown.parse(kind, "-1"), None);
        assert_eq!(
            AlertField::Duration.parse(kind, &(AlertPrefs::MAX_DURATION_SECS + 1).to_string()),
            None
        );
        assert_eq!(
            AlertField::Cooldown.parse(kind, &AlertPrefs::MAX_COOLDOWN_SECS.to_string()),
            Some(Value::Seconds(AlertPrefs::MAX_COOLDOWN_SECS))
        );
    }
}
