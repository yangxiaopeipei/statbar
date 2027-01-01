use super::*;
use crate::config::{normalize_service_name, CustomService, ServiceItem, MAX_CUSTOM_SERVICES, SERVICE_INTERVALS};
use crate::ui::icons::draw_service_icon;
use crate::ui::{compact_address, service_label};

pub(super) struct Draft {
    original: Option<String>,
    pub(super) text: String,
    pub(super) name: String,
    pub(super) error: Option<&'static str>,
}

impl Draft {
    fn message(&self) -> &'static str {
        self.error.unwrap_or("可填域名、IP 或 HTTP(S) 网址。默认使用 HTTPS，支持端口和路径。")
    }

    pub(super) fn extra_height(&self, g: &Graphics, family: Option<&str>, width: f32) -> f32 {
        button::HEIGHT + 4.0 + CONTROL_GAP + wrapped_height(g, family, self.message(), 11.5, width)
    }
}

impl SettingsWindow {
    pub(super) fn begin_service_edit(&mut self, url: Option<String>, prefs: &Prefs) {
        let name = url.as_ref().and_then(|url| prefs.custom_services.iter().find(|s| s.url == *url))
            .map(|s| s.name.clone()).unwrap_or_default();
        self.hide_edit();
        self.service_edit = Some(Draft {
            text: url.clone().unwrap_or_default(),
            name,
            original: url,
            error: None,
        });
        self.input.focus = Some(input::Target::Edit);
        self.reveal_edit_pending = true;
    }

    fn finish_service_edit(&mut self, url: Option<String>) {
        self.service_edit = None;
        self.focus_edit_pending = false;
        self.reveal_edit_pending = false;
        self.hide_edit();
        self.input.focus = Some(input::Target::Button(SettingsAction::EditService(url)));
        self.reveal_focus_pending = true;
    }

    pub(super) fn cancel_service_edit(&mut self) {
        if let Some(draft) = self.service_edit.take() {
            self.finish_service_edit(draft.original);
        }
    }

    pub(super) fn save_service(&mut self, prefs: &mut Prefs) -> bool {
        if !self.can_submit_edit(EditPurpose::ServiceAddress) || self.service_name_hwnd.0.is_null() {
            return false;
        }
        let text = self.read_edit_text();
        let raw_name = Self::control_text(self.service_name_hwnd);
        let Some(draft) = &mut self.service_edit else { return false };
        draft.text = text;
        draft.name = raw_name;
        let url = match prefs.validate_service_url(&draft.text, draft.original.as_deref()) {
            Ok(url) => url,
            Err(message) => {
                draft.error = Some(message);
                self.input.focus = Some(input::Target::Edit);
                self.reveal_edit_pending = true;
                return false;
            }
        };
        let name = match normalize_service_name(&draft.name) {
            Ok(name) => name,
            Err(message) => {
                draft.error = Some(message);
                self.input.focus = Some(input::Target::ServiceName);
                self.reveal_edit_pending = true;
                return false;
            }
        };
        let saved = if let Some(old) = &draft.original {
            let Some(i) = prefs.custom_services.iter().position(|s| s.url == *old) else { return false };
            if *old == url && prefs.custom_services[i].name == name {
                self.finish_service_edit(Some(url));
                return false;
            }
            let old = old.clone();
            self.commit_setting(prefs, |p| {
                p.replace_service_order_key(&old, Some(&url));
                p.custom_services[i].url = url.clone();
                p.custom_services[i].name = name;
            })
        } else {
            self.commit_setting(prefs, |p| {
                p.custom_services.push(CustomService { url: url.clone(), name, enabled: true });
            })
        };
        if saved {
            self.finish_service_edit(Some(url));
        }
        saved
    }

    pub(super) fn remove_service(&mut self, prefs: &mut Prefs) -> bool {
        let Some(url) = self.service_edit.as_ref().and_then(|d| d.original.as_ref()) else { return false };
        let Some(i) = prefs.custom_services.iter().position(|s| s.url == *url) else { return false };
        if !self.commit_setting(prefs, |p| {
            let removed = p.custom_services.remove(i);
            p.replace_service_order_key(&removed.url, None);
        }) {
            return false;
        }
        self.finish_service_edit(prefs.custom_services.get(i).map(|s| s.url.clone()));
        true
    }
}

pub(super) const FIELD_LABEL_H: f32 = 22.0;

fn row_height(item: ServiceItem<'_>) -> f32 {
    match item {
        ServiceItem::Custom(s) if !s.name.is_empty() => 52.0,
        _ => LIST_ROW_H,
    }
}

// Keep the two controls on the same baseline so they enter and leave the viewport together.
pub(super) fn fields(rect: D2D_RECT_F) -> (D2D_RECT_F, D2D_RECT_F) {
    let width = rect.right - rect.left;
    let name_w = (width * 0.34).clamp(132.0, 210.0).min(width * 0.46);
    let name = D2D_RECT_F { left: rect.right - name_w, ..rect };
    (D2D_RECT_F { right: name.left - CONTROL_GAP, ..rect }, name)
}

impl SettingsWindow {
    pub(super) fn service_step(&self, action: &SettingsAction, down: bool) -> Option<SettingsAction> {
        if self.service_edit.is_some() { return None; }
        let key = match action {
            SettingsAction::ToggleService(id) => *id,
            SettingsAction::ToggleCustomService(url) | SettingsAction::EditService(Some(url)) => url.as_str(),
            _ => return None,
        };
        let i = self.sort_rows.iter().position(|r| matches!(&r.item, reorder::Item::Service(k) if k == key))?;
        let other = self.sort_rows.get(i.checked_add_signed(if down { 1 } else { -1 })?)?;
        let reorder::Item::Service(target) = &other.item else { return None };
        Some(SettingsAction::MoveService(key.into(), target.clone(), down))
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    g: &Graphics, family: Option<&str>, pal: &Palette, prefs: &Prefs,
    x: f32, w: f32, y: f32, view: D2D_RECT_F, draft: Option<&Draft>, hits: &mut Vec<HitRegion>,
    tooltips: &mut Vec<(D2D_RECT_F, String)>, desired_edit: &mut Option<(EditPurpose, D2D_RECT_F, String)>,
    rows: &mut Vec<reorder::Row>,
) -> f32 {
    let left = x;
    let right = x + w;
    let header = D2D_RECT_F { left, top: y, right, bottom: y + button::HEIGHT };
    let add_w = action_width(g, family, "添加服务");
    let add = D2D_RECT_F { left: right - add_w, ..header };
    section_heading(g, family, pal, "服务状态", header, left,
        if draft.is_none() { add.left - CONTROL_GAP } else { right });
    let items = prefs.ordered_services();
    let hint = if !prefs.card_visible("system:NET", "quality") {
        "“网络诊断”已隐藏。请在下方“详情弹窗”中开启“网络诊断”，以检测所选服务。"
    } else if !items.iter().any(|s| s.enabled(prefs)) {
        "尚未启用服务。请打开需要测速的服务，或点“添加服务”填写网址。"
    } else {
        "打开网络详情时先测一次，点“刷新”可重测。关闭详情后停止自动测速。"
    };
    let editing = draft.and_then(|d| d.original.as_deref());
    let editor_h = draft.map_or(0.0, |d| FIELD_LABEL_H + button::HEIGHT + d.extra_height(g, family, w) + CONTROL_GAP);
    let count = prefs.custom_services.len();
    let guide = if draft.is_some() {
        format!("自定义地址  {count}/{MAX_CUSTOM_SERVICES}")
    } else {
        "拖动手柄或按 Ctrl + ↑ / ↓ 排序".into()
    };
    let guide_h = wrapped_height(g, family, &guide, 11.5, w);
    let top = header.bottom + 4.0;
    draw_wrapped_text(g, family, &guide, 11.5,
        D2D_RECT_F { left, top, right, bottom: top + guide_h }, pal.muted);
    if draft.is_none() && count < MAX_CUSTOM_SERVICES {
        button::text(g, family, pal, add, "添加服务", ButtonStyle::Normal);
        hits.push(HitRegion { rect: add, action: SettingsAction::EditService(None) });
    } else if draft.is_none() {
        draw_text_line(g, family, &format!("地址 {count}/{MAX_CUSTOM_SERVICES}"), 12.0, DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_TRAILING, add, hex_color(pal.muted));
    }
    let selected = SERVICE_INTERVALS.iter().position(|&s| s == prefs.service_interval_secs).unwrap_or(0);
    let labels = ["关闭", "10 秒", "30 秒", "1 分钟", "5 分钟"];
    let mut row = draw_choice_setting(
        g, family, pal, "自动测速间隔", &labels, selected, left, top + guide_h + 4.0, w,
        hits, |i| SettingsAction::SetServiceInterval(SERVICE_INTERVALS[i]),
    );
    draw_row_divider(g, pal, left, row, w);
    row += 4.0;

    let compact = w < 310.0 * g.ui_font_scale;
    let icon_left = left + if compact { 18.0 } else { 24.0 };
    let text_left = icon_left + 18.0 + CONTROL_GAP;
    for item in items {
        let key = item.key();
        if let Some(d) = draft.filter(|_| editing == Some(key)) {
            draw_editor(g, family, pal, d, left, right, row, view, hits, desired_edit);
            row += editor_h;
            continue;
        }
        let height = row_height(item);
        let mid = row + height * 0.5;
        let bounds = D2D_RECT_F { left, top: row, right, bottom: row + height };
        let toggle = toggle_rect(right, mid);
        let edit = button_rect(toggle.left - CONTROL_GAP, mid, if compact { 48.0 } else { SHORT_ACTION_W });
        let editable = matches!(item, ServiceItem::Custom(_)) && draft.is_none();
        let end = if editable { edit.left } else { toggle.left };
        if draft.is_none() {
            let grip = reorder::draw_grip(g, pal.muted, bounds);
            // The icon and label can start a drag, but the editor and switch cannot.
            rows.push(reorder::Row {
                item: reorder::Item::Service(key.into()), rect: bounds,
                grip: Some(D2D_RECT_F { right: end - CONTROL_GAP, ..grip }),
            });
        }
        draw_service_icon(g, pal, key, D2D_RECT_F {
            left: icon_left, right: icon_left + 18.0, top: mid - 9.0, bottom: mid + 9.0,
        });
        let label = D2D_RECT_F { left: text_left, right: end - CONTROL_GAP, ..edit };
        let action = match item {
            ServiceItem::Preset(service) => {
                draw_text_line(g, family, service.name, 13.0, DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_LEADING, label, hex_color(pal.ink));
                SettingsAction::ToggleService(service.id)
            }
            ServiceItem::Custom(service) => {
                draw_custom_label(g, family, pal, service, label, tooltips);
                if editable {
                    button::text(g, family, pal, edit, "编辑", ButtonStyle::Normal);
                    hits.push(HitRegion { rect: edit, action: SettingsAction::EditService(Some(key.into())) });
                }
                SettingsAction::ToggleCustomService(key.into())
            }
        };
        draw_settings_toggle(g, pal, toggle, item.enabled(prefs));
        hits.push(HitRegion { rect: expand_y(toggle, 5.0), action });
        row += height;
    }
    if let Some(d) = draft.filter(|d| d.original.is_none()) {
        draw_editor(g, family, pal, d, left, right, row, view, hits, desired_edit);
        row += editor_h;
    }
    let top = row + 6.0;
    let bottom = top + wrapped_height(g, family, hint, 11.5, w);
    draw_wrapped_text(g, family, hint, 11.5, D2D_RECT_F { left, top, right, bottom }, pal.muted);
    bottom + SECTION_GAP
}

fn draw_custom_label(g: &Graphics, family: Option<&str>, pal: &Palette, service: &CustomService,
    mut label: D2D_RECT_F, tooltips: &mut Vec<(D2D_RECT_F, String)>,
) {
    let (size, color) = if service.name.is_empty() {
        (12.0, pal.ink)
    } else {
        let mid = (label.top + label.bottom) * 0.5;
        let title = D2D_RECT_F { top: mid - 22.0, bottom: mid + 1.0, ..label };
        draw_text_line(g, family, &service.name, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING, title, hex_color(pal.ink));
        if text_width(g, family, &service.name, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) > title.right - title.left {
            tooltips.push((title, service.name.clone()));
        }
        label.top = title.bottom;
        label.bottom = mid + 22.0;
        (11.5, pal.muted)
    };
    if let Ok(fmt) = g.text_format(family, size * g.ui_font_scale, DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER) {
        let fits = |s: &str| g.measure_text_width(s, &fmt) <= label.right - label.left;
        if fits(&service.url) {
            g.draw_text(&service.url, &fmt, label, hex_color(color));
        } else {
            let name = service_label(&service.url);
            let short = compact_address(name, fits);
            g.draw_text(short.as_deref().unwrap_or(name), &fmt, label, hex_color(color));
            tooltips.push((label, service.url.clone()));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_editor(
    g: &Graphics, family: Option<&str>, pal: &Palette, draft: &Draft, left: f32, right: f32, y: f32,
    view: D2D_RECT_F, hits: &mut Vec<HitRegion>, desired_edit: &mut Option<(EditPurpose, D2D_RECT_F, String)>,
) {
    let input = D2D_RECT_F { left, top: y + FIELD_LABEL_H, right, bottom: y + FIELD_LABEL_H + button::HEIGHT };
    let (address, name) = fields(input);
    for (rect, label) in [(address, "测速地址"), (name, "显示名称（可选）")] {
        draw_text_line(g, family, label, 12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F { top: y, bottom: input.top - 2.0, ..rect }, hex_color(pal.muted));
    }
    *desired_edit = Some((EditPurpose::ServiceAddress, input, draft.text.clone()));
    let bottom = input.bottom + draft.extra_height(g, family, right - left);
    let mid = bottom - button::HEIGHT * 0.5;
    let save = button_rect(right, mid, SHORT_ACTION_W);
    let cancel = button_rect(save.left - CONTROL_GAP, mid, SHORT_ACTION_W);
    draw_wrapped_text(g, family, draft.message(), 11.5,
        D2D_RECT_F { left, top: input.bottom + 4.0, right, bottom: save.top - CONTROL_GAP },
        if draft.error.is_some() { pal.danger } else { pal.muted });
    if draft.original.is_some() {
        let rect = D2D_RECT_F { left, right: left + SHORT_ACTION_W, ..save };
        button::text(g, family, pal, rect, "移除", ButtonStyle::Danger);
        hits.push(HitRegion { rect, action: SettingsAction::RemoveService });
    }
    button::text(g, family, pal, cancel, "取消", ButtonStyle::Normal);
    hits.push(HitRegion { rect: cancel, action: SettingsAction::CancelServiceEdit });
    let label = if draft.original.is_some() { "保存" } else { "添加" };
    button::text(g, family, pal, save, label, ButtonStyle::submit(rect_fits(input, view)));
    hits.push(HitRegion { rect: save, action: SettingsAction::SaveService });
}
