use super::*;
use crate::ui::button::Feedback;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{IDC_HAND, IDC_IBEAM, IDC_SIZENS, IDC_SIZEWE};

#[derive(Clone, PartialEq)]
pub(super) enum Target {
    Button(SettingsAction),
    Slider(SliderId),
    Edit,
    ServiceName,
    FontList,
}

pub(super) fn needs_edit(action: &SettingsAction) -> bool {
    matches!(action,
        SettingsAction::SearchCity | SettingsAction::SavePowerAlias(_)
        | SettingsAction::SaveService | SettingsAction::SaveAlert(..))
}

fn edit_submits(action: &SettingsAction, purpose: EditPurpose) -> bool {
    match (action, purpose) {
        (SettingsAction::SearchCity, EditPurpose::CitySearch)
        | (SettingsAction::SavePowerAlias(_), EditPurpose::PowerAlias)
        | (SettingsAction::SaveService, EditPurpose::ServiceAddress) => true,
        (SettingsAction::SaveAlert(kind, field), EditPurpose::AlertValue(active, edited)) => {
            *kind == active && *field == edited
        }
        _ => false,
    }
}

#[derive(Default)]
pub(super) struct Interaction {
    pub(super) pressed: Option<HitRegion>,
    pub(super) hover: Option<(f32, f32)>,
    pub(super) focus: Option<Target>,
    pub(super) before_slide: Option<Prefs>,
    pub(super) edit_rect: Option<D2D_RECT_F>,
    pub(super) service_name_rect: Option<D2D_RECT_F>,
}

impl Interaction {
    fn hover_feedback(&self, hits: &[HitRegion]) -> Option<(D2D_RECT_F, bool)> {
        let (x, y) = self.hover?;
        let hit = hits.iter().rev().find(|h| inside(h.rect, x, y))?;
        let pressed = self.pressed.as_ref().is_some_and(|down| {
            down.action == hit.action && inside(down.rect, x, y)
        });
        Some((hit.rect, pressed))
    }

    pub(super) fn focused_button(
        &self,
        hits: &[HitRegion],
        rail: &[(D2D_RECT_F, Target, Option<D2D_RECT_F>)],
    ) -> Option<D2D_RECT_F> {
        let target = self.focus.as_ref()?;
        let Target::Button(action) = target else { return None };
        // Tab keeps the first occurrence, including rail items scrolled out of view.
        let in_rail = rail.iter().any(|(_, entry, _)| entry == target);
        hits.iter()
            .find(|hit| &hit.action == action && (hit.rect.left < RAIL_W) == in_rail)
            .map(|hit| hit.rect)
    }

    pub(super) fn draw(
        &mut self,
        g: &Graphics,
        pal: &Palette,
        hits: &[HitRegion],
        sliders: &[SliderHit],
        rail: &[(D2D_RECT_F, Target, Option<D2D_RECT_F>)],
    ) {
        if let Some((rect, pressed)) = self.hover_feedback(hits) {
            button::draw_feedback(g, pal, rect, Feedback::Outline { pressed }, None);
        }
        let rect = match &self.focus {
            Some(Target::Button(_)) => self.focused_button(hits, rail),
            Some(Target::Slider(id)) => sliders
                .iter()
                .find(|s| &s.id == id)
                .map(|s| expand_y(s.track_rect, 8.0)),
            Some(Target::Edit) => self.edit_rect,
            Some(Target::ServiceName) => self.service_name_rect,
            Some(Target::FontList) | None => return,
        };
        if let Some(r) = rect {
            button::draw_feedback(g, pal, r, Feedback::Focus, None);
        }
    }
}

#[derive(Clone, Copy)]
enum FocusArea {
    Fixed,
    Rail(D2D_RECT_F),
    Body,
}

pub(super) fn reveal_scroll(scroll: f32, painted: f32, max: f32, rect: D2D_RECT_F, view: D2D_RECT_F) -> f32 {
    if view.bottom <= view.top { return scroll; }
    let top = rect.top + painted - scroll;
    let bottom = rect.bottom + painted - scroll;
    let delta = if top < view.top {
        top - view.top - 4.0
    } else if bottom > view.bottom {
        bottom - view.bottom + 4.0
    } else { 0.0 };
    (scroll + delta).clamp(0.0, max)
}

impl SettingsWindow {
    pub fn cursor_at(&self, phys_x: i32, phys_y: i32) -> Option<PCWSTR> {
        let scale = (self.dpi / 96.0).max(1.0);
        let (x, y) = (phys_x as f32 / scale, phys_y as f32 / scale);
        // Mirror on_lbutton_down, including padding around native text fields and tracks.
        if [self.input.edit_rect, self.input.service_name_rect].into_iter().flatten().any(|r| inside(r, x, y)) {
            return Some(IDC_IBEAM);
        }
        if self.sliders.iter().any(|s| inside(expand_y(s.track_rect, 8.0), x, y)) {
            return Some(IDC_SIZEWE);
        }
        if inside(self.body_view_rect, x, y)
            && self.sort_rows.iter().any(|r| r.grip.is_some_and(|grip| inside(grip, x, y)))
        {
            return Some(IDC_SIZENS);
        }
        self.hits.iter().any(|h| inside(h.rect, x, y)).then_some(IDC_HAND)
    }

    pub fn edit_owns(&self, hwnd: HWND) -> bool {
        !hwnd.0.is_null() && (self.edit_hwnd == hwnd || self.service_name_hwnd == hwnd)
    }

    pub fn font_edit_owns(&self, hwnd: HWND) -> bool {
        self.font_dropdown_open && self.edit_purpose == EditPurpose::FontSearch && self.edit_owns(hwnd)
    }

    pub(super) fn can_submit_edit(&self, purpose: EditPurpose) -> bool {
        self.edit_purpose == purpose
            && self.input.edit_rect.is_some()
            && self.scroll_y == self.painted_body_scroll
    }

    pub fn edit_focused(&mut self, hwnd: HWND) {
        self.input.focus = Some(if hwnd == self.service_name_hwnd { Target::ServiceName } else { Target::Edit });
        self.invalidate();
    }

    pub fn mouse_leave(&mut self) {
        self.input.hover = None;
        self.invalidate();
    }

    pub fn cancel_press(&mut self, prefs: &mut Prefs) -> bool {
        self.input.pressed = None;
        self.rail_drag_key = None;
        self.rail_dragging = false;
        self.rail_insert_y = None;
        self.row_drag = None;
        self.invalidate();
        if let (Some(sl), Some(old)) = (self.active_slider.take(), self.input.before_slide.take()) {
            match sl.id {
                SliderId::DefaultFont => prefs.font_size = old.font_size,
                SliderId::UiFont => prefs.ui_font_size = old.ui_font_size,
                SliderId::DefaultGap => prefs.gap = old.gap,
                SliderId::WeatherIconSize => prefs.weather_icon_size = old.weather_icon_size,
                SliderId::WeatherIconGap => prefs.weather_icon_gap = old.weather_icon_gap,
                SliderId::ItemGap(_) => prefs.right_gaps = old.right_gaps,
                SliderId::GlobalDiameter
                | SliderId::GlobalColW
                | SliderId::GlobalColH
                | SliderId::GlobalHorizW
                | SliderId::GlobalHorizH => prefs.restore_global_gauges(&old),
                SliderId::ItemFont(key)
                | SliderId::ItemDiameter(key)
                | SliderId::ItemColW(key)
                | SliderId::ItemColH(key)
                | SliderId::ItemHorizW(key)
                | SliderId::ItemHorizH(key) => prefs.restore_item_style(&key, &old),
            }
            return true;
        }
        false
    }

    fn tab(&mut self, backwards: bool) {
        let mut right: Vec<_> = self.hits.iter()
            .filter(|h| h.rect.left >= RAIL_W && h.rect.bottom <= self.body_view_rect.top)
            .map(|h| (h.rect, Target::Button(h.action.clone()), FocusArea::Fixed))
            .collect();
        right.extend(self.all_body_focus.iter().map(|(r, t)| (*r, t.clone(), FocusArea::Body)));
        right.sort_by_key(|(r, _, area)| (matches!(area, FocusArea::Body), ((r.top + r.bottom) / 8.0).round() as i32, r.left as i32));
        // Rail targets are stored in logical order before clipping: page, toggle, next row.
        let mut order: Vec<_> = self.all_rail_focus.iter()
            .map(|(r, t, clip)| (*r, t.clone(), clip.map_or(FocusArea::Fixed, FocusArea::Rail)))
            .collect();
        for entry in right {
            if !order.iter().any(|(_, t, _)| *t == entry.1) {
                order.push(entry);
            }
        }
        if backwards { order.reverse(); }
        if order.is_empty() { return; }
        let current = order.iter().position(|(_, target, _)| self.input.focus.as_ref() == Some(target));
        let next = current.map_or(0, |i| (i + 1) % order.len());
        let (rect, target, area) = order.swap_remove(next);
        match area {
            FocusArea::Rail(view) => self.reveal_rail_rect(rect, view),
            FocusArea::Body => self.reveal_body_rect(rect),
            FocusArea::Fixed => {}
        }
        self.input.focus = Some(target);
        if self.input.focus == Some(Target::FontList) {
            let index = self.font_cursor.unwrap_or_else(|| (self.font_scroll_y / FONT_ROW_H).ceil() as usize);
            self.reveal_font_choice(index);
        }
        let (hwnd, painted) = match self.input.focus {
            Some(Target::Edit) => (self.edit_hwnd, self.input.edit_rect),
            Some(Target::ServiceName) => (self.service_name_hwnd, self.input.service_name_rect),
            _ => (self.hwnd, None),
        };
        self.focus_edit_pending = hwnd != self.hwnd
            && (painted != Some(rect) || self.scroll_y != self.painted_body_scroll || hwnd.0.is_null());
        let hwnd = if self.focus_edit_pending { self.hwnd } else { hwnd };
        unsafe { let _ = SetFocus(hwnd); }
    }

    fn tab_from_font(&mut self, backwards: bool) {
        if backwards {
            if self.input.focus == Some(Target::FontList) {
                self.tab(true); // Font list → search, leaving the dropdown open.
            } else {
                self.close_font_dropdown();
            }
        } else {
            // Skip the candidate list when leaving; arrow/Page keys enter it from search.
            self.input.focus = Some(if self.font_choice_count != 0 { Target::FontList } else { Target::Edit });
            self.tab(false);
            self.clear_font_dropdown();
            // The next control moves when the dropdown collapses; reveal its new position.
            self.reveal_focus_pending = true;
        }
    }

    fn reveal_rail_rect(&mut self, rect: D2D_RECT_F, view: D2D_RECT_F) {
        self.rail_scroll_y = reveal_scroll(self.rail_scroll_y, self.painted_rail_scroll, self.rail_max_scroll, rect, view);
    }

    pub(super) fn reveal_body_rect(&mut self, rect: D2D_RECT_F) {
        self.scroll_y = reveal_scroll(self.scroll_y, self.painted_body_scroll, self.max_scroll, rect, self.body_view_rect);
    }

    fn clear_font_dropdown(&mut self) {
        self.font_dropdown_open = false;
        self.font_scroll_y = 0.0;
        self.font_cursor = None;
        self.font_list_layout = None;
        self.font_list_rect = None;
        self.focus_edit_pending = false;
        self.reveal_edit_pending = false;
        self.hide_edit();
    }

    pub(super) fn close_font_dropdown(&mut self) {
        self.clear_font_dropdown();
        let picker = Target::Button(SettingsAction::ToggleFontDropdown);
        self.input.focus = Some(picker);
        self.reveal_focus_pending = true;
    }

    fn reveal_font_choice(&mut self, index: usize) {
        let Some(list) = self.font_list_layout else { return; };
        if self.font_choice_count == 0 { return; }
        let index = index.min(self.font_choice_count - 1);
        let top = index as f32 * FONT_ROW_H;
        let height = list.bottom - list.top;
        self.font_scroll_y = self.font_scroll_y.clamp((top + FONT_ROW_H - height).max(0.0), top)
            .min(self.font_max_scroll);
        self.font_cursor = Some(index);
        let row_top = list.top + top - self.font_scroll_y;
        self.reveal_body_rect(D2D_RECT_F { top: row_top, bottom: row_top + FONT_ROW_H, ..list });
    }

    fn font_choice_action(&self) -> Option<SettingsAction> {
        let index = self.font_cursor?;
        let has_default = self.font_query.trim().is_empty();
        if has_default && index == 0 {
            Some(SettingsAction::ChooseFont(None))
        } else {
            let fonts = matching_fonts(&self.fonts, &self.font_query);
            Some(SettingsAction::ChooseFont(Some(fonts.get(index - usize::from(has_default))?.key.clone())))
        }
    }

    pub fn key_down(
        &mut self,
        key: VIRTUAL_KEY,
        prefs: &mut Prefs,
        items: &[StripItem],
    ) -> (bool, Option<SettingsAction>) {
        self.input.hover = None;
        self.invalidate();
        if self.active_slider.is_some()
            || self.rail_drag_key.is_some()
            || self.row_drag.is_some()
            || self.input.pressed.is_some()
        {
            if key == VK_ESCAPE {
                let dirty = self.cancel_press(prefs);
                unsafe {
                    let _ = ReleaseCapture();
                }
                return (dirty, None);
            }
            return (false, None);
        }
        let font_navigation = self.font_dropdown_open
            && (self.input.focus == Some(Target::FontList)
                || (self.input.focus == Some(Target::Edit) && self.edit_purpose == EditPurpose::FontSearch)
                || self.font_edit_owns(unsafe { GetFocus() }));
        match key {
            VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT if font_navigation && unsafe { GetKeyState(VK_CONTROL.0 as i32) >= 0 } => {
                if self.font_choice_count != 0 {
                    let page = self.font_list_layout.map_or(1, |rect| ((rect.bottom - rect.top) / FONT_ROW_H) as isize).max(1);
                    let step = match key { VK_UP => -1, VK_DOWN => 1, VK_PRIOR => -page, _ => page };
                    let first = (self.font_scroll_y / FONT_ROW_H).floor() as usize;
                    let index = self.font_cursor.map_or_else(
                        || if step < 0 { first } else { first.saturating_add_signed(step - 1) },
                        |current| current.saturating_add_signed(step),
                    );
                    self.focus_edit_pending = false;
                    self.input.focus = Some(Target::FontList);
                    unsafe { let _ = SetFocus(self.hwnd); }
                    self.reveal_font_choice(index);
                }
                return (false, None);
            }
            VK_RETURN | VK_SPACE if self.font_dropdown_open && self.input.focus == Some(Target::FontList) => {
                let action = self.font_choice_action();
                return (false, action.filter(|action| self.hits.iter().any(|hit| hit.action == *action
                    && self.font_list_rect.is_some_and(|list| rect_fits(hit.rect, list)))));
            }
            VK_ESCAPE if self.pending_exit_confirm => {
                return (false, Some(SettingsAction::CancelExitApp))
            }
            VK_ESCAPE if self.alert_edit.is_some() => self.end_alert_edit(),
            VK_ESCAPE if self.service_edit.is_some() => self.cancel_service_edit(),
            VK_ESCAPE if self.font_dropdown_open => {
                return (false, Some(SettingsAction::ToggleFontDropdown))
            }
            VK_ESCAPE => self.hide(),
            VK_TAB => {
                let focus = unsafe { GetFocus() };
                if self.edit_owns(focus) {
                    self.edit_focused(focus);
                }
                let backwards = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
                if font_navigation {
                    self.tab_from_font(backwards);
                } else {
                    self.tab(backwards);
                }
            }
            VK_PRIOR | VK_NEXT => {
                let rail = self.all_rail_focus.iter().any(|(_, target, _)| self.input.focus.as_ref() == Some(target));
                self.on_mouse_wheel(
                    if rail { 0 } else { self.client_w },
                    self.client_h / 2,
                    if key == VK_PRIOR { 120 } else { -120 },
                );
            }
            VK_RETURN | VK_SPACE => {
                if key == VK_RETURN && self.can_submit_edit(self.edit_purpose)
                    && (matches!(self.input.focus, Some(Target::Edit | Target::ServiceName)) || self.edit_owns(unsafe { GetFocus() }))
                {
                    let action = self.hits.iter().find(|h| edit_submits(&h.action, self.edit_purpose));
                    return (false, action.map(|h| h.action.clone()));
                }
                if let Some(Target::Button(action)) = &self.input.focus {
                    let visible = self.input.focused_button(&self.hits, &self.all_rail_focus).is_some();
                    if visible && (!needs_edit(action) || self.can_submit_edit(self.edit_purpose) && edit_submits(action, self.edit_purpose)) {
                        return (false, Some(action.clone()));
                    }
                }
            }
            VK_UP | VK_DOWN if unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 } => {
                if let Some(Target::Button(action)) = &self.input.focus {
                    if let Some(step) = self.service_step(action, key == VK_DOWN) {
                        return (false, Some(step));
                    }
                }
                if let Some(Target::Button(SettingsAction::TogglePopupCard(page, card)
                    | SettingsAction::StepPopupCard(page, card, _))) = &self.input.focus
                {
                    return (false, Some(SettingsAction::StepPopupCard(page.clone(), card, key == VK_DOWN)));
                }
                let Some(Target::Button(SettingsAction::SelectPage(Some(current)))) =
                    &self.input.focus
                else {
                    return (false, None);
                };
                let Some(index) = items.iter().position(|item| item.key == *current) else {
                    return (false, None);
                };
                let down = key == VK_DOWN;
                let Some(target) = items.get(index.wrapping_add_signed(if down { 1 } else { -1 }))
                else {
                    return (false, None);
                };
                let keys: Vec<_> = items.iter().map(|item| item.key.as_str()).collect();
                match prefs.update_and_save(|p| p.move_item(&keys, current, &target.key, down)) {
                    Ok(true) => {
                        if !self.rail_rows.iter().any(|row| row.key == target.key) {
                            self.on_mouse_wheel(0, self.client_h / 2, if down { -120 } else { 120 });
                        }
                        return (true, None);
                    }
                    Err(e) => self.save_error = Some(e.to_string()),
                    _ => {}
                }
            }
            VK_LEFT | VK_RIGHT | VK_DOWN | VK_UP => {
                if let Some(Target::Slider(id)) = &self.input.focus {
                    if let Some(sl) = self.sliders.iter_mut().find(|s| &s.id == id) {
                        let step = if key == VK_LEFT || key == VK_DOWN {
                            -1
                        } else {
                            1
                        };
                        let value = (sl.value + step).clamp(sl.min, sl.max);
                        if sl.value == value {
                            return (false, None);
                        }
                        let x = sl.track_rect.left
                            + (sl.track_rect.right - sl.track_rect.left) * (value - sl.min) as f32
                                / (sl.max - sl.min) as f32;
                        if let Err(err) = prefs.update_and_save(|p| apply_slider_value(sl, x, p)) {
                            self.save_error = Some(err.to_string());
                        } else {
                            sl.value = value;
                            let changed = sl.id.clone();
                            self.invalidate_slider_undo(&changed);
                            return (true, None);
                        }
                    }
                } else {
                    self.tab(key == VK_LEFT || key == VK_UP);
                }
            }
            _ => {}
        }
        (false, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursors_follow_active_settings_controls_at_high_dpi() {
        let mut win = SettingsWindow::new("input");
        win.dpi = 192.0;
        let row = |top| D2D_RECT_F { left: 300.0, right: 390.0, top, bottom: top + 30.0 };
        win.hits.push(HitRegion { rect: row(10.0), action: SettingsAction::SetServiceInterval(30) });
        win.input.edit_rect = Some(row(50.0));
        win.input.service_name_rect = Some(row(90.0));
        win.sliders.push(SliderHit {
            value: 12, id: SliderId::UiFont, min: 10, max: 14,
            track_rect: D2D_RECT_F { bottom: 134.0, ..row(130.0) },
        });
        win.body_view_rect = row(170.0);
        win.sort_rows.push(reorder::Row {
            item: reorder::Item::Service("google".into()), rect: row(160.0), grip: Some(row(160.0)),
        });
        assert!(win.cursor_at(606, 32) == Some(IDC_HAND));
        assert!(win.cursor_at(606, 104) == Some(IDC_IBEAM));
        assert!(win.cursor_at(606, 186) == Some(IDC_IBEAM));
        assert!(win.cursor_at(606, 250) == Some(IDC_SIZEWE));
        assert!(win.cursor_at(606, 330).is_none()); // clipped grip
        assert!(win.cursor_at(606, 350) == Some(IDC_SIZENS));
        assert!(win.cursor_at(398, 32).is_none());
    }

    #[test]
    fn repeated_action_keeps_focus_and_press_on_the_original_control() {
        let action = SettingsAction::SelectPage(Some("system:CPU".into()));
        let nav = D2D_RECT_F { left: 10.0, right: 190.0, top: 60.0, bottom: 94.0 };
        let preview = D2D_RECT_F { left: 300.0, right: 380.0, ..nav };
        let hits = [nav, preview].map(|rect| HitRegion { rect, action: action.clone() });
        let rail = [(nav, Target::Button(action.clone()), None)];
        let mut input = Interaction {
            focus: Some(Target::Button(action)),
            pressed: Some(hits[1].clone()),
            hover: Some((350.0, 70.0)),
            ..Default::default()
        };
        assert_eq!(input.focused_button(&hits, &rail), Some(nav));
        assert_eq!(input.focused_button(&hits[1..], &rail), None);
        assert_eq!(input.hover_feedback(&hits), Some((preview, true)));
        input.hover = Some((50.0, 70.0));
        assert_eq!(input.hover_feedback(&hits), Some((nav, false)));
    }

    #[test]
    fn button_requires_release_over_same_action() {
        let mut settings = SettingsWindow::new("input");
        let mut prefs = Prefs::default();
        settings.hits.push(HitRegion {
            rect: D2D_RECT_F {
                left: 300.,
                right: 400.,
                top: 20.,
                bottom: 60.,
            },
            action: SettingsAction::ExitApp,
        });
        assert!(!settings.on_lbutton_down(310, 30, &mut prefs));
        assert!(settings.on_lbutton_up(310, 80, &[], &mut prefs).1.is_none());
        settings.on_lbutton_down(310, 30, &mut prefs);
        settings.hits[0].action = SettingsAction::ToggleLogin;
        assert!(settings.on_lbutton_up(310, 30, &[], &mut prefs).1.is_none());
        settings.on_lbutton_down(310, 30, &mut prefs);
        assert_eq!(
            settings.on_lbutton_up(310, 30, &[], &mut prefs).1,
            Some(SettingsAction::ToggleLogin)
        );
    }

    #[test]
    fn enter_for_visible_editor_does_not_submit_after_scroll() {
        let mut win = SettingsWindow::new("edit");
        let mut prefs = Prefs::default();
        win.edit_purpose = EditPurpose::ServiceAddress;
        win.input.focus = Some(Target::Edit);
        let rect = D2D_RECT_F { left: 300.0, top: 72.0, right: 540.0, bottom: 104.0 };
        win.input.edit_rect = Some(rect);
        win.hits.push(HitRegion { rect, action: SettingsAction::SaveService });
        assert_eq!(win.key_down(VK_RETURN, &mut prefs, &[]).1, Some(SettingsAction::SaveService));
        win.input.edit_rect = None;
        assert!(win.key_down(VK_RETURN, &mut prefs, &[]).1.is_none());
    }

    #[test]
    fn enter_submits_only_the_current_edit() {
        assert!(edit_submits(&SettingsAction::SearchCity, EditPurpose::CitySearch));
        assert!(!edit_submits(&SettingsAction::SaveService, EditPurpose::CitySearch));
        assert!(edit_submits(&SettingsAction::SaveService, EditPurpose::ServiceAddress));
        assert!(!edit_submits(&SettingsAction::SearchCity, EditPurpose::ServiceAddress));
        let purpose = EditPurpose::AlertValue(AlertKind::CpuLoad, AlertField::Threshold);
        assert!(edit_submits(&SettingsAction::SaveAlert(AlertKind::CpuLoad, AlertField::Threshold), purpose));
        assert!(!edit_submits(&SettingsAction::SaveAlert(AlertKind::GpuLoad, AlertField::Threshold), purpose));
        assert!(!edit_submits(&SettingsAction::SaveAlert(AlertKind::CpuLoad, AlertField::Cooldown), purpose));
    }

    #[test]
    fn themed_settings_render_with_reachable_controls() {
        use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
        use windows::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
        use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, RegisterClassW, WNDCLASSW};
        unsafe extern "system" fn test_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            DefWindowProcW(hwnd, msg, w, l)
        }
        let mut gfx = Graphics::new().unwrap();
        let mut prefs = Prefs::default();
        let weather = WeatherModule::new(&prefs);
        let ai = AiModule::new();
        let power = crate::power::PowerModule::new();
        let update = UpdateModule::new();
        let mut win = SettingsWindow::new("StatBarThemeTest");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(test_proc),
            hInstance: unsafe { GetModuleHandleW(None).unwrap().into() },
            lpszClassName: PCWSTR(win.class_name.as_ptr()),
            ..Default::default()
        };
        assert_ne!(unsafe { RegisterClassW(&wc) }, 0);
        win.ensure_window(&prefs);
        assert!(!win.hwnd.0.is_null());
        let items: Vec<_> = ["CPU", "MEM", "GPU", "DISK", "NET"]
            .into_iter()
            .map(|label| StripItem {
                title: label.to_owned(),
                key: format!("system:{label}"),
                hint: String::new(),
                content: CellContent::Gauge {
                    label: label.into(),
                    reading: "68%".into(),
                    percent: Some(68.0),
                    accent: crate::theme::BLUE,
                },
            })
            .collect();
        prefs.set_meter_kind("system:CPU", MeterKind::Horizontal);
        prefs.edit_style("system:CPU", |style| style.horizontal_width = Some(96));
        prefs.ui_font_size = 14;
        gfx.ui_font_scale = prefs.ui_font_scale();
        let dc = unsafe { GetDC(win.hwnd) };
        for (mode, width, height) in [
            (0, 888.0, 744.0),
            (1, 888.0, 744.0),
            (2, 888.0, 744.0),
            (1, 716.0, 440.0),
            (1, 670.0, 352.0),
        ] {
            let scale = unsafe { GetDpiForWindow(win.hwnd) }.max(96) as f32 / 96.0;
            unsafe {
                MoveWindow(
                    win.hwnd,
                    0,
                    0,
                    (width * scale) as i32,
                    (height * scale) as i32,
                    false,
                )
                .unwrap();
            }
            prefs.theme_mode = mode;
            for page in [None, Some("system:CPU".to_owned())] {
                win.selected = page;
                win.scroll_y = 0.0;
                win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
                assert!(!win.hits.is_empty());
                assert!(win
                    .hits
                    .iter()
                    .all(|h| h.rect.left < h.rect.right && h.rect.top < h.rect.bottom));
                if win.selected.is_some() {
                    win.scroll_y = win.max_scroll;
                    win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
                    assert!(win
                        .hits
                        .iter()
                        .any(|hit| matches!(hit.action, SettingsAction::ApplyAll(_))));
                } else {
                    assert!(win.all_body_focus.iter().filter_map(|(_, target)| match target {
                        Target::Button(SettingsAction::SetTheme(mode)) => Some(*mode),
                        _ => None,
                    }).eq([0, 1, 2]));
                    win.input.focus = Some(Target::Button(SettingsAction::SetTheme(2)));
                    for choice in &SCHEMES {
                        win.tab(false);
                        win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
                        let action = SettingsAction::SetColorScheme(choice.id);
                        assert!(win.hits.iter().any(|hit| hit.action == action), "{}", choice.name);
                        assert_eq!(win.key_down(VK_SPACE, &mut prefs, &items).1, Some(action));
                    }
                    win.input.focus = None;
                }
            }

            if width == 670.0 {
                let net = items.last().unwrap().key.clone();
                if prefs.shown(&net) { prefs.toggle_item(&net); }
                assert!(!prefs.shown(&net));
                win.select_page(None, &prefs);
                win.rail_scroll_y = 0.0;
                win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
                assert!(win.rail_list_clip.bottom > win.rail_list_clip.top);
                assert!(!win.hits.iter().any(|h| h.action == SettingsAction::ToggleItem(net.clone())));
                // Opening an offscreen item reveals it once, then leaves manual scrolling alone.
                win.select_page(Some(net.clone()), &prefs);
                win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
                let row = win.rail_rows.iter().find(|row| row.key == net).unwrap();
                assert!((row.rect.bottom - row.rect.top - 34.0).abs() < 0.01);
                let revealed = win.rail_scroll_y;
                win.on_mouse_wheel(30, 100, 120);
                win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
                assert!(win.rail_scroll_y < revealed);
                win.select_page(None, &prefs);
                win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
                let mut expected = vec![SettingsAction::SelectPage(None)];
                expected.extend([SOURCES_KEY, DEVICES_KEY, ALERTS_KEY].map(|k| SettingsAction::SelectPage(Some(k.into()))));
                expected.extend(items.iter().flat_map(|item| [
                    SettingsAction::SelectPage(Some(item.key.clone())),
                    SettingsAction::ToggleItem(item.key.clone()),
                ]));
                for action in &expected {
                    win.key_down(VK_TAB, &mut prefs, &items);
                    win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
                    assert!(win.input.focus == Some(Target::Button(action.clone())));
                    assert!(win.hits.iter().any(|h| h.rect.left < RAIL_W && h.action == *action));
                }
                assert_eq!(win.key_down(VK_SPACE, &mut prefs, &items).1, Some(SettingsAction::ToggleItem(net)));
                for action in expected.iter().rev().skip(1) {
                    win.tab(true);
                    win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
                    assert!(win.input.focus == Some(Target::Button(action.clone())));
                    assert!(win.hits.iter().any(|h| h.rect.left < RAIL_W && h.action == *action));
                }
            }

            win.select_page(Some("system:NET".into()), &prefs);
            win.scroll_y = 400.0;
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            assert_eq!(win.edit_purpose, EditPurpose::None);
            assert!(!win.all_body_focus.iter().any(|(_, target)| *target == Target::Edit));
            // Shift+Tab from the interval selector reveals the Add action above the viewport.
            win.input.focus = Some(Target::Button(SettingsAction::SetServiceInterval(0)));
            win.tab(true);
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            let type_draft = |win: &mut SettingsWindow, text: &str| {
                let text = to_wide(text);
                unsafe { SetWindowTextW(win.edit_hwnd, PCWSTR(text.as_ptr())).unwrap(); }
                win.on_edit_changed(); // The test WndProc does not dispatch EN_CHANGE.
            };
            assert_eq!(win.key_down(VK_RETURN, &mut prefs, &items).1, Some(SettingsAction::EditService(None)));
            for interval in crate::config::SERVICE_INTERVALS {
                win.tab(false);
                win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
                assert_eq!(win.key_down(VK_SPACE, &mut prefs, &items).1, Some(SettingsAction::SetServiceInterval(interval)));
            }
            for service in &crate::monitor::network::SERVICES {
                win.tab(false);
                win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
                let action = SettingsAction::ToggleService(service.id);
                assert_eq!(win.key_down(VK_SPACE, &mut prefs, &items).1, Some(action));
            }
            win.begin_service_edit(None, &prefs);
            for _ in 0..2 {
                win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            }
            assert_eq!(win.edit_purpose, EditPurpose::ServiceAddress);
            assert!(!win.service_name_hwnd.0.is_null());
            assert!(win.edit_owns(win.service_name_hwnd));
            let address = win.input.edit_rect.unwrap();
            let name = win.input.service_name_rect.unwrap();
            assert!((name.left - address.right - CONTROL_GAP).abs() < 0.01);
            assert_eq!((address.top, address.bottom), (name.top, name.bottom));
            assert_eq!(address.bottom - address.top, button::HEIGHT);
            for hwnd in [win.edit_hwnd, win.service_name_hwnd] {
                use windows::Win32::Foundation::POINT;
                use windows::Win32::Graphics::Gdi::ScreenToClient;
                use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
                let mut rect = RECT::default();
                unsafe { GetWindowRect(hwnd, &mut rect).unwrap(); }
                let mut origin = POINT { x: rect.left, y: rect.top };
                assert!(unsafe { ScreenToClient(win.hwnd, &mut origin) }.as_bool());
                let line_center = origin.y as f32 + win.edit_font.as_ref().unwrap().line_px as f32 * 0.5;
                let control_center = (address.top + address.bottom) * 0.5 * win.dpi / 96.0;
                assert!((line_center - control_center).abs() <= 0.501);
            }
            assert!(win.hits.iter().any(|hit| hit.action == SettingsAction::SaveService));
            type_draft(&mut win, "not a hostname");
            win.tab(false);
            assert!(win.input.focus == Some(Target::ServiceName));
            unsafe { SetWindowTextW(win.service_name_hwnd, PCWSTR(to_wide("家里 NAS").as_ptr())).unwrap(); }
            win.on_edit_changed();
            assert_eq!(win.service_edit.as_ref().unwrap().name, "家里 NAS");
            assert_eq!(win.read_edit_text(), "not a hostname");
            assert_eq!(win.key_down(VK_RETURN, &mut prefs, &items).1, Some(SettingsAction::SaveService));
            assert!(!win.save_service(&mut prefs));
            assert!(win.service_edit.as_ref().unwrap().error.is_some());
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            assert_eq!(SettingsWindow::control_text(win.service_name_hwnd), "家里 NAS");
            win.on_mouse_wheel(win.client_w, win.client_h / 2, -120);
            assert!(win.key_down(VK_RETURN, &mut prefs, &items).1.is_none());
            win.scroll_y = 0.0;
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            win.reveal_edit_pending = true;
            for _ in 0..2 {
                win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            }
            assert_eq!(SettingsWindow::control_text(win.service_name_hwnd), "家里 NAS");
            assert_eq!(win.read_edit_text(), "not a hostname");
            type_draft(&mut win, "nas.example");
            unsafe { SetWindowTextW(win.service_name_hwnd, PCWSTR(to_wide(&"甲".repeat(65)).as_ptr())).unwrap(); }
            win.on_edit_changed();
            assert!(!win.save_service(&mut prefs));
            assert!(win.input.focus == Some(Target::ServiceName));
            win.tab(true);
            assert!(win.input.focus == Some(Target::Edit));
            win.key_down(VK_ESCAPE, &mut prefs, &items);
            assert!(win.service_edit.is_none());
            assert!(win.input.service_name_rect.is_none());
            assert!(prefs.custom_services.is_empty());
            win.select_page(Some(ALERTS_KEY.into()), &prefs);
            win.select_alert_group(true);
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            assert!(win.all_body_focus.iter().any(|(_, target)| *target == Target::Button(
                SettingsAction::ToggleAlert(AlertKind::AiDailyTokens)
            )));
            assert!(win.all_body_focus.iter().any(|(_, target)| *target == Target::Button(
                SettingsAction::EditAlert(AlertKind::AiDailyCost, AlertField::Threshold)
            )));
            for kind in [AlertKind::AiQuotaReset, AlertKind::AiGatewayUnavailable] {
                assert!(!win.all_body_focus.iter().any(|(_, target)| *target == Target::Button(
                    SettingsAction::EditAlert(kind, AlertField::Threshold)
                )));
            }
            win.begin_alert_edit(AlertKind::AiDailyTokens, AlertField::Threshold, &prefs);
            // The editor scrolls into view after the expanded row is measured.
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            assert_eq!(win.edit_purpose, EditPurpose::AlertValue(AlertKind::AiDailyTokens, AlertField::Threshold));
            type_draft(&mut win, "bad draft");
            assert!(!win.save_alert_edit(AlertKind::AiDailyTokens, AlertField::Threshold, &mut prefs));
            let error = win.alert_edit.as_ref().unwrap().error.clone();
            assert!(error.is_some());
            let edit_action = SettingsAction::EditAlert(AlertKind::AiDailyTokens, AlertField::Threshold);
            win.scroll_y = (win.scroll_y - 40.0).max(0.0);
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            let button = win.hits.iter().find(|hit| hit.action == edit_action).unwrap().rect;
            let x = ((button.left + button.right) * 0.5 * scale) as i32;
            let y = ((button.top + button.bottom) * 0.5 * scale) as i32;
            win.on_lbutton_down(x, y, &mut prefs);
            assert_eq!(win.on_lbutton_up(x, y, &[], &mut prefs).1, Some(edit_action));
            win.begin_alert_edit(AlertKind::AiDailyTokens, AlertField::Threshold, &prefs);
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            assert_eq!(win.edit_purpose, EditPurpose::AlertValue(AlertKind::AiDailyTokens, AlertField::Threshold));
            assert_eq!(win.read_edit_text(), "bad draft");
            assert_eq!(win.alert_edit.as_ref().unwrap().error, error);
            win.select_alert_group(false);
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            assert_eq!(win.edit_purpose, EditPurpose::None);
            assert!(win.key_down(VK_RETURN, &mut prefs, &items).1.is_none_or(|a| !matches!(a, SettingsAction::SaveAlert(..))));
            win.select_alert_group(true);
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            assert_eq!(win.read_edit_text(), "bad draft");
            assert_eq!(win.alert_edit.as_ref().unwrap().error, error);
            win.select_page(Some("system:NET".into()), &prefs);
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            assert_eq!(win.edit_purpose, EditPurpose::None);
            assert!(win.input.edit_rect.is_none());

            win.select_page(Some(DEVICES_KEY.into()), &prefs);
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            assert!(win.all_body_focus.iter().any(|(_, target)| *target == Target::Button(
                SettingsAction::SelectPage(Some("power:pc".into()))
            )));
            win.select_page(Some("power:pc".into()), &prefs);
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            assert!(win.all_body_focus.iter().any(|(_, target)| *target == Target::Button(
                SettingsAction::TogglePopupCard("power:pc".into(), "watts")
            )));
            assert!(!win.all_body_focus.iter().any(|(_, target)| {
                matches!(target, Target::Button(SettingsAction::SetProcessCount(..)))
            }));
        }
        // Drive the short-window dropdown through the same key handler as the native EDIT.
        win.select_page(None, &prefs);
        win.fonts = (0..24).map(|index| FontChoice {
            key: format!("Test Face {index:02}"), display: format!("Test Face {index:02}"), has_cjk: false,
        }).collect();
        win.font_dropdown_open = true;
        win.reveal_edit_pending = true;
        win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
        win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
        assert!(win.font_edit_owns(win.edit_hwnd));
        let last = SettingsAction::ChooseFont(Some("Test Face 23".into()));
        assert!(!win.hits.iter().any(|h| h.action == last));
        win.key_down(VK_DOWN, &mut prefs, &items);
        assert!(win.input.focus == Some(Target::FontList));
        for _ in 0..24 { win.key_down(VK_NEXT, &mut prefs, &items); }
        win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
        assert!(win.font_scroll_y > 0.0);
        assert_eq!(win.key_down(VK_RETURN, &mut prefs, &items).1, Some(last));
        win.key_down(VK_PRIOR, &mut prefs, &items);
        assert!(win.font_cursor.unwrap() < 24);
        win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
        win.tab_from_font(true); // Shift+Tab from candidate list.
        win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
        assert!(win.font_dropdown_open && win.input.focus == Some(Target::Edit));
        assert_eq!(win.edit_purpose, EditPurpose::FontSearch);
        win.key_down(VK_DOWN, &mut prefs, &items);
        assert!(win.input.focus == Some(Target::FontList));
        win.key_down(VK_TAB, &mut prefs, &items);
        assert!(!win.font_dropdown_open && win.input.focus != Some(Target::FontList));
        win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
        win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
        assert!(matches!(win.input.focus, Some(Target::Button(SettingsAction::SetStripWeight(_)))));
        assert!(win.hits.iter().any(|h| matches!(h.action, SettingsAction::SetStripWeight(_))));

        let item = |key: &str, title: &str| StripItem {
            key: key.into(), title: title.into(), ..items[0].clone()
        };
        let online = [item("power:bedroom", "设备电量 · Keyboard")];
        win.select_page(Some("power:bedroom".into()), &prefs);
        win.paint(dc, &gfx, &online, &prefs, &weather, &ai, &power, &update);
        win.reveal_edit_pending = true;
        win.paint(dc, &gfx, &online, &prefs, &weather, &ai, &power, &update);
        win.paint(dc, &gfx, &online, &prefs, &weather, &ai, &power, &update);
        assert_eq!(win.edit_purpose, EditPurpose::PowerAlias);
        let type_text = to_wide("Board");
        unsafe { SetWindowTextW(win.edit_hwnd, PCWSTR(type_text.as_ptr())).unwrap(); }
        win.on_edit_changed();
        win.paint(dc, &gfx, &[], &prefs, &weather, &ai, &power, &update);
        assert_eq!(win.selected.as_deref(), Some("power:bedroom"));
        assert_eq!(win.selected_title.as_deref(), Some("Keyboard"));
        assert!(win.unavailable_scroll.is_some());
        assert!(win.all_body_focus.is_empty());
        assert_eq!(win.edit_purpose, EditPurpose::None);
        assert!(win.key_down(VK_RETURN, &mut prefs, &[]).1.is_none());
        win.paint(dc, &gfx, &online, &prefs, &weather, &ai, &power, &update);
        assert!(win.unavailable_scroll.is_none());
        assert_eq!(win.edit_purpose, EditPurpose::PowerAlias);
        assert_eq!(win.read_edit_text(), "Board");

        let online = [item("ai:test", "Test AI")];
        win.select_page(Some("ai:test".into()), &prefs);
        win.paint(dc, &gfx, &online, &prefs, &weather, &ai, &power, &update);
        win.paint(dc, &gfx, &[], &prefs, &weather, &ai, &power, &update);
        assert_eq!(win.selected_title.as_deref(), Some("Test AI"));
        assert!(win.unavailable_scroll.is_some() && win.all_body_focus.is_empty());
        win.paint(dc, &gfx, &online, &prefs, &weather, &ai, &power, &update);
        assert!(win.unavailable_scroll.is_none() && !win.all_body_focus.is_empty());

        unsafe {
            let _ = ReleaseDC(win.hwnd, dc);
        }
    }

    #[test]
    fn slider_invalidates_only_snapshots_that_cover_its_value() {
        let mut win = SettingsWindow::new("input");
        let prefs = Prefs::default();
        for reset in [true, false] {
            win.undo = Some(StyleUndo {
                before: StyleSnapshot::capture(&prefs, reset),
            });
            win.invalidate_slider_undo(&SliderId::ItemFont("system:NET".into()));
            assert!(win.undo.is_some());
            win.invalidate_slider_undo(&SliderId::GlobalDiameter);
            assert_eq!(win.undo.is_none(), reset);
            win.invalidate_slider_undo(&SliderId::ItemDiameter("system:CPU".into()));
            assert!(win.undo.is_none());
        }
    }

    #[test]
    fn cancelling_slide_restores_inheritance() {
        let mut settings = SettingsWindow::new("input");
        let mut prefs = Prefs::default();
        settings.sliders.push(SliderHit {
            value: 20,
            id: SliderId::ItemDiameter("system:CPU".into()),
            min: 10,
            max: 28,
            track_rect: D2D_RECT_F {
                left: 300.,
                right: 400.,
                top: 20.,
                bottom: 24.,
            },
        });
        settings.on_lbutton_down(390, 21, &mut prefs);
        assert!(prefs.style_for("system:CPU").diameter.is_some());
        assert!(settings.cancel_press(&mut prefs));
        assert!(prefs.style_for("system:CPU").diameter.is_none());
    }
}
