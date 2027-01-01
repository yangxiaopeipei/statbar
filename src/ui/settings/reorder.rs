use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Item {
    Card(String, &'static str),
    Service(String),
}

impl Item {
    fn same_list(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Service(_), Self::Service(_)) => true,
            (Self::Card(a, _), Self::Card(b, _)) => a == b,
            _ => false,
        }
    }
}

pub(super) struct Row {
    pub item: Item,
    pub rect: D2D_RECT_F,
    pub grip: Option<D2D_RECT_F>,
}

pub(super) struct Drag {
    item: Item,
    pub start_y: f32,
    pub pointer: (f32, f32),
    pub active: bool,
}

impl Drag {
    fn group<'a>(&self, rows: &'a [Row]) -> Option<&'a [Row]> {
        let start = rows.iter().position(|r| self.item.same_list(&r.item))?;
        let len = rows[start..].iter().take_while(|r| self.item.same_list(&r.item)).count();
        Some(&rows[start..start + len])
    }

    fn drop_target<'a>(&self, rows: &'a [Row], x: f32, y: f32, view: D2D_RECT_F) -> Option<(&'a Item, bool, f32)> {
        if !self.active || !inside(view, x, y) { return None; }
        let rows = self.group(rows)?;
        let first = rows.first()?.rect;
        let last = rows.last()?;
        if x < first.left || x > first.right || y < first.top - 4.0 || y > last.rect.bottom + 4.0 {
            return None;
        }
        // A fixed first card has no grip. Service lists have no fixed rows.
        let source = rows.iter().position(|r| r.item == self.item && r.grip.is_some())?;
        let slot = rows.iter().position(|r| {
            r.grip.is_some() && y < (r.rect.top + r.rect.bottom) * 0.5
        }).unwrap_or(rows.len());
        if slot == source || slot == source + 1 { return None; }
        Some(match rows.get(slot) {
            Some(row) => (&row.item, false, row.rect.top),
            None => (&last.item, true, last.rect.bottom),
        })
    }

    pub(super) fn action(&self, rows: &[Row], x: f32, y: f32, view: D2D_RECT_F) -> Option<SettingsAction> {
        let (target, after, _) = self.drop_target(rows, x, y, view)?;
        match (&self.item, target) {
            (Item::Card(page, id), Item::Card(_, other)) => {
                Some(SettingsAction::MovePopupCard(page.clone(), id, other, after))
            }
            (Item::Service(key), Item::Service(other)) => {
                Some(SettingsAction::MoveService(key.clone(), other.clone(), after))
            }
            _ => None,
        }
    }
}

impl SettingsWindow {
    pub(super) fn start_row_drag(&mut self, x: f32, y: f32) -> bool {
        if !inside(self.body_view_rect, x, y) { return false; }
        let Some(row) = self.sort_rows.iter().find(|row| row.grip.is_some_and(|r| inside(r, x, y)))
            else { return false };
        self.row_drag = Some(Drag {
            item: row.item.clone(),
            start_y: y,
            pointer: (x, y),
            active: false,
        });
        true
    }

    pub(super) fn step_row_autoscroll(&mut self) -> bool {
        let Some(drag) = self.row_drag.as_ref() else { return false };
        let Some(rows) = drag.group(&self.sort_rows) else { return false };
        let (x, y) = drag.pointer;
        let view = self.body_view_rect;
        if x < view.left || x > view.right { return false; }
        let (Some(first), Some(last)) = (rows.first(), rows.last()) else { return false };
        let delta = if y < view.top + 24.0 && first.rect.top < view.top {
            -16.0
        } else if y > view.bottom - 24.0 && last.rect.bottom > view.bottom {
            16.0
        } else {
            return false;
        };
        let next = (self.scroll_y + delta).clamp(0.0, self.max_scroll);
        if next == self.scroll_y { return false; }
        self.scroll_y = next;
        self.invalidate();
        true
    }
}

pub(super) fn draw_grip(g: &Graphics, ink: &str, row: D2D_RECT_F) -> D2D_RECT_F {
    let cy = (row.top + row.bottom) * 0.5;
    let color = hex_with_alpha(ink, if crate::theme::system_high_contrast() { 1.0 } else { 0.78 });
    for dy in [-5.0, -1.0, 3.0] {
        for dx in [5.0, 9.0] {
            let left = row.left + dx;
            let top = cy + dy;
            fill_rect(g, D2D_RECT_F { left, top, right: left + 2.0, bottom: top + 2.0 }, color);
        }
    }
    D2D_RECT_F { right: row.left + 22.0, ..row }
}

pub(super) fn draw_source(g: &Graphics, pal: &Palette, rect: D2D_RECT_F) {
    let ink = if crate::theme::system_high_contrast() { pal.ink } else { pal.accent };
    fill_round(g, rect, 5.0, hex_with_alpha(ink, 0.09));
}

pub(super) fn draw_indicator(g: &Graphics, pal: &Palette, rows: &[Row], drag: Option<&Drag>, view: D2D_RECT_F) {
    let Some(drag) = drag.filter(|d| d.active) else { return };
    if let Some(source) = rows.iter().find(|r| r.item == drag.item) {
        draw_source(g, pal, source.rect);
    }
    if let Some((_, _, y)) = drag.drop_target(rows, drag.pointer.0, drag.pointer.1, view) {
        fill_rect(g, D2D_RECT_F { left: view.left, top: y - 1.0,
            right: view.right, bottom: y + 1.0 }, hex_color(pal.accent));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(item: Item, top: f32, height: f32, fixed: bool) -> Row {
        let rect = D2D_RECT_F { left: 290.0, right: 600.0, top, bottom: top + height };
        Row { item, rect, grip: (!fixed).then_some(D2D_RECT_F { right: 430.0, ..rect }) }
    }

    #[test]
    fn dropping_on_fixed_card_inserts_after_it_and_outside_does_nothing() {
        let card = |id| Item::Card("test".into(), id);
        let rows = [
            row(Item::Service("google".into()), 50.0, 36.0, false),
            row(card("core"), 100.0, 40.0, true),
            row(card("a"), 140.0, 40.0, false),
            row(card("b"), 180.0, 40.0, false),
        ];
        let view = D2D_RECT_F { top: 30.0, bottom: 280.0, ..rows[0].rect };
        let drag = Drag { item: card("b"), start_y: 185.0, pointer: (300.0, 110.0), active: true };
        assert_eq!(drag.drop_target(&rows, 300.0, 110.0, view), Some((&card("a"), false, 140.0)));
        assert_eq!(drag.drop_target(&rows, 280.0, 110.0, view), None);
        assert_eq!(drag.drop_target(&rows, 300.0, 60.0, view), None);
    }

    #[test]
    fn service_drag_handles_mixed_heights_dpi_cancellation_and_scroll_limits() {
        let mut win = SettingsWindow::new("ServiceDragTest");
        let mut prefs = Prefs::default();
        let custom = "https://example.org/";
        win.dpi = 192.0;
        win.max_scroll = 400.0;
        win.body_view_rect = D2D_RECT_F { left: 270.0, top: 50.0, right: 620.0, bottom: 260.0 };
        win.sort_rows = vec![
            row(Item::Service("google".into()), 60.0, 36.0, false),
            row(Item::Service(custom.into()), 96.0, 52.0, false),
            row(Item::Service("jd".into()), 148.0, 36.0, false),
            row(Item::Card("system:NET".into(), "trend"), 220.0, 40.0, true),
        ];
        let down = SettingsAction::MoveService("google".into(), custom.into(), true);
        assert_eq!(win.service_step(&SettingsAction::ToggleService("google"), true), Some(down));
        assert_eq!(win.service_step(&SettingsAction::ToggleService("jd"), true), None);
        assert!(!win.start_row_drag(550.0, 120.0));
        win.on_lbutton_down(600, 220, &mut prefs);
        win.on_mouse_move(600, 226, &mut prefs);
        assert!(!win.is_reordering());
        assert_eq!(win.on_lbutton_up(600, 226, &[], &mut prefs).1, None);
        win.on_lbutton_down(600, 220, &mut prefs);
        win.on_mouse_move(600, 130, &mut prefs);
        assert!(win.is_reordering());
        assert_eq!(win.on_lbutton_up(600, 130, &[], &mut prefs).1,
            Some(SettingsAction::MoveService(custom.into(), "google".into(), false)));
        win.on_lbutton_down(600, 142, &mut prefs);
        win.on_mouse_move(610, 360, &mut prefs);
        assert_eq!(win.on_lbutton_up(610, 360, &[], &mut prefs).1,
            Some(SettingsAction::MoveService("google".into(), "jd".into(), true)));
        win.on_lbutton_down(600, 142, &mut prefs);
        win.on_mouse_move(600, 490, &mut prefs);
        assert!(!win.step_reorder_autoscroll());
        assert_eq!(win.on_lbutton_up(600, 490, &[], &mut prefs).1, None);
        win.body_view_rect.bottom = 145.0;
        win.on_lbutton_down(600, 142, &mut prefs);
        win.on_mouse_move(600, 275, &mut prefs);
        assert!(win.step_reorder_autoscroll());
        assert!(win.scroll_y > 0.0);
        win.cancel_press(&mut prefs);
        assert!(!win.is_reordering());
        assert_eq!(win.on_lbutton_up(600, 275, &[], &mut prefs).1, None);
    }
}
