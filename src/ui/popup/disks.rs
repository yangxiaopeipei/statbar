use super::*;
use crate::monitor::disks::{PhysicalDiskInfo, PERF_MAX_AGE};

const TREND_HEIGHT: f32 = 252.0;
const SELECT_COLUMNS: usize = 4;
const SELECT_ROW: f32 = tabs::ROW_H;
const DISK_ROW: f32 = 99.0;
const VOLUME_ROW: f32 = 72.0;
const CARD_HEADER: f32 = 36.0;
const ROW_BOTTOM: f32 = 4.0;
const EMPTY_HEIGHT: f32 = 66.0;

fn disk_list(monitor: &MonitorModule) -> &[PhysicalDiskInfo] {
    monitor.latest.as_ref().map_or(&[], |s| &s.disks)
}

fn selector_rows(disks: usize) -> usize {
    // With no physical devices available there is only the implicit total view.
    if disks == 0 {
        0
    } else {
        (disks + 1).div_ceil(SELECT_COLUMNS)
    }
}

pub(super) fn height(monitor: &MonitorModule, card: &str) -> f32 {
    match card {
        "trend" => TREND_HEIGHT + selector_rows(disk_list(monitor).len()) as f32 * SELECT_ROW,
        "disks" => row_card_height(disk_list(monitor).len(), DISK_ROW),
        "volumes" => row_card_height(
            monitor.latest.as_ref().map_or(0, |s| s.volumes.len()),
            VOLUME_ROW,
        ),
        _ => 0.0,
    }
}

fn row_card_height(count: usize, row_height: f32) -> f32 {
    if count == 0 {
        EMPTY_HEIGHT
    } else {
        CARD_HEADER + row_height * count as f32 + ROW_BOTTOM
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    monitor: &MonitorModule,
    prefs: &Prefs,
    card: &str,
    x: f32,
    y: f32,
    cw: f32,
    hits: &mut Vec<PopupHit>,
    charts: &mut ChartInput<'_>,
) {
    let height = height(monitor, card);
    if height <= 0.0 {
        return;
    }
    let rect = D2D_RECT_F {
        left: x,
        top: y,
        right: x + cw,
        bottom: y + height,
    };
    draw_card(gfx, pal, rect);
    let content = D2D_RECT_F {
        left: x + CARD_PAD,
        right: x + cw - CARD_PAD,
        ..rect
    };
    match card {
        "trend" => draw_disk_trend(gfx, family, pal, monitor, prefs, content, hits, charts),
        "disks" => draw_physical_disks(gfx, family, pal, monitor, content),
        "volumes" => draw_volumes(gfx, family, pal, monitor, prefs, content, hits),
        _ => {}
    }
}

fn row(rect: D2D_RECT_F, y: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        top: y,
        bottom: y + h,
        ..rect
    }
}

fn rates(snap: &Snapshot, selected: Option<&str>) -> Option<(Instant, Option<f64>, Option<f64>)> {
    match selected {
        None => Some((
            snap.disk_sample_at?,
            snap.disk_read_bps,
            snap.disk_write_bps,
        )),
        Some(id) => {
            let device = snap.disks.iter().find(|disk| disk.id == id)?;
            Some((device.sample_at?, device.read_bps, device.write_bps))
        }
    }
}

fn disk_age(now: Instant, at: Instant) -> String {
    let age = now.saturating_duration_since(at);
    if age.as_secs() >= 1 {
        format!("{:.1} 秒前", age.as_secs_f64())
    } else {
        format!("{} ms 前", age.as_millis())
    }
}

#[cfg(test)]
type DiskSample = (Instant, Option<f64>, Option<f64>);

#[cfg(test)]
fn disk_trend_samples(
    series: impl IntoIterator<Item = DiskSample>,
    now: Instant,
    window: u64,
) -> Vec<DiskSample> {
    let mut points = Vec::new();
    let mut last = None;
    for (at, read, write) in series {
        if now.saturating_duration_since(at).as_secs_f64() > window as f64
            || last.is_some_and(|prev| at <= prev)
            || (read.is_none() && write.is_none())
        {
            continue;
        }
        if let Some(prev) = last.filter(|prev| at.duration_since(*prev) > PERF_MAX_AGE) {
            // Break the line at a real collection gap, not at every asynchronous poll.
            points.push((prev + PERF_MAX_AGE, None, None));
        }
        points.push((at, read, write));
        last = Some(at);
    }
    points
}

#[allow(clippy::too_many_arguments)]
fn draw_disk_trend(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    monitor: &MonitorModule,
    prefs: &Prefs,
    rect: D2D_RECT_F,
    hits: &mut Vec<PopupHit>,
    charts: &mut ChartInput<'_>,
) {
    let disks = disk_list(monitor);
    let selected = monitor
        .active_disk
        .as_deref()
        .and_then(|id| disks.iter().find(|disk| disk.id == id));
    let selected_id = selected.map(|disk| disk.id.as_str());
    let Some(snap) = monitor.latest.as_ref() else {
        empty_row(gfx, family, pal, rect, "等待读写数据");
        return;
    };
    let now = Instant::now();
    let window = prefs.period_seconds("system:DISK");
    let query = monitor.series_for_window(window, prefs.interval.max(1) as u64);
    let timed = build_timed_slots(&query.points, query.now_ms, query.effective_window_secs, query.gap_ms);
    let axis_start = format_axis_start(&query);
    let mut read = Vec::with_capacity(timed.slots.len());
    let mut write = Vec::with_capacity(timed.slots.len());
    let mut read_peaks = Vec::with_capacity(timed.slots.len());
    let mut write_peaks = Vec::with_capacity(timed.slots.len());
    let mut read_labels = Vec::with_capacity(timed.slots.len());
    let mut write_labels = Vec::with_capacity(timed.slots.len());
    let mut peak_read: Option<f64> = None;
    let mut peak_write: Option<f64> = None;
    for slot in &timed.slots {
        if let Some(pt) = slot {
            let (r, w, r_max, w_max) = pt.disk_rates(selected_id);
            read.push(r.unwrap_or(f64::NAN));
            write.push(w.unwrap_or(f64::NAN));
            read_peaks.push(r_max.unwrap_or(f64::NAN));
            write_peaks.push(w_max.unwrap_or(f64::NAN));
            if let Some(v) = r_max.filter(|v| v.is_finite() && *v >= 0.0) {
                peak_read = Some(peak_read.map_or(v, |m| m.max(v)));
            }
            if let Some(v) = w_max.filter(|v| v.is_finite() && *v >= 0.0) {
                peak_write = Some(peak_write.map_or(v, |m| m.max(v)));
            }
            let ts_label = format_sample_time(query.now_ms, pt.ts, query.effective_window_secs);
            let r_peak_note = match (query.is_aggregated, r, r_max) {
                (true, Some(avg), Some(mx)) if mx > avg * 1.2 + 1024.0 => format!(" (峰 {})", format_speed(Some(mx))),
                _ => String::new(),
            };
            let w_peak_note = match (query.is_aggregated, w, w_max) {
                (true, Some(avg), Some(mx)) if mx > avg * 1.2 + 1024.0 => format!(" (峰 {})", format_speed(Some(mx))),
                _ => String::new(),
            };
            read_labels.push(format!("{ts_label} · 读取 {}{r_peak_note}", format_speed(r)));
            write_labels.push(format!("{ts_label} · 写入 {}{w_peak_note}", format_speed(w)));
        } else {
            read.push(f64::NAN);
            write.push(f64::NAN);
            read_peaks.push(f64::NAN);
            write_peaks.push(f64::NAN);
            read_labels.push(String::new());
            write_labels.push(String::new());
        }
    }
    let (age, read_now, write_now) = rates(snap, selected_id)
        .filter(|(at, _, _)| now.saturating_duration_since(*at) <= PERF_MAX_AGE)
        .map_or((None, None, None), |(at, read, write)| {
            (Some(disk_age(now, at)), read, write)
        });
    let scale = peak_read
        .unwrap_or(0.0)
        .max(peak_write.unwrap_or(0.0))
        .max(1024.0);
    let width = rect.right - rect.left;
    let compact = width < 240.0 * gfx.ui_font_scale;
    let subject = selected.map_or_else(
        || "总读写趋势".into(),
        |disk| format!("硬盘 {} 读写趋势", disk.number),
    );
    let scale_label = if compact {
        if age.is_some() { format!("0–{}", format_speed(Some(scale))) } else { "暂无数据".into() }
    } else {
        format!("0–{} · {}", format_speed(Some(scale)), age.as_deref().unwrap_or("暂无数据"))
    };
    draw_card_header(
        gfx,
        family,
        pal,
        if compact { "读写趋势" } else { &subject },
        &scale_label,
        rect.left,
        rect.top + 10.0,
        width,
    );

    if !disks.is_empty() {
        let columns = (disks.len() + 1).min(SELECT_COLUMNS);
        let col_width = width / columns as f32;
        let mut choices = std::iter::once(None).chain(disks.iter().map(Some));
        for i in 0..selector_rows(disks.len()) {
            let top = rect.top + CARD_HEADER + i as f32 * SELECT_ROW;
            let n = columns.min(disks.len() + 1 - i * columns);
            let r = D2D_RECT_F { left: rect.left, top, right: rect.left + col_width * n as f32,
                bottom: top + tabs::HEIGHT };
            let mut group = button::Segments::new(gfx, family, pal, r);
            for (col, disk) in choices.by_ref().take(n).enumerate() {
                let label = match disk {
                    None => "总计".into(),
                    Some(disk) if col_width < 54.0 * gfx.ui_font_scale => format!("盘{}", disk.number),
                    Some(disk) => format!("硬盘 {}", disk.number),
                };
                let selected = selected_id == disk.map(|disk| disk.id.as_str());
                let rect = group.item(r.left + (col + 1) as f32 * col_width, &label, selected);
                hits.push(PopupHit { rect, action: PopupAction::SelectDisk(disk.map(|disk| disk.id.clone())) });
            }
        }
    }
    let base = rect.top + CARD_HEADER + selector_rows(disks.len()) as f32 * SELECT_ROW;
    for (lane, (name, now, peak, marks, peak_line, labels, series_color)) in [
        (
            "读取",
            read_now,
            peak_read,
            &read,
            &read_peaks,
            &read_labels,
            pal.chart_pink,
        ),
        (
            "写入",
            write_now,
            peak_write,
            &write,
            &write_peaks,
            &write_labels,
            pal.chart_blue,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let y = base + lane as f32 * 94.0;
        let color = hex_color(chart_mark(series_color, pal));
        draw_lane_header(
            gfx,
            family,
            pal,
            rect.left,
            y,
            width,
            name,
            now,
            peak,
            color,
        );
        draw_timed_trend_styled(
            gfx,
            family,
            pal,
            row(rect, y + 22.0, 58.0),
            marks,
            None,
            0.0,
            scale,
            color,
            color,
            labels,
            charts,
            TrendStyle {
                times: &timed.times,
                gaps: &timed.gaps,
                peak_upper: query.is_aggregated.then_some(peak_line.as_slice()),
                fill_area: true,
                mid_guide: true,
            },
        );
    }
    draw_time_axis_pair(
        gfx,
        family,
        pal,
        rect.left,
        rect.right,
        base + 94.0 + 82.0,
        &axis_start,
    );
}

fn empty_row(gfx: &Graphics, family: Option<&str>, pal: &Palette, rect: D2D_RECT_F, text: &str) {
    draw_label(
        gfx,
        family,
        text,
        12.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        row(rect, rect.top + 31.0, 28.0),
        hex_color(pal.muted),
    );
}

fn separator(gfx: &Graphics, pal: &Palette, rect: D2D_RECT_F, y: f32) {
    if let Ok(brush) = gfx.brush(hex_color(pal.line)) {
        unsafe {
            gfx.dc_target.DrawLine(
                D2D_POINT_2F { x: rect.left, y },
                D2D_POINT_2F { x: rect.right, y },
                &brush,
                1.0,
                None,
            );
        }
    }
}

fn caption(
    gfx: &Graphics,
    family: Option<&str>,
    rect: D2D_RECT_F,
    color: &'static str,
    text: &str,
) {
    draw_label(
        gfx,
        family,
        text,
        11.5,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        rect,
        hex_color(color),
    );
}

fn draw_physical_disks(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    monitor: &MonitorModule,
    rect: D2D_RECT_F,
) {
    let disks = disk_list(monitor);
    draw_card_header(
        gfx,
        family,
        pal,
        "物理硬盘",
        &format!("{} 块硬盘", disks.len()),
        rect.left,
        rect.top + 10.0,
        rect.right - rect.left,
    );
    if disks.is_empty() {
        empty_row(gfx, family, pal, rect, "等待硬盘数据");
        return;
    }
    for (index, disk) in disks.iter().enumerate() {
        let y = rect.top + CARD_HEADER + index as f32 * DISK_ROW;
        if index != 0 {
            separator(gfx, pal, rect, y - 4.0);
        }
        draw_card_header(
            gfx,
            family,
            pal,
            &format!("硬盘 {}", disk.number),
            disk.kind.label(),
            rect.left,
            y,
            rect.right - rect.left,
        );
        caption(
            gfx,
            family,
            row(rect, y + 20.0, 18.0),
            pal.muted,
            disk.model.as_deref().unwrap_or("未知型号"),
        );
        let split = (rect.left + rect.right) * 0.5;
        let columns = [
            D2D_RECT_F {
                right: split - 4.0,
                ..rect
            },
            D2D_RECT_F {
                left: split + 4.0,
                ..rect
            },
        ];
        let compact = rect.right - rect.left < 244.0 * gfx.ui_font_scale;
        let speed = if compact { format_speed_compact } else { format_speed };
        let active = format_percent_precise(disk.active_percent);
        let iops = disk.iops.map_or_else(|| "—".into(), |v| {
            if compact { format!("{v:.1}") } else { format!("{v:.1} 次") }
        });
        let response = disk.response_ms.map_or_else(
            || "—".into(),
            |v| {
                if v > 0.0 && v < 0.01 {
                    "<0.01 ms".into()
                } else {
                    format!("{v:.2} ms")
                }
            },
        );
        for (i, (label, value, color)) in [
            (if compact { "读" } else { "读取" }, speed(disk.read_bps), pal.chart_pink),
            (if compact { "写" } else { "写入" }, speed(disk.write_bps), pal.chart_blue),
            (if compact { "活动" } else { "活动时间" }, active, pal.ink),
            (if compact { "IOPS" } else { "每秒读写" }, iops, pal.ink),
            ("响应时间", response, pal.ink),
        ]
        .into_iter()
        .enumerate()
        {
            let col = if compact && i == 4 { rect } else { columns[i % 2] };
            draw_pair_row(
                gfx,
                family,
                label,
                &value,
                col.left,
                y + 37.0 + (i / 2) as f32 * 18.0,
                col.right - col.left,
                hex_color(pal.muted),
                hex_color(chart_mark(color, pal)),
                true,
            );
        }
    }
}

fn draw_volumes(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    monitor: &MonitorModule,
    prefs: &Prefs,
    rect: D2D_RECT_F,
    hits: &mut Vec<PopupHit>,
) {
    let volumes = monitor
        .latest
        .as_ref()
        .map_or(&[][..], |s| s.volumes.as_slice());
    let reported = monitor
        .latest
        .as_ref()
        .is_some_and(|s| s.volumes_at.is_some());
    let meta = if volumes.is_empty() {
        String::new()
    } else {
        format!("{} 个分区", volumes.len())
    };
    draw_card_header(
        gfx,
        family,
        pal,
        "磁盘分区",
        &meta,
        rect.left,
        rect.top + 10.0,
        rect.right - rect.left,
    );
    if volumes.is_empty() {
        empty_row(
            gfx,
            family,
            pal,
            rect,
            if reported {
                "无法获取分区信息"
            } else {
                "等待分区数据"
            },
        );
        return;
    }
    let threshold = prefs
        .alerts
        .rule(crate::alerts::AlertKind::DiskFree)
        .threshold;
    let style = prefs.style_for("system:DISK");
    let bar_color = if crate::theme::system_high_contrast() {
        hex_color(pal.ink)
    } else {
        checked_mark(hex_color(style.color(pal.chart_coral)), pal.card, pal.ink)
    };
    for (index, volume) in volumes.iter().enumerate() {
        let y = rect.top + CARD_HEADER + index as f32 * VOLUME_ROW;
        if index != 0 {
            separator(gfx, pal, rect, y - 4.0);
        }
        let button_width = 54.0;
        popup_button(
            gfx,
            family,
            pal,
            &volume.name,
            row(
                D2D_RECT_F {
                    right: rect.left + button_width,
                    ..rect
                },
                y,
                button::HEIGHT,
            ),
            PopupAction::OpenVolume(volume.name.clone()),
            false,
            hits,
        );
        let name_rect = D2D_RECT_F {
            left: rect.left + button_width + 8.0,
            ..rect
        };
        let compact = rect.right - rect.left < 240.0 * gfx.ui_font_scale;
        let low = volume.low_capacity(threshold);
        let mut meta = [
            volume.file_system.as_deref().filter(|s| !s.is_empty()),
            volume.is_system.then_some("系统盘"),
            low.then_some("空间不足"),
        ].into_iter().flatten();
        let meta = if compact {
            meta.next_back().unwrap_or_default().to_owned()
        } else {
            meta.collect::<Vec<_>>().join(" · ")
        };
        draw_card_header(
            gfx,
            family,
            pal,
            volume.label.as_deref().unwrap_or("本地磁盘"),
            &meta,
            name_rect.left,
            y + 5.0,
            name_rect.right - name_rect.left,
        );
        let free_pct = volume.free_percent();
        let mut remaining = format!("剩余 {}", format_percent_precise(free_pct));
        if !compact {
            remaining.push_str(" · ");
            remaining.push_str(&format_bytes(volume.remaining() as f64, false));
        }
        draw_pair_row(
            gfx,
            family,
            &remaining,
            &format!(
                "{} / {}",
                format_bytes(volume.used as f64, false),
                format_bytes(volume.total as f64, false)
            ),
            rect.left,
            y + 30.0,
            rect.right - rect.left,
            hex_color(if low { pal.warning } else { pal.ink }),
            hex_color(pal.muted),
            true,
        );
        let used_fraction = free_pct.map_or(0.0, |pct| 1.0 - pct / 100.0) as f32;
        draw_segmented_bar(
            gfx,
            row(rect, y + 53.0, 6.0),
            hex_color(pal.track),
            &[(
                used_fraction,
                if low {
                    hex_color(pal.warning)
                } else {
                    bar_color
                },
            )],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trend_deduplicates_the_real_collection_time_and_breaks_long_gaps() {
        let now = Instant::now();
        let old = now - std::time::Duration::from_secs(14);
        let new = now - std::time::Duration::from_secs(1);
        let points = disk_trend_samples(
            [
                (old, Some(1.0), None),
                (old, Some(1.0), None),
                (new, None, Some(2.0)),
                (new, None, Some(2.0)),
            ],
            now,
            20,
        );
        assert_eq!(
            points,
            vec![
                (old, Some(1.0), None),
                (old + PERF_MAX_AGE, None, None),
                (new, None, Some(2.0))
            ]
        );
        assert_eq!(disk_age(now, new), "1.0 秒前");
    }

    #[test]
    fn selector_grid_has_a_slot_for_total_and_wraps_without_truncating_disk_list() {
        assert_eq!(selector_rows(0), 0);
        assert_eq!(selector_rows(3), 1);
        assert_eq!(selector_rows(4), 2);
        assert_eq!(selector_rows(11), 3);
    }
}
