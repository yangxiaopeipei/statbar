use super::*;
use crate::monitor::disks::{PhysicalDiskInfo, PERF_MAX_AGE};

const SELECT_COLUMNS: usize = 4;
const SELECT_ROW: f32 = tabs::ROW_H;
const DISK_ROW: f32 = 96.0;
const VOLUME_ROW: f32 = 68.0;
const CARD_HEADER: f32 = 28.0;
const ROW_BOTTOM: f32 = 2.0;
const EMPTY_HEIGHT: f32 = 58.0;

fn disk_list(monitor: &MonitorModule) -> &[PhysicalDiskInfo] {
    monitor.latest.as_ref().map_or(&[], |s| &s.disks)
}

fn selector_rows(disks: usize) -> usize {
    // Only show the switcher when there are 2+ physical disks; on single-disk systems Total == Disk 0.
    if disks <= 1 {
        0
    } else {
        (disks + 1).div_ceil(SELECT_COLUMNS)
    }
}

pub(super) fn height(monitor: &MonitorModule, card: &str) -> f32 {
    match card {
        "trend" => {
            let rows = selector_rows(disk_list(monitor).len());
            RING_TREND_TOP + TREND_HEIGHT + if rows > 0 { rows as f32 * SELECT_ROW + 4.0 } else { 0.0 }
        }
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
    history_menu_open: bool,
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
        left: x + 2.0,
        right: x + cw - 2.0,
        ..rect
    };
    match card {
        "trend" => draw_disk_trend(gfx, family, pal, monitor, prefs, content, history_menu_open, hits, charts),
        "disks" => draw_physical_disks(gfx, family, pal, prefs, monitor, content, hits),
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

#[allow(clippy::too_many_arguments)]
fn draw_disk_trend(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    monitor: &MonitorModule,
    prefs: &Prefs,
    rect: D2D_RECT_F,
    history_menu_open: bool,
    hits: &mut Vec<PopupHit>,
    charts: &mut ChartInput<'_>,
) {
    let disks = disk_list(monitor);
    let selected = (disks.len() > 1)
        .then(|| {
            monitor
                .active_disk
                .as_deref()
                .and_then(|id| disks.iter().find(|disk| disk.id == id))
        })
        .flatten();
    let selected_id = selected.map(|disk| disk.id.as_str());
    let Some(snap) = monitor.latest.as_ref() else {
        empty_row(gfx, family, pal, rect, "等待读写数据");
        return;
    };
    let now = Instant::now();
    let window = prefs.period_seconds("system:DISK");
    let query = monitor.series_for_window(window, prefs.interval.max(1) as u64);
    let axis_start = history_period_spec(query.window_secs).axis_start;
    let bars = throughput_bars(&query, |p| p.disk_peaks(selected_id));
    let peak_read = observed_peak(bars.iter().filter_map(|bar| bar.first));
    let peak_write = observed_peak(bars.iter().filter_map(|bar| bar.second));
    let (age, read_now, write_now) = rates(snap, selected_id)
        .filter(|(at, _, _)| now.saturating_duration_since(*at) <= PERF_MAX_AGE)
        .map_or((None, None, None), |(at, read, write)| {
            (Some(disk_age(now, at)), read, write)
        });
    let width = rect.right - rect.left;
    let compact = width < 252.0 * gfx.ui_font_scale;
    let base = rect.top;

    // Hero Overview: System Drive Capacity Ring + Live Read / Write / Free KPIs
    let primary = snap.primary_volume();
    let threshold = prefs
        .alerts
        .rule(crate::alerts::AlertKind::DiskFree)
        .threshold;
    let style = prefs.style_for("system:DISK");
    let ring_d = if compact { 84.0 } else { 104.0 };
    let (ring_cx, kpi_left) = hero_split(rect.left, rect.right, ring_d);
    let ring_cy = base + RING_OVERVIEW_H * 0.5;
    let (ring_segs, ring_val, ring_sub) = if let Some(vol) = primary {
        let used_pct = vol.used_percent();
        let low = vol.low_capacity(threshold);
        let col = if low {
            hex_color(pal.warning)
        } else {
            checked_mark(hex_color(style.color(pal.chart_coral)), chrome::surface(pal), pal.ink)
        };
        let segs = used_pct.map_or_else(Vec::new, |p| vec![((p / 100.0) as f32, col)]);
        let sub = if vol.is_system {
            format!("{} 系统盘", vol.name)
        } else {
            vol.name.clone()
        };
        (segs, format_percent(used_pct), sub)
    } else {
        (Vec::new(), "—".into(), "系统盘".into())
    };
    draw_hero_ring(
        gfx,
        family,
        pal,
        ring_cx,
        ring_cy,
        ring_d,
        10.5,
        &ring_segs,
        &ring_val,
        &ring_sub,
    );

    let speed_fmt = if compact { format_speed_compact } else { format_speed };
    let read_col = hex_color(chart_mark(pal.chart_pink, pal));
    let write_col = hex_color(chart_mark(pal.chart_blue, pal));
    let (kpi3_val, kpi3_cap) = if let Some(vol) = primary {
        (
            format!(
                "{} / {}",
                format_bytes(vol.remaining() as f64, compact),
                format_bytes(vol.total as f64, compact)
            ),
            format!("{} 剩余", vol.name),
        )
    } else {
        (age.unwrap_or_else(|| "暂无数据".into()), "采样状态".into())
    };
    let kpis = [
        HeroKpi {
            value: speed_fmt(read_now),
            caption: "实时读取",
            accent: read_col,
            value_ink: None,
        },
        HeroKpi {
            value: speed_fmt(write_now),
            caption: "实时写入",
            accent: write_col,
            value_ink: None,
        },
        HeroKpi {
            value: kpi3_val,
            caption: &kpi3_cap,
            accent: hex_color(pal.chart_coral),
            value_ink: None,
        },
    ];
    draw_hero_kpi_stack(
        gfx,
        family,
        pal,
        D2D_RECT_F {
            left: kpi_left,
            top: base + 8.0,
            right: rect.right,
            bottom: base + RING_OVERVIEW_H - 8.0,
        },
        &kpis,
    );

    // Centered Section Header: Read/Write Activity (iStat Mirrored Bidirectional Bars)
    let subject = selected.map_or_else(
        || "读写峰值".into(),
        |disk| format!("盘 {} 峰值", disk.number),
    );
    let mut plot = draw_history_header(gfx, family, pal, prefs, "system:DISK", &subject,
        rect.left, base + RING_TREND_TOP, rect.right, history_menu_open, hits);
    let sel_rows = selector_rows(disks.len());
    if sel_rows > 0 {
        let columns = (disks.len() + 1).min(SELECT_COLUMNS);
        let col_width = width / columns as f32;
        let mut choices = std::iter::once(None).chain(disks.iter().map(Some));
        for i in 0..sel_rows {
            let top = plot.top + i as f32 * SELECT_ROW;
            let n = columns.min(disks.len() + 1 - i * columns);
            let r = D2D_RECT_F {
                left: rect.left,
                top,
                right: rect.left + col_width * n as f32,
                bottom: top + tabs::HEIGHT,
            };
            let mut group = button::Tabs::new(gfx, family, pal, r);
            for (col, disk) in choices.by_ref().take(n).enumerate() {
                let label = match disk {
                    None => "总计".into(),
                    Some(disk) if col_width < 54.0 * gfx.ui_font_scale => format!("盘{}", disk.number),
                    Some(disk) => format!("硬盘 {}", disk.number),
                };
                let is_sel = selected_id == disk.map(|disk| disk.id.as_str());
                let hit_rect = group.item(r.left + (col + 1) as f32 * col_width, &label, is_sel);
                hits.push(PopupHit {
                    rect: hit_rect,
                    action: PopupAction::SelectDisk(disk.map(|disk| disk.id.clone())),
                });
            }
        }
        let offset = sel_rows as f32 * SELECT_ROW + 4.0;
        plot.top += offset;
        plot.bottom += offset;
    }

    draw_mirrored_bar_history(
        gfx,
        family,
        pal,
        plot,
        &bars,
        peak_read.unwrap_or_default(),
        peak_write.unwrap_or_default(),
        read_col,
        write_col,
        |bar| format!("{} · 读 {} · 写 {}", bar.time(&query, "峰值"),
            speed_fmt(bar.first), speed_fmt(bar.second)),
        charts,
    );
    draw_history_axis(gfx, family, pal, plot, axis_start,
        &format!("读{} · 写{}", format_speed_compact(peak_read), format_speed_compact(peak_write)));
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
    prefs: &Prefs,
    monitor: &MonitorModule,
    rect: D2D_RECT_F,
    hits: &mut Vec<PopupHit>,
) {
    let disks = disk_list(monitor);
    draw_section_header(
        gfx,
        family,
        pal,
        prefs,
        "物理硬盘",
        HeaderSlot::Empty,
        HeaderSlot::Empty,
        rect.left,
        rect.top,
        rect.right - rect.left,
        hits,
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
                crate::ui::meter::chart_label_ink(hex_color(color), hex_color(chrome::surface(pal))),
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
    draw_section_header(
        gfx,
        family,
        pal,
        prefs,
        "磁盘分区",
        HeaderSlot::Empty,
        HeaderSlot::Empty,
        rect.left,
        rect.top,
        rect.right - rect.left,
        hits,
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
    let hc = crate::theme::system_high_contrast();
    let bar_color = if hc {
        hex_color(pal.ink)
    } else {
        checked_mark(hex_color(style.color(pal.chart_coral)), chrome::surface(pal), pal.ink)
    };
    let badge_tint = D2D1_COLOR_F { a: 0.14, ..bar_color };
    for (index, volume) in volumes.iter().enumerate() {
        let y = rect.top + CARD_HEADER + index as f32 * VOLUME_ROW;
        if index != 0 {
            separator(gfx, pal, rect, y - 4.0);
        }
        let head_rect = D2D_RECT_F {
            left: rect.left - 2.0,
            top: y,
            right: rect.right + 2.0,
            bottom: y + 26.0,
        };
        let content = popup_action_row(
            gfx,
            pal,
            head_rect,
            Icon::ArrowUpRight,
            PopupAction::OpenVolume(volume.name.clone()),
            hits,
        );
        // Sleek tinted drive-letter pill (C: / D:) without heavy boxed button chrome
        let badge_w = 28.0;
        let badge_h = 18.0;
        let badge_y = (content.top + content.bottom - badge_h) * 0.5;
        let badge = D2D_RECT_F {
            left: content.left,
            top: badge_y,
            right: content.left + badge_w,
            bottom: badge_y + badge_h,
        };
        if !hc {
            if let Ok(bg) = gfx.brush(badge_tint) {
                unsafe {
                    gfx.dc_target.FillRoundedRectangle(&round_rect(badge, 4.5), &bg);
                }
            }
        } else if let Ok(bd) = gfx.brush(hex_color(pal.ink)) {
            unsafe {
                gfx.dc_target.DrawRoundedRectangle(&round_rect(badge, 4.5), &bd, 1.0, None);
            }
        }
        draw_label_tabular(
            gfx,
            family,
            &volume.name,
            11.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            badge,
            if hc { hex_color(pal.ink) } else { bar_color },
        );

        let name_left = badge.right + 8.0;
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
        let meta_w = if meta.is_empty() {
            0.0
        } else {
            (measure_ui_text(gfx, family, &meta, 11.0, DWRITE_FONT_WEIGHT_NORMAL, 20.0) + 6.0)
                .min((content.right - name_left) * 0.5)
        };
        draw_label(
            gfx,
            family,
            volume.label.as_deref().unwrap_or("本地磁盘"),
            12.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F {
                left: name_left,
                top: content.top,
                right: (content.right - meta_w).max(name_left + 20.0),
                bottom: content.bottom,
            },
            hex_color(pal.ink),
        );
        if !meta.is_empty() {
            draw_label(
                gfx,
                family,
                &meta,
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                D2D_RECT_F {
                    left: (content.right - meta_w).max(name_left),
                    top: content.top,
                    right: content.right,
                    bottom: content.bottom,
                },
                hex_color(pal.muted),
            );
        }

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
            y + 28.0,
            rect.right - rect.left,
            hex_color(if low { pal.warning } else { pal.ink }),
            hex_color(pal.muted),
            true,
        );
        let used_fraction = free_pct.map_or(0.0, |pct| 1.0 - pct / 100.0) as f32;
        draw_segmented_bar(
            gfx,
            row(rect, y + 50.0, 6.0),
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
    fn disk_age_switches_units_at_one_second() {
        let now = Instant::now();
        assert_eq!(disk_age(now, now - std::time::Duration::from_millis(999)), "999 ms 前");
        assert_eq!(disk_age(now, now - std::time::Duration::from_secs(1)), "1.0 秒前");
    }

    #[test]
    fn selector_grid_has_a_slot_for_total_and_wraps_without_truncating_disk_list() {
        assert_eq!(selector_rows(0), 0);
        assert_eq!(selector_rows(1), 0);
        assert_eq!(selector_rows(2), 1);
        assert_eq!(selector_rows(3), 1);
        assert_eq!(selector_rows(4), 2);
        assert_eq!(selector_rows(11), 3);
    }
}
