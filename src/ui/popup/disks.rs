use super::*;
use crate::monitor::disks::{PhysicalDiskInfo, PERF_MAX_AGE};

const TREND_HEIGHT: f32 = 218.0;
const SELECT_COLUMNS: usize = 4;
const SELECT_ROW: f32 = 29.0;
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

type DiskSample = (Instant, Option<f64>, Option<f64>);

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
    let series = monitor
        .history
        .iter()
        .chain(std::iter::once(snap))
        .filter_map(|sample| rates(sample, selected_id));
    let points = disk_trend_samples(series, now, window);
    let mut read = Vec::with_capacity(points.len());
    let mut write = Vec::with_capacity(points.len());
    let mut read_labels = Vec::with_capacity(points.len());
    let mut write_labels = Vec::with_capacity(points.len());
    let mut times = Vec::with_capacity(points.len());
    for (at, r, w) in points {
        read.push(r.unwrap_or(f64::NAN));
        write.push(w.unwrap_or(f64::NAN));
        let age = disk_age(now, at);
        times.push(1.0 - now.saturating_duration_since(at).as_secs_f32() / window.max(1) as f32);
        read_labels.push(format!("{age} · 读取 {}", format_speed(r)));
        write_labels.push(format!("{age} · 写入 {}", format_speed(w)));
    }
    let (age, read_now, write_now) = rates(snap, selected_id)
        .filter(|(at, _, _)| now.saturating_duration_since(*at) <= PERF_MAX_AGE)
        .map_or((None, None, None), |(at, read, write)| {
            (Some(disk_age(now, at)), read, write)
        });
    let peak_read = observed_peak(read.iter().copied());
    let peak_write = observed_peak(write.iter().copied());
    let scale = peak_read
        .unwrap_or(0.0)
        .max(peak_write.unwrap_or(0.0))
        .max(1024.0);
    let subject = selected.map_or_else(
        || "总计读写趋势".into(),
        |disk| format!("磁盘 {} 读写趋势", disk.number),
    );
    let width = rect.right - rect.left;
    let scale_label = format!(
        "0–{} · {}",
        format_speed(Some(scale)),
        age.as_deref().unwrap_or("暂无样本")
    );
    draw_card_header(
        gfx,
        family,
        pal,
        &subject,
        &scale_label,
        rect.left,
        rect.top + 10.0,
        width,
    );

    if !disks.is_empty() {
        let gap = 5.0;
        let col_width = (width - gap * (SELECT_COLUMNS - 1) as f32) / SELECT_COLUMNS as f32;
        let choices = std::iter::once(None).chain(disks.iter().map(Some));
        for (index, disk) in choices.enumerate() {
            let left = rect.left + (index % SELECT_COLUMNS) as f32 * (col_width + gap);
            let top = rect.top + CARD_HEADER + (index / SELECT_COLUMNS) as f32 * SELECT_ROW;
            let label = disk.map_or_else(|| "总计".into(), |disk| format!("磁盘 {}", disk.number));
            popup_button(
                gfx,
                family,
                pal,
                &label,
                D2D_RECT_F {
                    left,
                    top,
                    right: left + col_width,
                    bottom: top + 24.0,
                },
                PopupAction::SelectDisk(disk.map(|disk| disk.id.clone())),
                selected_id == disk.map(|disk| disk.id.as_str()),
                hits,
            );
        }
    }
    let base = rect.top + CARD_HEADER + selector_rows(disks.len()) as f32 * SELECT_ROW;
    for (lane, (name, now, peak, marks, labels, series_color)) in [
        (
            "读取",
            read_now,
            peak_read,
            &read,
            &read_labels,
            pal.chart_pink,
        ),
        (
            "写入",
            write_now,
            peak_write,
            &write,
            &write_labels,
            pal.chart_blue,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let y = base + lane as f32 * 84.0;
        let color = hex_color(chart_mark(series_color, pal));
        draw_lane_header(
            gfx,
            family,
            pal,
            rect.left,
            y,
            width,
            name,
            &format_speed(now),
            &format!("峰值 {}", format_speed(peak)),
            color,
        );
        draw_timed_trend(
            gfx,
            family,
            pal,
            row(rect, y + 22.0, 48.0),
            marks,
            None,
            0.0,
            scale,
            color,
            color,
            labels,
            charts,
            &times,
        );
    }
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
        "物理磁盘",
        &format!("{} 个磁盘", disks.len()),
        rect.left,
        rect.top + 10.0,
        rect.right - rect.left,
    );
    if disks.is_empty() {
        empty_row(gfx, family, pal, rect, "等待物理磁盘数据");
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
            &format!("磁盘 {}", disk.number),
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
            disk.model.as_deref().unwrap_or("型号不可用"),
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
        let active = format_percent_precise(disk.active_percent);
        let iops = disk.iops.map_or_else(|| "—".into(), |v| format!("{v:.1}"));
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
            ("读取", format_speed(disk.read_bps), pal.chart_pink),
            ("写入", format_speed(disk.write_bps), pal.chart_blue),
            ("活动时间", active, pal.ink),
            ("IOPS", iops, pal.ink),
            ("平均响应", response, pal.ink),
        ]
        .into_iter()
        .enumerate()
        {
            let col = columns[i % 2];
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
        format!("{} 个卷", volumes.len())
    };
    draw_card_header(
        gfx,
        family,
        pal,
        "本地磁盘",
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
                "本地卷数据不可用"
            } else {
                "等待本地卷数据"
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
        let button_width = 41.0;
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
                24.0,
            ),
            PopupAction::OpenVolume(volume.name.clone()),
            false,
            hits,
        );
        let name_rect = D2D_RECT_F {
            left: rect.left + button_width + 8.0,
            ..rect
        };
        let mut meta = volume.file_system.as_deref().unwrap_or("").to_owned();
        if volume.is_system {
            if !meta.is_empty() {
                meta.push_str(" · ");
            }
            meta.push_str("系统盘");
        }
        let low = volume.low_capacity(threshold);
        if low {
            if !meta.is_empty() {
                meta.push_str(" · ");
            }
            meta.push_str("容量低");
        }
        draw_card_header(
            gfx,
            family,
            pal,
            volume.label.as_deref().unwrap_or("本地卷"),
            &meta,
            name_rect.left,
            y + 2.0,
            name_rect.right - name_rect.left,
        );
        let free_pct = volume.free_percent();
        draw_pair_row(
            gfx,
            family,
            &format!(
                "剩余 {} · {}",
                format_percent_precise(free_pct),
                format_bytes(volume.remaining() as f64, false)
            ),
            &format!(
                "{} / {}",
                format_bytes(volume.used as f64, false),
                format_bytes(volume.total as f64, false)
            ),
            rect.left,
            y + 26.0,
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
