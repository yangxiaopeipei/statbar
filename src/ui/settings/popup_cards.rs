use super::reorder::{self, Item, Row};
use super::*;
use crate::config::popup_cards;

pub(super) const PROCESS_COUNTS: [usize; 5] = [3, 5, 6, 8, 10];
const ROW_HEIGHT: f32 = 40.0;

pub(super) fn configurable(key: &str) -> bool {
    let cards = popup_cards(key);
    cards.len() > 1 || cards.iter().any(|&(id, _)| id == "processes")
}

pub(super) fn optional_card(key: &str, id: &str) -> bool {
    popup_cards(key)
        .iter()
        .skip(1)
        .any(|&(other, _)| id == other)
}

fn can_reset(prefs: &Prefs, key: &str, order: &[&str]) -> bool {
    order.iter().copied().ne(popup_cards(key).iter().map(|c| c.0))
        || order.iter().any(|id| !prefs.card_visible(key, id))
        || (order.contains(&"processes") && prefs.process_count(key) != Prefs::DEFAULT_PROCESS_COUNT)
}

pub(super) fn move_neighbor<'a>(order: &[&'a str], id: &str, down: bool) -> Option<&'a str> {
    let index = order.iter().position(|&other| other == id)?;
    let target = index.checked_add_signed(if down { 1 } else { -1 })?;
    if index == 0 || target == 0 {
        return None;
    }
    order.get(target).copied()
}

impl SettingsWindow {
    pub(super) fn move_popup_card(
        &mut self,
        key: &str,
        id: &str,
        target: &str,
        after: bool,
        prefs: &mut Prefs,
    ) -> bool {
        let cards = popup_cards(key);
        if id == target
            || !optional_card(key, id)
            || !cards.iter().any(|&(other, _)| target == other)
            || (!after && !optional_card(key, target))
        {
            return false;
        }
        let order = prefs.card_order(key);
        if let (Some(index), Some(target_index)) = (
            order.iter().position(|&other| id == other),
            order.iter().position(|&other| target == other),
        ) {
            if if after {
                target_index + 1 == index
            } else {
                index + 1 == target_index
            } {
                return false;
            }
            return self.commit_setting(prefs, |p| {
                p.move_card(key, id, target, after);
            });
        }
        false
    }

    pub(super) fn retain_card_focus(&mut self, key: &str, id: &'static str, down: bool) {
        if self.input.focus.is_some() {
            self.input.focus = Some(input::Target::Button(SettingsAction::TogglePopupCard(
                key.into(),
                id,
            )));
        }
        if let Some(row) = self.sort_rows.iter().find(|r| {
            matches!(&r.item, Item::Card(page, card) if page == key && *card == id)
        }) {
            let dy = if down { ROW_HEIGHT } else { -ROW_HEIGHT };
            self.reveal_body_rect(D2D_RECT_F {
                top: row.rect.top + dy,
                bottom: row.rect.bottom + dy,
                ..row.rect
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    prefs: &Prefs,
    key: &str,
    x: f32,
    w: f32,
    mut y: f32,
    hits: &mut Vec<HitRegion>,
    rows: &mut Vec<Row>,
    tooltips: &mut Vec<(D2D_RECT_F, String)>,
) -> f32 {
    if !configurable(key) {
        return y;
    }
    let cards = popup_cards(key);
    let has_processes = cards.iter().any(|&(id, _)| id == "processes");
    let order = prefs.card_order(key);
    y = section_label(g, family, pal, "详情弹窗", x, y);
    let left = x + 14.0;
    let right = x + w - 14.0;
    let height = 62.0 + ROW_HEIGHT * order.len() as f32 + if has_processes { 48.0 } else { 0.0 };
    draw_card(
        g,
        pal,
        D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + height,
        },
    );
    let reset = D2D_RECT_F {
        left: right - 96.0,
        top: y + 16.0,
        right,
        bottom: y + 46.0,
    };
    if can_reset(prefs, key, &order) {
        button::text(g, family, pal, reset, "恢复默认", ButtonStyle::Normal);
        hits.push(HitRegion { rect: reset, action: SettingsAction::ResetPopupCards(key.into()) });
    } else {
        button::text(g, family, pal, reset, "恢复默认", ButtonStyle::Disabled);
    }
    let hint = if order.len() > 2 {
        "拖动左侧手柄、点击上下箭头或按 Ctrl + ↑ / ↓ 排序。"
    } else {
        "第一张卡片固定显示，调整后可点右上角预览。"
    };
    draw_wrapped_text(
        g,
        family,
        hint,
        11.5,
        D2D_RECT_F {
            left,
            top: y + 6.0,
            right: reset.left - 8.0,
            bottom: y + 56.0,
        },
        pal.muted,
    );
    for (idx, &id) in order.iter().enumerate() {
        let Some(&(_, title)) = cards.iter().find(|&&(card, _)| card == id) else {
            continue;
        };
        let ry = y + 52.0 + idx as f32 * ROW_HEIGHT;
        draw_row_divider(g, pal, left, ry, right - left);
        let rect = D2D_RECT_F {
            left,
            top: ry,
            right,
            bottom: ry + ROW_HEIGHT,
        };
        let fixed = idx == 0;
        let visible = fixed || prefs.card_visible(key, id);
        let grip = (!fixed && order.len() > 2).then(|| reorder::draw_grip(g, pal, rect));
        if let Some(grip) = grip {
            tooltips.push((grip, "拖动排序".into()));
        }
        let title_rect = D2D_RECT_F {
            left: left + 24.0,
            right: right - 115.0,
            ..rect
        };
        draw_text_line(
            g,
            family,
            title,
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            title_rect,
            hex_color(if visible { pal.ink } else { pal.muted }),
        );
        if fixed {
            draw_text_line(
                g,
                family,
                "固定显示",
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                D2D_RECT_F {
                    left: right - 112.0,
                    ..rect
                },
                hex_color(pal.muted),
            );
        } else {
            let toggle = D2D_RECT_F {
                left: right - 34.0,
                top: ry + 10.0,
                right,
                bottom: ry + 30.0,
            };
            draw_toggle(g, pal, toggle, visible);
            hits.push(HitRegion {
                rect: expand_y(toggle, 5.0),
                action: SettingsAction::TogglePopupCard(key.into(), id),
            });
            tooltips.push((
                toggle,
                if visible {
                    "隐藏卡片"
                } else {
                    "显示卡片"
                }
                .into(),
            ));
            for (down, icon, tip, left) in [
                (false, Icon::ChevronUp, "上移", right - 105.0),
                (true, Icon::ChevronDown, "下移", right - 71.0),
            ] {
                let button = D2D_RECT_F {
                    left,
                    top: ry + 6.0,
                    right: left + 28.0,
                    bottom: ry + 34.0,
                };
                if move_neighbor(&order, id, down).is_some() {
                    button::icon(g, pal, button, icon, ButtonStyle::Normal);
                    hits.push(HitRegion {
                        rect: button,
                        action: SettingsAction::StepPopupCard(key.into(), id, down),
                    });
                    tooltips.push((button, tip.into()));
                } else if order.len() > 2 {
                    button::icon(g, pal, button, icon, ButtonStyle::Disabled);
                }
            }
        }
        rows.push(Row {
            item: Item::Card(key.into(), id),
            rect,
            grip,
        });
    }
    if has_processes {
        let py = y + 52.0 + ROW_HEIGHT * order.len() as f32;
        draw_row_divider(g, pal, left, py, right - left);
        let selected = PROCESS_COUNTS
            .iter()
            .position(|&n| n == prefs.process_count(key))
            .unwrap_or(2);
        draw_choice_setting(
            g,
            family,
            pal,
            "进程显示数量",
            &["3", "5", "6", "8", "10"],
            selected,
            left,
            py + 6.0,
            right - left,
            hits,
            |i| SettingsAction::SetProcessCount(key.into(), PROCESS_COUNTS[i]),
        );
    }
    y + height + 16.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_tracks_effective_order_visibility_and_process_count() {
        let key = "system:CPU";
        let enabled = |p: &Prefs| can_reset(p, key, &p.card_order(key));
        let mut prefs = Prefs::default();
        assert!(!enabled(&prefs));
        prefs.toggle_card(key, "cores");
        assert!(enabled(&prefs));
        prefs.toggle_card(key, "cores");
        assert!(!enabled(&prefs));
        prefs.set_process_count(key, 10);
        assert!(enabled(&prefs));
        prefs.set_process_count(key, Prefs::DEFAULT_PROCESS_COUNT);
        assert!(!enabled(&prefs));
        prefs.move_card(key, "hardware", "cores", false);
        assert!(enabled(&prefs));
        prefs.reset_cards(key);
        assert!(!enabled(&prefs));
    }

    #[test]
    fn reorder_steps_cannot_cross_fixed_card() {
        let order = ["core", "a", "b", "c"];
        assert_eq!(move_neighbor(&order, "core", true), None);
        assert_eq!(move_neighbor(&order, "a", false), None);
        assert_eq!(move_neighbor(&order, "a", true), Some("b"));
        assert_eq!(move_neighbor(&order, "c", false), Some("b"));
        assert_eq!(move_neighbor(&order, "c", true), None);
    }
}
