use super::*;
use crate::config::popup_cards;

pub(super) const PROCESS_COUNTS: [usize; 5] = [3, 5, 6, 8, 10];
const ROW_HEIGHT: f32 = 40.0;

pub(super) struct Row {
    key: String,
    id: &'static str,
    rect: D2D_RECT_F,
    grip: Option<D2D_RECT_F>,
}

pub(super) struct Drag {
    key: String,
    id: &'static str,
    pub(super) start_y: f32,
    pub(super) pointer: (f32, f32),
    pub(super) active: bool,
}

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

pub(super) fn move_neighbor<'a>(order: &[&'a str], id: &str, down: bool) -> Option<&'a str> {
    let index = order.iter().position(|&other| other == id)?;
    let target = index.checked_add_signed(if down { 1 } else { -1 })?;
    if index == 0 || target == 0 {
        return None;
    }
    order.get(target).copied()
}

fn drop_target(
    rows: &[Row],
    drag: &Drag,
    x: f32,
    y: f32,
    view: D2D_RECT_F,
) -> Option<(&'static str, bool, f32)> {
    let first = rows.first()?;
    let last = rows.last()?;
    if !drag.active
        || first.key != drag.key
        || !inside(view, x, y)
        || x < first.rect.left
        || x > first.rect.right
        || y < first.rect.top - 4.0
        || y > last.rect.bottom + 4.0
    {
        return None;
    }
    // The first card is always fixed; even a drop on it goes immediately after it.
    let (target, after, line) = rows
        .iter()
        .skip(1)
        .find(|row| y < (row.rect.top + row.rect.bottom) * 0.5)
        .map_or((last.id, true, last.rect.bottom), |row| {
            (row.id, false, row.rect.top)
        });
    (target != drag.id).then_some((target, after, line))
}

impl SettingsWindow {
    pub(super) fn start_card_drag(&mut self, x: f32, y: f32) -> bool {
        if !inside(self.body_view_rect, x, y) {
            return false;
        }
        let Some(row) = self
            .card_rows
            .iter()
            .find(|row| row.grip.is_some_and(|grip| inside(grip, x, y)))
        else {
            return false;
        };
        self.card_drag = Some(Drag {
            key: row.key.clone(),
            id: row.id,
            start_y: y,
            pointer: (x, y),
            active: false,
        });
        true
    }

    pub(super) fn card_drop_action(&self, drag: Drag, x: f32, y: f32) -> Option<SettingsAction> {
        let (target, after, _) = drop_target(&self.card_rows, &drag, x, y, self.body_view_rect)?;
        Some(SettingsAction::MovePopupCard(
            drag.key, drag.id, target, after,
        ))
    }

    pub(super) fn step_card_autoscroll(&mut self) -> bool {
        let Some(drag) = self.card_drag.as_ref() else {
            return false;
        };
        let (x, y) = drag.pointer;
        let view = self.body_view_rect;
        if x < view.left || x > view.right {
            return false;
        }
        let (Some(first), Some(last)) = (self.card_rows.first(), self.card_rows.last()) else {
            return false;
        };
        let delta = if y < view.top + 24.0 && first.rect.top < view.top {
            -16.0
        } else if y > view.bottom - 24.0 && last.rect.bottom > view.bottom {
            16.0
        } else {
            return false;
        };
        let next = (self.scroll_y + delta).clamp(0.0, self.max_scroll);
        if next == self.scroll_y {
            return false;
        }
        self.scroll_y = next;
        self.invalidate();
        true
    }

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
        if let Some(row) = self.card_rows.iter().find(|r| r.key == key && r.id == id) {
            let dy = if down { ROW_HEIGHT } else { -ROW_HEIGHT };
            self.reveal_body_rect(D2D_RECT_F {
                top: row.rect.top + dy,
                bottom: row.rect.bottom + dy,
                ..row.rect
            });
        }
    }
}

pub(super) fn draw_drop_indicator(
    g: &Graphics,
    pal: &Palette,
    rows: &[Row],
    drag: Option<&Drag>,
    view: D2D_RECT_F,
) {
    let Some(drag) = drag else {
        return;
    };
    let Some((_, _, y)) = drop_target(rows, drag, drag.pointer.0, drag.pointer.1, view) else {
        return;
    };
    fill_rect(
        g,
        D2D_RECT_F {
            left: view.left + 14.0,
            top: y - 1.0,
            right: view.right - 14.0,
            bottom: y + 1.0,
        },
        hex_color(pal.accent),
    );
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
    draw_button(g, family, pal, reset, "恢复默认", pal.tile, pal.ink);
    hits.push(HitRegion {
        rect: reset,
        action: SettingsAction::ResetPopupCards(key.into()),
    });
    let hint = if order.len() > 2 {
        "拖动把手或使用 ↑ ↓；键盘也可按 Ctrl + ↑ / ↓。"
    } else {
        "核心卡片始终显示；更改后可在右上角预览。"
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
        let grip = (!fixed && order.len() > 2).then_some(D2D_RECT_F {
            right: left + 24.0,
            ..rect
        });
        if let Some(grip) = grip {
            for dy in [14.0, 18.0, 22.0] {
                for dx in [6.0, 10.0] {
                    fill_rect(
                        g,
                        D2D_RECT_F {
                            left: left + dx,
                            top: ry + dy,
                            right: left + dx + 2.0,
                            bottom: ry + dy + 2.0,
                        },
                        hex_color(pal.muted),
                    );
                }
            }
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
                "固定 · 始终显示",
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
                rect: toggle,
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
            for (down, label, tip, left) in [
                (false, "↑", "上移", right - 105.0),
                (true, "↓", "下移", right - 71.0),
            ] {
                let button = D2D_RECT_F {
                    left,
                    top: ry + 6.0,
                    right: left + 28.0,
                    bottom: ry + 34.0,
                };
                if move_neighbor(&order, id, down).is_some() {
                    draw_button(g, family, pal, button, label, pal.tile, pal.ink);
                    hits.push(HitRegion {
                        rect: button,
                        action: SettingsAction::StepPopupCard(key.into(), id, down),
                    });
                    tooltips.push((button, tip.into()));
                } else if order.len() > 2 {
                    draw_disabled_button(g, family, pal, button, label);
                }
            }
        }
        rows.push(Row {
            key: key.into(),
            id,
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
    fn reorder_steps_cannot_cross_fixed_card() {
        let order = ["core", "a", "b", "c"];
        assert_eq!(move_neighbor(&order, "core", true), None);
        assert_eq!(move_neighbor(&order, "a", false), None);
        assert_eq!(move_neighbor(&order, "a", true), Some("b"));
        assert_eq!(move_neighbor(&order, "c", false), Some("b"));
        assert_eq!(move_neighbor(&order, "c", true), None);
    }

    #[test]
    fn dropping_on_fixed_card_inserts_after_it_and_outside_does_nothing() {
        let rect = |top| D2D_RECT_F {
            left: 290.0,
            top,
            right: 600.0,
            bottom: top + ROW_HEIGHT,
        };
        let rows: Vec<_> = ["core", "a", "b"]
            .into_iter()
            .enumerate()
            .map(|(i, id)| Row {
                key: "test".into(),
                id,
                rect: rect(100.0 + i as f32 * ROW_HEIGHT),
                grip: None,
            })
            .collect();
        let view = D2D_RECT_F {
            bottom: 300.0,
            ..rect(88.0)
        };
        let drag = Drag {
            key: "test".into(),
            id: "b",
            start_y: 185.0,
            pointer: (300.0, 110.0),
            active: true,
        };
        assert_eq!(
            drop_target(&rows, &drag, 300.0, 110.0, view),
            Some(("a", false, 140.0))
        );
        assert_eq!(drop_target(&rows, &drag, 280.0, 110.0, view), None);
    }
}
