use super::*;
use crate::power::Peripheral;
use crate::ui::icons::device_icon;
use crate::ui::meter::fill_shape;

const PAGE_SIZE: usize = 4;
const ROW_HEIGHT: f32 = 48.0;
const DRAWER_ROW_H: f32 = 22.0;
const DRAWER_ACTION_H: f32 = button::HEIGHT + 4.0;
const DRAWER_PAD_T: f32 = 2.0;
const DRAWER_PAD_B: f32 = 6.0;

pub(super) fn peripherals_only(key: &str, power: &PowerModule) -> bool {
    key != "power:pc" && power.data.as_ref().is_some_and(|info| info.no_battery())
}

pub(super) fn show_devices(key: &str, prefs: &Prefs) -> bool {
    key != "power:pc" || prefs.card_visible("power:pc", "devices")
}

pub(super) fn expanded_id(key: &str) -> Option<&str> {
    key.strip_prefix("power:").filter(|&id| id != "@all" && id != "pc")
}

/// Scroll the expanded controls into view with the row, without enlarging its click target.
pub(super) fn reveal_rect(row: &PopupHit, following: &[PopupHit]) -> D2D_RECT_F {
    let mut rect = row.rect;
    if let PopupAction::SelectDevice(key) = &row.action {
        if let Some(last) = following.iter().find(|h| {
            matches!(&h.action, PopupAction::RemoveBattery(id) if expanded_id(key) == Some(id.as_str()))
        }) {
            rect.bottom = last.rect.bottom + DRAWER_PAD_B;
        }
    }
    rect
}

pub(super) fn device_count(power: &PowerModule, prefs: &Prefs) -> usize {
    power
        .data
        .as_ref()
        .map_or(0, |info| info.visible_devices(prefs).count())
}

pub(super) fn display_name<'a>(dev: &'a Peripheral, prefs: &'a Prefs) -> &'a str {
    prefs
        .battery_names
        .get(&dev.id)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&dev.name)
}

fn peripheral<'a>(power: &'a PowerModule, id: &str) -> Option<&'a Peripheral> {
    power.data.as_ref()?.devices.iter().find(|d| d.id == id)
}

pub(super) fn name_hint<'a>(
    gfx: &Graphics,
    power: &'a PowerModule,
    prefs: &'a Prefs,
    key: &str,
    hit: &PopupHit,
) -> Option<&'a str> {
    let dev = peripheral(power, key.strip_prefix("power:")?)?;
    let name = display_name(dev, prefs);
    let width = hit.rect.right - hit.rect.left;
    let available = (width - 140.0).max(40.0);
    let measured = measure_ui_text(
        gfx,
        prefs.typeface.as_deref(),
        name,
        12.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        22.0,
    );
    (measured > available).then_some(name)
}

pub(super) fn system_link(power: &PowerModule, key: &str) -> Option<&'static str> {
    if !peripherals_only(key, power) {
        return Some("ms-settings:powersleep");
    }
    let id = expanded_id(key);
    id.is_none_or(|id| peripheral(power, id).is_some_and(|dev| dev.receiver.is_none()))
        .then_some("ms-settings:bluetooth")
}

/// Reading, bar and status colors for device rows.
pub(super) fn level_colors(
    pal: &Palette,
    prefs: &Prefs,
    level: Option<i32>,
    charging: bool,
    cached: bool,
) -> (&'static str, &'static str, &'static str) {
    if cached || level.is_none() {
        (pal.muted, pal.muted, pal.muted)
    } else if charging {
        (pal.ink, pal.success, pal.muted)
    } else if level.is_some_and(|v| v <= prefs.low_battery_threshold) {
        (pal.warning, pal.warning, pal.warning)
    } else {
        (pal.ink, chart_mark(pal.chart_mint, pal), pal.muted)
    }
}

fn peripheral_state(dev: &Peripheral, prefs: &Prefs) -> &'static str {
    if dev.cached {
        "上次记录"
    } else if dev.charging {
        "充电中"
    } else if dev.unavailable {
        "未提供电量"
    } else if dev.level.is_none() {
        "暂未读到电量"
    } else if dev.level.is_some_and(|v| v <= prefs.low_battery_threshold) {
        "低电量"
    } else if dev.connected.is_none() {
        "系统读取"
    } else {
        "已连接"
    }
}

fn drawer_info_height(power: &PowerModule, prefs: &Prefs, dev: &Peripheral, key: &str) -> f32 {
    if !prefs.card_visible(key, "info") {
        return 0.0;
    }
    let info_rows = 1
        + usize::from(display_name(dev, prefs) != dev.name)
        + usize::from(power.sampled_at.is_some());
    info_rows as f32 * DRAWER_ROW_H + 4.0
}

fn drawer_height(info_height: f32) -> f32 {
    DRAWER_PAD_T + info_height + DRAWER_ACTION_H * 2.0 + DRAWER_PAD_B
}

fn effective_page(devices: &[&Peripheral], expanded: Option<&str>, page: usize) -> usize {
    let pages = devices.len().div_ceil(PAGE_SIZE).max(1);
    if let Some(id) = expanded {
        if let Some(pos) = devices.iter().position(|d| d.id == id) {
            return pos / PAGE_SIZE;
        }
    }
    page.min(pages - 1)
}

pub(super) fn footer_layout(
    power: &PowerModule,
    prefs: &Prefs,
    page: usize,
    expanded: Option<&str>,
) -> (f32, usize) {
    let devices = power
        .data
        .as_ref()
        .map(|i| i.ordered_devices(prefs))
        .unwrap_or_default();
    let pages = devices.len().div_ceil(PAGE_SIZE).max(1);
    let controls = pages > 1 || !prefs.removed_batteries.is_empty();
    let active_page = effective_page(&devices, expanded, page);
    (if controls { layout::FOOTER } else { 0.0 }, active_page)
}

pub(super) fn devices_height(
    power: &PowerModule,
    prefs: &Prefs,
    page: usize,
    expanded: Option<&str>,
) -> f32 {
    let Some(info) = power.data.as_ref() else {
        return 72.0;
    };
    let devices = info.ordered_devices(prefs);
    if devices.is_empty() {
        return 64.0;
    }
    let active_page = effective_page(&devices, expanded, page);
    let first = active_page * PAGE_SIZE;
    let rows = &devices[first..(first + PAGE_SIZE).min(devices.len())];
    let warn_h = if info.scan_failed { 22.0 } else { 0.0 };
    let mut h = 4.0 + warn_h;
    for dev in rows {
        h += ROW_HEIGHT;
        if expanded == Some(dev.id.as_str()) {
            let key = format!("power:{}", dev.id);
            h += drawer_height(drawer_info_height(power, prefs, dev, &key));
        }
    }
    h + 4.0
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_devices(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    power: &PowerModule,
    prefs: &Prefs,
    x: f32,
    y: f32,
    cw: f32,
    hits: &mut Vec<PopupHit>,
    page: usize,
    expanded: Option<&str>,
) {
    let Some(info) = power.data.as_ref() else {
        draw_label(
            gfx,
            family,
            "正在读取设备电量…",
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            bounds(x, y, x + cw, 60.0),
            hex_color(pal.muted),
        );
        return;
    };
    let devices = info.ordered_devices(prefs);
    let left = x + 2.0;
    let right = x + cw - 2.0;
    let inner_w = (right - left).max(1.0);
    if devices.is_empty() {
        let message = if info.scan_failed {
            "外设扫描失败，请刷新重试"
        } else {
            "暂无在线外设"
        };
        draw_label(
            gfx,
            family,
            message,
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            bounds(left, y + 6.0, right, 52.0),
            hex_color(pal.muted),
        );
        return;
    }

    let mut top = y + 4.0;
    if info.scan_failed {
        draw_label(
            gfx,
            family,
            "部分外设扫描不完整，请刷新重试",
            11.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            bounds(left, top - 2.0, right, 20.0),
            hex_color(pal.warning),
        );
        top += 22.0;
    }

    let active_page = effective_page(&devices, expanded, page);
    let first = active_page * PAGE_SIZE;
    let rows = &devices[first..(first + PAGE_SIZE).min(devices.len())];
    let pct_col = measure_ui_text(
        gfx,
        family,
        "100%",
        12.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        20.0,
    ) + 4.0;
    let show_bar = inner_w >= 236.0 * gfx.ui_font_scale;
    let bar_w = if show_bar { 56.0 } else { 0.0 };

    for (i, dev) in rows.iter().enumerate() {
        if i > 0 {
            fill_shape(
                gfx,
                &bounds(left, top, right, 1.0),
                0.0,
                hex_with_alpha(pal.line, 0.55),
            );
        }
        let is_expanded = expanded == Some(dev.id.as_str());
        let action = PopupAction::SelectDevice(format!("power:{}", dev.id));
        let row_rect = bounds(left - 2.0, top + 2.0, right + 2.0, ROW_HEIGHT - 4.0);
        let content = popup_action_row(
            gfx,
            pal,
            row_rect,
            if is_expanded {
                Icon::ChevronUp
            } else {
                Icon::ChevronDown
            },
            action,
            hits,
        );

        let (ink, tint, status_ink) = level_colors(pal, prefs, dev.level, dev.charging, dev.cached);
        let mid_y = (content.top + content.bottom) * 0.5;
        let icon_col = if dev.cached || dev.level.is_none() {
            pal.muted
        } else if dev.level.is_some_and(|v| !dev.charging && v <= prefs.low_battery_threshold) {
            pal.warning
        } else {
            pal.ink
        };
        let icon_rect = D2D_RECT_F {
            left: content.left,
            top: mid_y - 10.0,
            right: content.left + 20.0,
            bottom: mid_y + 10.0,
        };
        draw_vector_icon(gfx, device_icon(Some(dev)), 17.5, icon_rect, hex_color(icon_col));

        let pct_right = content.right - 2.0;
        let pct_left = (pct_right - pct_col).max(icon_rect.right + 40.0);
        let pct_txt = dev.level.map_or_else(|| "—".into(), |v| format!("{v}%"));
        draw_label_tabular(
            gfx,
            family,
            &pct_txt,
            12.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            D2D_RECT_F {
                left: pct_left,
                top: content.top,
                right: pct_right,
                bottom: content.bottom,
            },
            hex_color(ink),
        );

        let bar_right = pct_left - 8.0;
        let bar_left = if show_bar && dev.level.is_some() {
            bar_right - bar_w
        } else {
            pct_left
        };
        if let Some(level) = dev.level.filter(|_| show_bar) {
            draw_inline_bar(
                gfx,
                pal,
                D2D_RECT_F {
                    left: bar_left,
                    top: mid_y - 2.5,
                    right: bar_right,
                    bottom: mid_y + 2.5,
                },
                (level.clamp(0, 100) as f32) / 100.0,
                hex_color(tint),
            );
        }

        let text_left = icon_rect.right + 10.0;
        let text_right = (bar_left - 10.0).max(text_left + 32.0);
        draw_label(
            gfx,
            family,
            display_name(dev, prefs),
            12.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F {
                left: text_left,
                top: mid_y - 18.0,
                right: text_right,
                bottom: mid_y + 1.0,
            },
            hex_color(pal.ink),
        );
        let sub = format!("{} · {}", dev.link_badge(), peripheral_state(dev, prefs));
        draw_label(
            gfx,
            family,
            &sub,
            10.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F {
                left: text_left,
                top: mid_y + 1.0,
                right: text_right,
                bottom: mid_y + 18.0,
            },
            hex_color(status_ink),
        );

        top += ROW_HEIGHT;

        if is_expanded {
            top += draw_inline_drawer(gfx, family, pal, power, prefs, dev, left, right, top, hits);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_inline_drawer(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    power: &PowerModule,
    prefs: &Prefs,
    dev: &Peripheral,
    left: f32,
    right: f32,
    y: f32,
    hits: &mut Vec<PopupHit>,
) -> f32 {
    let key = format!("power:{}", dev.id);
    let info_height = drawer_info_height(power, prefs, dev, &key);
    let dh = drawer_height(info_height);
    // Subtle 2px vertical guide rail on the unified surface (no nested grey box)
    let rail = D2D_RECT_F {
        left: left + 12.0,
        top: y + 4.0,
        right: left + 14.0,
        bottom: y + dh - DRAWER_PAD_B - 2.0,
    };
    fill_shape(gfx, &rail, 1.0, hex_with_alpha(pal.line, 0.85));

    let dl = left + 24.0;
    let dw = (right - dl).max(40.0);
    let mut top = y + DRAWER_PAD_T;
    if info_height > 0.0 {
        let mut info_row = |label: &str, val: &str| {
            draw_pair_row(gfx, family, label, val, dl, top, dw, hex_color(pal.muted),
                hex_color(pal.ink), false);
            top += DRAWER_ROW_H;
        };
        if display_name(dev, prefs) != dev.name {
            info_row("设备名称", &dev.name);
        }
        info_row(
            "连接方式",
            match dev.receiver.as_deref() {
                Some("USB") => "USB",
                Some(_) => "2.4 GHz 接收器",
                None => "蓝牙",
            },
        );
        if let Some(time) = power.sampled_at.as_ref() {
            let (label, time) = if dev.cached {
                ("上次记录", power.last_device_reading_at(&dev.id).unwrap_or(time))
            } else {
                ("最近检查", time)
            };
            info_row(label, &time.format("%H:%M:%S").to_string());
        }
        top += 4.0;
    }

    let toggle_rect = bounds(dl - 4.0, top + 2.0, right + 2.0, DRAWER_ACTION_H - 4.0);
    draw_label(
        gfx,
        family,
        "在任务栏显示",
        11.5,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F {
            left: dl,
            top: toggle_rect.top,
            right: right - 42.0,
            bottom: toggle_rect.bottom,
        },
        hex_color(pal.ink),
    );
    crate::ui::settings::draw_toggle(
        gfx,
        pal,
        bounds(
            right - 36.0,
            (toggle_rect.top + toggle_rect.bottom - 20.0) * 0.5,
            right - 2.0,
            20.0,
        ),
        prefs.shown(&key),
    );
    hits.push(PopupHit {
        rect: toggle_rect,
        action: PopupAction::ToggleItem(key),
    });
    top += DRAWER_ACTION_H;

    let remove_rect = bounds(dl - 4.0, top + 2.0, right + 2.0, DRAWER_ACTION_H - 4.0);
    draw_pair_row(
        gfx,
        family,
        "从设备列表移除",
        "移除",
        dl,
        remove_rect.top + (remove_rect.bottom - remove_rect.top - 20.0) * 0.5,
        dw,
        hex_color(pal.muted),
        hex_color(pal.danger),
        false,
    );
    hits.push(PopupHit {
        rect: remove_rect,
        action: PopupAction::RemoveBattery(dev.id.clone()),
    });
    dh
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_footer(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    power: &PowerModule,
    prefs: &Prefs,
    x: f32,
    controls_y: f32,
    cw: f32,
    hits: &mut Vec<PopupHit>,
    page: usize,
) {
    let count = device_count(power, prefs);
    let page_count = count.div_ceil(PAGE_SIZE).max(1);
    let right = x + cw;
    let pager_w = if page_count == 1 {
        0.0
    } else if prefs.removed_batteries.is_empty() {
        cw.min(170.0)
    } else {
        (cw * 0.55).min(170.0)
    };
    if page_count > 1 {
        let prev = bounds(x, controls_y, x + pager_w / 3.0, 30.0);
        let next = bounds(x + 2.0 * pager_w / 3.0, controls_y, x + pager_w, 30.0);
        if page > 0 {
            popup_icon_button(
                gfx,
                pal,
                Icon::ChevronLeft,
                prev,
                PopupAction::Page(page - 1),
                hits,
            );
        } else {
            button::icon(gfx, pal, prev, Icon::ChevronLeft, ButtonStyle::Disabled);
        }
        draw_label_tabular(
            gfx,
            family,
            &format!("{}/{}", page + 1, page_count),
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            bounds(prev.right, controls_y, next.left, 30.0),
            hex_color(pal.muted),
        );
        if page + 1 < page_count {
            popup_icon_button(
                gfx,
                pal,
                Icon::ChevronRight,
                next,
                PopupAction::Page(page + 1),
                hits,
            );
        } else {
            button::icon(gfx, pal, next, Icon::ChevronRight, ButtonStyle::Disabled);
        }
    }
    if !prefs.removed_batteries.is_empty() {
        let rect = bounds(
            (right - 128.0).max(x + pager_w + 4.0),
            controls_y,
            right,
            30.0,
        );
        let count = prefs.removed_batteries.len();
        let mut label = format!("恢复已移除 ({count})");
        if measure_ui_text(gfx, family, &label, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 30.0)
            > rect.right - rect.left - 8.0
        {
            label = format!("恢复 ({count})");
        }
        popup_button(
            gfx,
            family,
            pal,
            &label,
            rect,
            PopupAction::RestoreBatteries,
            false,
            hits,
        );
    }
}

fn bounds(left: f32, top: f32, right: f32, height: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom: top + height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_live_discharging_readings_use_the_configured_warning() {
        let mut prefs = Prefs::default();
        prefs.low_battery_threshold = 25;
        let pal = crate::theme::LIGHT_PALETTE;
        let colors = |level, charging, cached| {
            level_colors(&pal, &prefs, Some(level), charging, cached)
        };
        assert_eq!(
            colors(25, false, false),
            (pal.warning, pal.warning, pal.warning)
        );
        assert_eq!(colors(26, false, false).1, pal.chart_mint);
        assert_eq!(colors(10, true, false).1, pal.success);
        assert_eq!(colors(10, false, true).1, pal.muted);
    }
}
