use super::*;
use crate::power::{Peripheral, PowerInfo};
use crate::ui::icons::{device_icon, draw_vector_icon, Icon};

const PAGE_SIZE: usize = 4;
const SUMMARY_HEIGHT: f32 = 38.0;
const ROW_HEIGHT: f32 = 176.0;
const GAP: f32 = 8.0;
const ROW_STRIDE: f32 = ROW_HEIGHT + GAP;

fn listed_devices<'a>(
    info: &'a PowerInfo,
    prefs: &'a Prefs,
) -> impl Iterator<Item = &'a Peripheral> + 'a {
    info.devices
        .iter()
        .filter(move |d| !prefs.is_battery_removed(&d.id))
}

pub(super) fn footer_layout(power: &PowerModule, prefs: &Prefs, page: usize) -> (f32, usize) {
    let count = power.data.as_ref().map_or(0, |info| listed_devices(info, prefs).count());
    let pages = count.div_ceil(PAGE_SIZE).max(1);
    let controls = pages > 1 || !prefs.removed_batteries.is_empty();
    (if controls { layout::PAGING_FOOTER } else { layout::FOOTER }, page.min(pages - 1))
}

pub(super) fn devices_height(power: &PowerModule, prefs: &Prefs, page: usize, cw: f32) -> f32 {
    let Some(info) = power.data.as_ref() else { return 72.0 };
    page_height(listed_devices(info, prefs).count(), page, columns(cw))
}

fn columns(cw: f32) -> usize { if cw >= 310.0 { 2 } else { 1 } }

fn page_height(count: usize, page: usize, cols: usize) -> f32 {
    let visible = count.saturating_sub(page * PAGE_SIZE).min(PAGE_SIZE);
    SUMMARY_HEIGHT + if visible == 0 { 68.0 } else { visible.div_ceil(cols) as f32 * ROW_STRIDE }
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
        draw_label(gfx, family, "正在读取设备电量…", 13.0, DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER, bounds(x, y, x + cw, 60.0), hex_color(pal.muted));
        return;
    };
    let mut devices: Vec<_> = listed_devices(info, prefs).collect();
    // Keep devices in place across refreshes even when their battery/connection state changes.
    devices.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    let count = devices.len();
    let page_count = count.div_ceil(PAGE_SIZE).max(1);
    let page = page.min(page_count - 1);
    let right = x + cw;
    let summary = if info.scan_failed {
        format!("扫描不完整 · {count} 台外设")
    } else {
        format!("{count} 台外设")
    };
    draw_label(
        gfx,
        family,
        &summary,
        12.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        bounds(x + 2.0, y + 2.0, right - 106.0, 26.0),
        hex_color(if info.scan_failed { pal.warning } else { pal.muted }),
    );
    popup_link_button(
        gfx,
        family,
        pal,
        "电脑电源",
        Icon::ChevronRight,
        bounds(right - 100.0, y, right, 30.0),
        PopupAction::OpenSection("power:pc".into()),
        hits,
    );

    let rows_y = y + SUMMARY_HEIGHT;
    if count == 0 {
        let rect = bounds(x, rows_y, right, 60.0);
        draw_card(gfx, pal, rect);
        let message = if info.scan_failed {
            "外设扫描失败，请刷新重试"
        } else if !prefs.removed_batteries.is_empty() {
            "暂无设备，可恢复已移除的设备"
        } else {
            "未检测到外设（支持蓝牙电量与兼容接收器）"
        };
        draw_label(
            gfx,
            family,
            message,
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            rect,
            hex_color(pal.muted),
        );
    }
    let first = page * PAGE_SIZE;
    let cols = columns(cw).min((count - first).max(1));
    let tile_w = (cw - GAP * (cols - 1) as f32) / cols as f32;
    for (index, dev) in devices
        .into_iter()
        .skip(first)
        .take(PAGE_SIZE)
        .enumerate()
    {
        let left = x + (index % cols) as f32 * (tile_w + GAP);
        let top = rows_y + (index / cols) as f32 * ROW_STRIDE;
        draw_battery_hub_card(
            gfx,
            family,
            pal,
            power,
            prefs,
            dev,
            bounds(left, top, left + tile_w, ROW_HEIGHT),
            hits,
        );
    }

}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_footer(gfx: &Graphics, family: Option<&str>, pal: &Palette, power: &PowerModule,
    prefs: &Prefs, x: f32, controls_y: f32, cw: f32, hits: &mut Vec<PopupHit>, page: usize) {
    let count = power.data.as_ref().map_or(0, |info| listed_devices(info, prefs).count());
    let page_count = count.div_ceil(PAGE_SIZE).max(1);
    let right = x + cw;
    let pager_w = if prefs.removed_batteries.is_empty() { cw.min(170.0) } else { (cw * 0.55).min(170.0) };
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
        }
    }
    if !prefs.removed_batteries.is_empty() {
        popup_button(
            gfx,
            family,
            pal,
            &format!("恢复已移除 ({})", prefs.removed_batteries.len()),
            bounds((right - 128.0).max(x + pager_w + 4.0), controls_y, right, 30.0),
            PopupAction::RestoreBatteries,
            false,
            hits,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_battery_hub_card(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    power: &PowerModule,
    prefs: &Prefs,
    dev: &Peripheral,
    rect: D2D_RECT_F,
    hits: &mut Vec<PopupHit>,
) {
    draw_card(gfx, pal, rect);
    let y = rect.top;
    let cx = (rect.left + rect.right) * 0.5;
    let key = format!("power:{}", dev.id);
    let offline = dev.offline || dev.connected == Some(false);
    let charging = !offline && !dev.cached && dev.charging;
    let level = dev.level.filter(|_| !offline || dev.cached);
    let low = !charging
        && !offline
        && !dev.cached
        && level.is_some_and(|v| v <= prefs.low_battery_threshold.clamp(10, 30));
    let state = match (offline, dev.cached, charging, low, level) {
        (_, true, ..) => power.last_device_reading_at(&dev.id)
            .map(|at| format!("上次读数 {}", at.format("%H:%M")))
            .unwrap_or_else(|| "上次读数".into()),
        (true, false, ..) if dev.offline => "休眠或离线".into(),
        (true, false, ..) => "离线".into(),
        (_, _, true, _, _) => "充电中".into(),
        (_, _, _, true, _) => "低电量".into(),
        (_, _, _, _, None) => "未上报电量".into(),
        _ if dev.receiver.is_none() && dev.connected.is_none() => "系统上报".into(),
        _ => dev.link_badge().into(),
    };
    hits.push(PopupHit {
        rect: D2D_RECT_F { bottom: y + 132.0, ..rect },
        action: PopupAction::OpenSection(key.clone()),
    });
    draw_vector_icon(
        gfx,
        Icon::ChevronRight,
        11.0,
        bounds(rect.right - 22.0, y + 8.0, rect.right - 8.0, 16.0),
        hex_color(pal.muted),
    );
    let tint = draw_device_ring(gfx, pal, prefs, Some(dev), cx, y + 39.0);
    let center = |top, height| bounds(rect.left + 8.0, y + top, rect.right - 8.0, height);
    let percent = level.map_or_else(|| "—".into(), |v| format!("{v}%"));
    draw_label_tabular(gfx, family, &percent, 18.0, DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_CENTER, center(70.0, 24.0), hex_color(if dev.cached || level.is_none() { pal.muted } else { pal.ink }));
    let name = prefs.battery_names.get(&dev.id).filter(|s| !s.trim().is_empty()).unwrap_or(&dev.name);
    draw_label(gfx, family, name, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_CENTER, center(94.0, 19.0), hex_color(pal.ink));
    draw_label(gfx, family, &state, 11.5, DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_CENTER, center(113.0, 18.0), hex_color(if low { tint } else { pal.muted }));
    let shown = prefs.shown(&key);
    let toggle = match (dev.connected, shown) {
        (Some(false), true) => "重连 · 开",
        (Some(false), false) => "重连 · 关",
        (_, true) => "任务栏 · 开",
        (_, false) => "任务栏 · 关",
    };
    popup_button(gfx, family, pal, toggle,
        bounds(rect.left + 8.0, y + 138.0, rect.right - 58.0, 30.0), PopupAction::ToggleItem(key), shown, hits);
    popup_button(gfx, family, pal, "移除", bounds(rect.right - 52.0, y + 138.0, rect.right - 8.0, 30.0),
        PopupAction::RemoveBattery(dev.id.clone()), false, hits);
}

pub(super) fn draw_device_ring(gfx: &Graphics, pal: &Palette, prefs: &Prefs, device: Option<&Peripheral>, cx: f32, cy: f32) -> &'static str {
    let level = device.and_then(|d| d.level.filter(|_| d.cached || (!d.offline && d.connected != Some(false))));
    let tint = if level.is_none() || device.is_some_and(|d| d.cached) {
        pal.muted
    } else if device.is_some_and(|d| d.charging) {
        pal.success
    } else if level.is_some_and(|v| v <= prefs.low_battery_threshold) {
        pal.warning
    } else { chart_mark(pal.chart_mint, pal) };
    let ring = MeterStyle { shape: MeterKind::Ring as i32, weight: 2, ..Default::default() };
    let light = crate::theme::is_light(prefs.theme_mode);
    draw_meter(gfx, &ring, tint, level.map(f64::from), cx - 29.0, cy - 29.0, 58.0, 58.0, light, false);
    draw_vector_icon(
        gfx,
        device_icon(device),
        22.0,
        bounds(cx - 18.0, cy - 18.0, cx + 18.0, 36.0),
        hex_color(if level.is_some() { pal.ink } else { pal.muted }),
    );
    tint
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
    fn all_devices_are_reachable_with_narrow_and_wide_columns() {
        assert!(page_height(0, 0, 2) < page_height(1, 0, 2));
        assert_eq!(page_height(5, 1, 2), page_height(1, 0, 2));
        assert_eq!(page_height(5, 0, 2), SUMMARY_HEIGHT + 2.0 * ROW_STRIDE);
        assert_eq!(page_height(5, 0, 1), SUMMARY_HEIGHT + 4.0 * ROW_STRIDE);
    }
}
