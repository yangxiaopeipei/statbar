use super::*;
use crate::power::{Peripheral, BATTERY_TITLE};
use crate::ui::icons::device_icon;
use crate::ui::meter::fill_shape;

const PAGE_SIZE: usize = 4;
pub(super) const TABS_HEIGHT: f32 = 40.0;
pub(super) const SUMMARY_HEIGHT: f32 = 64.0;
const SECTION_HEIGHT: f32 = 30.0;
const ROW_HEIGHT: f32 = 62.0;

pub(super) fn device_count(power: &PowerModule, prefs: &Prefs) -> usize {
    power.data.as_ref().map_or(0, |info| info.visible_devices(prefs).count())
}

pub(super) fn display_name<'a>(dev: &'a Peripheral, prefs: &'a Prefs) -> &'a str {
    prefs.battery_names.get(&dev.id).filter(|s| !s.trim().is_empty()).unwrap_or(&dev.name)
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
    let (size, available) = if matches!(hit.action, PopupAction::SelectDevice(_)) {
        (12.0, width - 8.0)
    } else if hit.rect.bottom - hit.rect.top <= button::HEIGHT {
        (12.0, (width - 30.0) * 0.28)
    } else {
        let (_, name_width, _) = summary_columns(width - 30.0, dev.level.is_some());
        (13.5, name_width)
    };
    let measured = measure_ui_text(gfx, prefs.typeface.as_deref(), name, size, DWRITE_FONT_WEIGHT_SEMI_BOLD, 22.0);
    (measured > available).then_some(name)
}

fn summary_columns(width: f32, has_level: bool) -> (f32, f32, bool) {
    let icon = if width >= 171.0 { 40.0 } else { 0.0 };
    let text = width - icon;
    let stacked = has_level && text < 126.0;
    let name = if has_level && !stacked { text - 66.0 } else { text };
    (icon, name, stacked)
}

pub(super) fn footer_actions(
    power: &PowerModule,
    id: &str,
    compact: bool,
) -> Vec<(&'static str, PopupAction)> {
    let link = match id {
        "pc" => Some((if compact { "电源" } else { "电源设置" }, "ms-settings:powersleep")),
        _ if id == "@all" || peripheral(power, id).is_some_and(|dev| dev.receiver.is_none()) => {
            Some((if compact { "蓝牙" } else { "蓝牙设置" }, "ms-settings:bluetooth"))
        }
        _ => None,
    };
    let manage = if compact && link.is_some() { "管理" } else { "管理设备" };
    let mut actions = vec![(manage, PopupAction::OpenSettings(DEVICES_KEY.into()))];
    if let Some((text, url)) = link {
        actions.push((text, PopupAction::OpenUrl(url)));
    }
    actions
}

/// Reading, bar and status colors for the overview and compact power card.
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

// Keep the overview and PC visible. With many peripherals, arrows select the
// adjacent group so keyboard focus and the visible tabs follow the same device.
fn tab_window(count: usize, active: usize, cw: f32) -> std::ops::Range<usize> {
    let capacity = ((cw / 53.0) as usize).saturating_sub(2).max(1);
    if count <= capacity {
        return 0..count;
    }
    let group = capacity.saturating_sub(1).max(1);
    let first = active / group * group;
    first..(first + group).min(count)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_tabs(
    gfx: &Graphics,
    pal: &Palette,
    prefs: &Prefs,
    devices: &[&Peripheral],
    active: &str,
    x: f32,
    y: f32,
    cw: f32,
    hits: &mut Vec<PopupHit>,
) {
    let family = prefs.typeface.as_deref();
    let y = y + 4.0;
    let selected = devices.iter().position(|d| d.id == active).unwrap_or(0);
    let range = tab_window(devices.len(), selected, cw);
    let more = range.len() < devices.len();
    let gap = 4.0;
    let arrow_w = 24.0;
    let arrows = if more { 2.0 * (arrow_w + gap) } else { 0.0 };
    let width = (cw - arrows).max(0.0);
    if width < 1.0 { return; }
    let slot = width / (range.len() + 2) as f32;
    let fixed_w = if range.is_empty() { slot } else { slot.min(60.0) };
    let device_w = (width - fixed_w * 2.0) / range.len().max(1) as f32;
    let items = [("@all", "总览"), ("pc", BATTERY_TITLE)]
        .into_iter()
        .chain(devices[range.clone()].iter().map(|d| (d.id.as_str(), display_name(d, prefs))));
    let mut group = button::Segments::new(gfx, family, pal, bounds(x, y, x + width, tabs::HEIGHT));
    let mut right = x;
    for (i, (id, label)) in items.enumerate() {
        right += if i < 2 { fixed_w } else { device_w };
        let rect = group.item(right, label, active == id);
        hits.push(PopupHit { rect, action: PopupAction::SelectDevice(format!("power:{id}")) });
    }
    if more {
        let mut left = x + width + gap;
        for (index, icon) in [
            (range.start.checked_sub(1), Icon::ChevronLeft),
            (Some(range.end), Icon::ChevronRight),
        ] {
            let rect = bounds(left, y, left + arrow_w, 30.0);
            if let Some(dev) = index.and_then(|i| devices.get(i)) {
                popup_icon_button(
                    gfx, pal, icon, rect, PopupAction::SelectDevice(format!("power:{}", dev.id)), hits,
                );
            } else {
                button::icon(gfx, pal, rect, icon, ButtonStyle::Disabled);
            }
            left = rect.right + gap;
        }
    }
}

pub(super) fn footer_layout(power: &PowerModule, prefs: &Prefs, page: usize) -> (f32, usize) {
    let pages = device_count(power, prefs).div_ceil(PAGE_SIZE).max(1);
    let controls = pages > 1 || !prefs.removed_batteries.is_empty();
    (if controls { layout::PAGING_FOOTER } else { layout::FOOTER }, page.min(pages - 1))
}

pub(super) fn devices_height(power: &PowerModule, prefs: &Prefs, page: usize) -> f32 {
    if power.data.is_none() {
        return 72.0;
    }
    let rows = device_count(power, prefs).saturating_sub(page * PAGE_SIZE).min(PAGE_SIZE);
    TABS_HEIGHT
        + SUMMARY_HEIGHT
        + if rows == 0 { 52.0 } else { SECTION_HEIGHT + ROW_HEIGHT * rows as f32 + 4.0 }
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
    draw_tabs(gfx, pal, prefs, &devices, "@all", x, y, cw, hits);
    let right = x + cw;
    let pc = bounds(x, y + TABS_HEIGHT, right, SUMMARY_HEIGHT);
    draw_card(gfx, pal, pc);
    let content = popup_action_row(
        gfx, pal, pc, Icon::ChevronRight, PopupAction::OpenSection("power:pc".into()), hits,
    );
    draw_summary(
        gfx,
        pal,
        prefs,
        content,
        Icon::PowerPc,
        BATTERY_TITLE,
        info.supply_text(),
        info.level(),
        info.charging(),
        false,
    );

    let count = devices.len();
    if count == 0 {
        let message =
            if info.scan_failed { "外设扫描失败，请刷新重试" } else { "暂无在线外设" };
        draw_label(
            gfx,
            family,
            message,
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            bounds(x, pc.bottom, right, 52.0),
            hex_color(pal.muted),
        );
        return;
    }
    let heading = if info.scan_failed {
        format!("外设 · {count}  扫描不完整")
    } else {
        format!("外设 · {count}")
    };
    draw_label(
        gfx,
        family,
        &heading,
        11.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        bounds(x + 6.0, pc.bottom, right - 100.0, SECTION_HEIGHT),
        hex_color(if info.scan_failed { pal.warning } else { pal.muted }),
    );
    draw_label(
        gfx,
        family,
        "任务栏",
        11.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        bounds(right - 96.0, pc.bottom, right - 54.0, SECTION_HEIGHT),
        hex_color(pal.muted),
    );

    let rows_y = pc.bottom + SECTION_HEIGHT;
    let first = page.min((count - 1) / PAGE_SIZE) * PAGE_SIZE;
    let rows = &devices[first..(first + PAGE_SIZE).min(count)];
    draw_card(gfx, pal, bounds(x, rows_y, right, ROW_HEIGHT * rows.len() as f32));
    for (i, dev) in rows.iter().enumerate() {
        let top = rows_y + i as f32 * ROW_HEIGHT;
        if i > 0 {
            fill_shape(gfx, &bounds(x + CARD_PAD, top, right - CARD_PAD, 1.0), 0.0, hex_color(pal.line));
        }
        let key = format!("power:{}", dev.id);
        let content = popup_action_row(
            gfx,
            pal,
            bounds(x + 6.0, top + 5.0, right - 100.0, ROW_HEIGHT - 10.0),
            Icon::ChevronRight,
            PopupAction::OpenSection(key.clone()),
            hits,
        );
        draw_device(gfx, pal, prefs, dev, content, false);
        crate::ui::settings::draw_toggle(
            gfx,
            pal,
            bounds(right - 92.0, top + 21.0, right - 58.0, 20.0),
            prefs.shown(&key),
        );
        hits.push(PopupHit {
            rect: bounds(right - 96.0, top + 16.0, right - 54.0, 30.0),
            action: PopupAction::ToggleItem(key),
        });
        popup_button(
            gfx,
            family,
            pal,
            "移除",
            bounds(right - 50.0, top + 16.0, right - 6.0, 30.0),
            PopupAction::RemoveBattery(dev.id.clone()),
            false,
            hits,
        );
    }
}

fn draw_device(
    gfx: &Graphics,
    pal: &Palette,
    prefs: &Prefs,
    dev: &Peripheral,
    rect: D2D_RECT_F,
    detail: bool,
) {
    let state = if dev.cached {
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
    };
    let status = if detail || rect.right - rect.left < 186.0 {
        state.to_owned()
    } else {
        format!("{} · {state}", dev.link_badge())
    };
    draw_summary(
        gfx,
        pal,
        prefs,
        rect,
        device_icon(Some(dev)),
        display_name(dev, prefs),
        &status,
        dev.level,
        dev.charging,
        dev.cached,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_summary(
    gfx: &Graphics,
    pal: &Palette,
    prefs: &Prefs,
    rect: D2D_RECT_F,
    icon: Icon,
    name: &str,
    status: &str,
    level: Option<i32>,
    charging: bool,
    cached: bool,
) {
    let family = prefs.typeface.as_deref();
    let mid = (rect.top + rect.bottom) * 0.5;
    let right = rect.right;
    let (icon_w, name_width, stacked) = summary_columns(right - rect.left, level.is_some());
    let left = rect.left + icon_w;
    if icon_w > 0.0 {
        let tile = bounds(rect.left, mid - 18.0, rect.left + 36.0, 36.0);
        draw_vector_icon(gfx, icon, 21.0, tile, hex_color(pal.accent));
    }
    let (ink, tint, status_ink) = level_colors(pal, prefs, level, charging, cached);
    let mut text_end = right;
    if let Some(value) = level {
        let width = if stacked { 40.0 } else { 60.0 };
        text_end = right - width - if stacked { 3.0 } else { 6.0 };
        draw_label_tabular(
            gfx,
            family,
            &format!("{value}%"),
            if stacked { 11.5 } else { 16.0 },
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            if stacked { bounds(right - width, mid - 1.0, right, 18.0) }
            else { bounds(right - width, mid - 21.0, right, 26.0) },
            hex_color(ink),
        );
        draw_segmented_bar(
            gfx,
            if stacked { bounds(left, mid + 19.0, right, 3.0) }
            else { bounds(right - width, mid + 10.0, right, 5.0) },
            hex_color(pal.track),
            &[(value as f32 / 100.0, hex_color(tint))],
        );
    }
    draw_label(
        gfx,
        family,
        name,
        13.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        bounds(left, mid - 21.0, left + name_width, 22.0),
        hex_color(pal.ink),
    );
    draw_label(
        gfx,
        family,
        status,
        11.5,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        if stacked { bounds(left, mid - 1.0, text_end, 18.0) }
        else { bounds(left, mid + 2.0, text_end, 19.0) },
        hex_color(status_ink),
    );
}

pub(super) fn info_height(power: &PowerModule, prefs: &Prefs, id: &str) -> f32 {
    let Some(dev) = peripheral(power, id) else {
        return 0.0;
    };
    let rows =
        1 + usize::from(display_name(dev, prefs) != dev.name) + usize::from(power.sampled_at.is_some());
    8.0 + rows as f32 * 24.0
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_detail(
    gfx: &Graphics,
    pal: &Palette,
    power: &PowerModule,
    prefs: &Prefs,
    dev: &Peripheral,
    x: f32,
    y: f32,
    cw: f32,
    info_y: Option<f32>,
) {
    let summary = bounds(x, y, x + cw, SUMMARY_HEIGHT);
    let bottom = info_y.map_or(summary.bottom, |top| top + info_height(power, prefs, &dev.id));
    draw_card(gfx, pal, D2D_RECT_F { bottom, ..summary });
    let content = D2D_RECT_F { left: x + CARD_PAD, right: x + cw - CARD_PAD, ..summary };
    draw_device(gfx, pal, prefs, dev, content, info_y.is_some());
    let Some(mut top) = info_y else { return };
    fill_shape(gfx, &bounds(x + CARD_PAD, summary.bottom, x + cw - CARD_PAD, 1.0), 0.0, hex_color(pal.line));
    let mut row = |name: &str, value: &str| {
        draw_pair_row(
            gfx,
            prefs.typeface.as_deref(),
            name,
            value,
            x + CARD_PAD,
            top,
            cw - CARD_PAD * 2.0,
            hex_color(pal.muted),
            hex_color(pal.ink),
            false,
        );
        top += 24.0;
    };
    if display_name(dev, prefs) != dev.name {
        row("设备名称", &dev.name);
    }
    row(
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
        row(label, &time.format("%H:%M:%S").to_string());
    }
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
            popup_icon_button(gfx, pal, Icon::ChevronLeft, prev, PopupAction::Page(page - 1), hits);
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
            popup_icon_button(gfx, pal, Icon::ChevronRight, next, PopupAction::Page(page + 1), hits);
        } else {
            button::icon(gfx, pal, next, Icon::ChevronRight, ButtonStyle::Disabled);
        }
    }
    if !prefs.removed_batteries.is_empty() {
        let rect = bounds((right - 128.0).max(x + pager_w + 4.0), controls_y, right, 30.0);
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
    D2D_RECT_F { left, top, right, bottom: top + height }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_device_rows_keep_the_name_above_the_level() {
        assert_eq!(summary_columns(84.0, true), (0.0, 84.0, true));
        assert_eq!(summary_columns(84.0, false), (0.0, 84.0, false));
        assert_eq!(summary_columns(202.0, true), (40.0, 96.0, false));
    }

    #[test]
    fn only_live_discharging_readings_use_the_configured_warning() {
        let mut prefs = Prefs::default();
        prefs.low_battery_threshold = 25;
        let pal = crate::theme::LIGHT_PALETTE;
        let colors = |level, charging, cached| level_colors(&pal, &prefs, Some(level), charging, cached);
        assert_eq!(colors(25, false, false), (pal.warning, pal.warning, pal.warning));
        assert_eq!(colors(26, false, false).1, pal.chart_mint);
        assert_eq!(colors(10, true, false).1, pal.success);
        assert_eq!(colors(10, false, true).1, pal.muted);
    }

    #[test]
    fn device_tabs_keep_selection_and_adjacent_groups_reachable() {
        for width in [220.0, 250.0, 338.0] {
            for count in 1..12 {
                let mut range = tab_window(count, 0, width);
                assert_eq!(range.start, 0);
                while range.end < count {
                    let next = tab_window(count, range.end, width);
                    assert!(next.contains(&range.end));
                    assert_eq!(next.start, range.end);
                    assert_eq!(tab_window(count, next.start - 1, width), range);
                    range = next;
                }
                assert_eq!(range.end, count);
            }
        }
        assert_eq!(tab_window(4, 3, 338.0), 0..4);
    }
}
