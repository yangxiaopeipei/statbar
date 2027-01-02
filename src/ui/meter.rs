use std::f32::consts::TAU;

use crate::config::{MeterKind, MeterStyle, Prefs, PALETTE_COLORS};
use crate::theme::rgb_contrast as contrast;
use crate::theme::{
    hex_color, hex_with_alpha, scheme, strip_ink, system_contrast_colors, Scheme, CORAL,
    DARK_PALETTE, DEFAULT_SCHEME, GOLD, PRISM, WHITE,
};
use crate::ui::Graphics;
use crate::weather::describe_code;
use crate::weather::icon::draw_strip_weather_icon;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
    D2D1_ELLIPSE, D2D1_ROUNDED_RECT, D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS,
};

const GAP: f32 = 4.0;
const HORIZ_GAP: f32 = 2.0;
const TEXT_PAD: f32 = 1.0;
const NET_PAD: f32 = 3.0;
const MIN_MARK: f32 = 6.0;

#[derive(Debug, Clone)]
pub enum CellContent {
    Gauge {
        label: String,
        reading: String,
        percent: Option<f64>,
        accent: &'static str,
    },
    Network {
        up: String,
        down: String,
    },
    Weather {
        city: String,
        temp: Option<f64>,
        weather_code: Option<i32>,
        is_day: i32,
        stale: bool,
    },
}

#[derive(Debug, Clone)]
pub struct StripItem {
    pub key: String,
    pub title: String,
    pub hint: String,
    pub content: CellContent,
}

fn strip_font(prefs: &Prefs, style: &MeterStyle, double_row: bool) -> f32 {
    let max = if double_row || prefs.uniform_strip_font {
        14
    } else {
        20
    };
    prefs.strip_size(style).clamp(8, max) as f32
}

fn compact_gauge_font(style: &MeterStyle) -> bool {
    style.text_mode == 0 && style.kind() != MeterKind::Horizontal
}

fn format_aligned(
    gfx: &Graphics,
    prefs: &Prefs,
    font: f32,
    align: DWRITE_TEXT_ALIGNMENT,
) -> windows::core::Result<IDWriteTextFormat> {
    let family = prefs.typeface.as_deref();
    let weight = gfx.resolve_strip_weight(family, prefs.strip_weight);
    gfx.text_format(
        family,
        font,
        weight,
        align,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    )
}

fn format(gfx: &Graphics, prefs: &Prefs, font: f32) -> windows::core::Result<IDWriteTextFormat> {
    format_aligned(gfx, prefs, font, DWRITE_TEXT_ALIGNMENT_CENTER)
}

fn row_height(
    gfx: &Graphics,
    fmt: &IDWriteTextFormat,
    font: f32,
    label: &str,
    reading: &str,
) -> f32 {
    [label, reading]
        .into_iter()
        .filter(|s| !s.is_empty())
        .fold(font + 4.0, |height, text| {
            let wide: Vec<u16> = text.encode_utf16().collect();
            let mut metrics = DWRITE_TEXT_METRICS::default();
            if let Ok(layout) = unsafe { gfx.dwrite.CreateTextLayout(&wide, fmt, 2000.0, 200.0) } {
                if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
                    return height.max(metrics.height.ceil() + 4.0);
                }
            }
            height
        })
}

// Reserve stable numeric room using the selected font, as well as the current reading's actual width.
fn reading_width(gfx: &Graphics, fmt: &IDWriteTextFormat, reading: &str, template: &str) -> f32 {
    let normalized: String = reading
        .chars()
        .map(|ch| if ch.is_ascii_digit() { '8' } else { ch })
        .collect();
    [reading, normalized.as_str(), template]
        .into_iter()
        .map(|s| gfx.measure_text_width(s, fmt))
        .fold(0.0, f32::max)
        + 2.0
}

impl StripItem {
    /// Measures the preferred visual width (excluding `Prefs::gap_after`), shared by real strip and preview.
    pub fn measured_cell_width(&self, gfx: &Graphics, prefs: &Prefs, bar_h: f32) -> f32 {
        let style = prefs.style_for(&self.key);
        match &self.content {
            CellContent::Gauge { label, reading, .. } => {
                let font = strip_font(prefs, &style, compact_gauge_font(&style));
                let Ok(fmt) = format(gfx, prefs, font) else {
                    return gauge_cell_width(&style, label, prefs);
                };
                let (gw, gh) = fit_meter(&style, prefs, f32::INFINITY, (bar_h - 2.0).max(0.0));
                let label_w = gfx.measure_text_width(label, &fmt).min(96.0);
                let read_w = reading_width(
                    gfx,
                    &fmt,
                    reading,
                    if Prefs::is_token_count(&self.key) {
                        "888.8K"
                    } else {
                        "100%"
                    },
                );
                let kind = style.kind();
                let row = row_height(gfx, &fmt, font, label, reading);
                let both = style.text_mode == 0;
                let words = if both || (style.text_mode == 3 && kind != MeterKind::Text) {
                    label_w.max(read_w)
                } else {
                    read_w
                };
                let inline_both = if label.is_empty() {
                    read_w
                } else {
                    label_w + GAP + read_w
                };
                let width = match kind {
                    MeterKind::Text => words,
                    _ if style.text_mode == 2 => gw.max(read_w),
                    MeterKind::Horizontal if horizontal_stacked(gh, row, bar_h) => {
                        gw.max(if both { inline_both } else { words })
                    }
                    _ => gw + GAP + words,
                };
                width + TEXT_PAD * 2.0
            }
            CellContent::Network { up, down } => {
                let font = strip_font(prefs, &style, prefs.network_mode == 0);
                let Ok(fmt) = format(gfx, prefs, font) else {
                    return font * 7.0;
                };
                let value_w = match prefs.network_mode {
                    1 => reading_width(gfx, &fmt, down, "888KB/s"),
                    2 => reading_width(gfx, &fmt, up, "888KB/s"),
                    _ => reading_width(gfx, &fmt, up, "888KB/s").max(reading_width(
                        gfx,
                        &fmt,
                        down,
                        "888KB/s",
                    )),
                };
                let arrow_w = if prefs.hide_network_arrows {
                    0.0
                } else {
                    let (col_w, _, gap) = network_arrow_metrics(font);
                    col_w + gap
                };
                value_w + arrow_w + NET_PAD * 2.0
            }
            CellContent::Weather {
                city,
                weather_code,
                temp,
                stale,
                ..
            } => {
                let font = strip_font(prefs, &style, !prefs.temperature_only);
                let Ok(fmt) = format(gfx, prefs, font) else {
                    return font * 6.0;
                };
                let value = temperature(*temp, *stale);
                let mut width = reading_width(gfx, &fmt, &value, "−88°");
                let label = weather_label(prefs, city, *weather_code);
                if !prefs.temperature_only {
                    let label_w = gfx.measure_text_width(label, &fmt).min(96.0);
                    width = width.max(label_w);
                }
                width
                    + weather_icon_size(prefs, *weather_code, bar_h)
                        .map_or(0.0, |s| s + prefs.weather_gap() as f32)
                    + TEXT_PAD * 2.0
            }
        }
    }
}

/// Width estimate for previews that do not have a current reading or measured font yet.
pub fn gauge_cell_width(style: &MeterStyle, label: &str, prefs: &Prefs) -> f32 {
    let font = strip_font(prefs, style, compact_gauge_font(style));
    let (gw, gh) = gauge_dims(style, prefs);
    let cap = (label.chars().count() as f32 * font).min(96.0);
    let value = 3.4 * font;
    let words = if style.text_mode == 1 {
        value
    } else {
        cap.max(value)
    };
    let inline_both = if label.is_empty() {
        value
    } else {
        cap + GAP + value
    };
    let width = match style.kind() {
        MeterKind::Text => words,
        _ if style.text_mode == 2 => gw.max(value),
        MeterKind::Horizontal if horizontal_stacked(gh, font * 1.3 + 4.0, 36.0) => {
            gw.max(if style.text_mode == 0 {
                inline_both
            } else {
                words
            })
        }
        _ => gw + GAP + words,
    };
    width.ceil() + TEXT_PAD * 2.0
}

pub fn gauge_dims(style: &MeterStyle, prefs: &Prefs) -> (f32, f32) {
    match style.kind() {
        MeterKind::Column | MeterKind::Horizontal => (
            style.bar_width(&prefs.gauges) as f32,
            style.bar_height(&prefs.gauges) as f32,
        ),
        _ => {
            let s = style.circle_size(&prefs.gauges) as f32;
            (s, s)
        }
    }
}

fn fit_meter(style: &MeterStyle, prefs: &Prefs, room_w: f32, room_h: f32) -> (f32, f32) {
    let (gw, gh) = gauge_dims(style, prefs);
    let w = gw.min(room_w.max(0.0));
    let h = gh.min(room_h.max(0.0));
    match style.kind() {
        MeterKind::Ring | MeterKind::Pie => (w.min(h), w.min(h)),
        _ => (w, h),
    }
}

fn horizontal_stacked(gh: f32, row: f32, height: f32) -> bool {
    gh + HORIZ_GAP + row <= height
}

#[derive(Clone, Copy)]
pub(super) struct StripColors {
    pub bg: D2D1_COLOR_F,
    pub ink: D2D1_COLOR_F,
    pub muted: D2D1_COLOR_F,
    scheme: &'static Scheme,
    highlight: Option<D2D1_COLOR_F>,
    ring_track: D2D1_COLOR_F,
    tint_text: bool,
}

impl StripColors {
    fn surface(self) -> D2D1_COLOR_F {
        self.highlight.map_or(self.bg, |t| blend(self.bg, t, t.a))
    }

    fn label_ink(self, accent: D2D1_COLOR_F) -> D2D1_COLOR_F {
        // A custom swatch suitable for a mark may be too faint for small text.
        chart_label_ink(accent, self.surface())
    }
}

pub(super) fn strip_colors(id: i32, light: bool, hovered: bool, active: bool) -> StripColors {
    let scheme = scheme(id);
    if let Some(system) = system_contrast_colors() {
        let (bg, fg) = if hovered || active {
            (system.selected, system.selected_ink)
        } else {
            (system.canvas, system.ink)
        };
        return StripColors {
            scheme,
            highlight: None,
            ring_track: hex_color(bg),
            tint_text: false,
            bg: hex_color(bg),
            ink: hex_color(fg),
            muted: hex_color(fg),
        };
    }
    let pal = scheme.palette(light);
    let highlight = (hovered || active).then(|| {
        let alpha = match (light, active) {
            (true, false) => 0.045,
            (false, true) => 0.14,
            _ => 0.08,
        };
        hex_with_alpha(pal.ink, alpha)
    });
    // The selection tint already darkens a light taskbar. Keep the ring track pale.
    let ring_alpha = match (light, active) {
        (true, true) => 0.11,
        (true, false) => 0.15,
        (false, _) => 0.23,
    };
    let tint_text = scheme.id == PRISM;
    let (ink, muted) = match (tint_text, light) {
        (true, false) => ("#FFFFFF", "#C0D1EA"),
        (true, true) => ("#020408", "#364962"),
        _ => (pal.ink, pal.muted),
    };
    StripColors {
        scheme,
        highlight,
        ring_track: hex_with_alpha(pal.ink, ring_alpha),
        tint_text,
        bg: hex_color(pal.preview_bg),
        ink: hex_color(ink),
        muted: hex_color(muted),
    }
}

pub(super) fn cell_rect(x: f32, y: f32, w: f32, h: f32) -> Option<D2D_RECT_F> {
    let right = x + w;
    let bottom = y + h;
    ([x, y, right, bottom].into_iter().all(f32::is_finite) && right > x && bottom > y).then_some(
        D2D_RECT_F {
            left: x,
            top: y,
            right,
            bottom,
        },
    )
}

pub(super) fn fill_shape(gfx: &Graphics, rect: &D2D_RECT_F, radius: f32, color: D2D1_COLOR_F) {
    if let Ok(brush) = gfx.brush(color) {
        unsafe {
            if radius <= 0.0 {
                gfx.dc_target.FillRectangle(rect, &brush);
            } else {
                let r = radius.min((rect.right - rect.left).min(rect.bottom - rect.top) * 0.5);
                gfx.dc_target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: *rect,
                        radiusX: r,
                        radiusY: r,
                    },
                    &brush,
                );
            }
        }
    }
}

pub(super) fn paint_strip_cell(gfx: &Graphics, rect: &D2D_RECT_F, colors: StripColors) {
    fill_shape(gfx, rect, 5.0, colors.bg);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_strip_item(
    gfx: &Graphics,
    item: &StripItem,
    prefs: &Prefs,
    x: f32,
    y_off: f32,
    cell_w: f32,
    bar_h: f32,
    light_surface: bool,
    hovered: bool,
    active: bool,
    animate_secs: f32,
) {
    let Some(clip) = cell_rect(x, y_off, cell_w, bar_h) else {
        return;
    };
    let colors = strip_colors(prefs.color_scheme, light_surface, hovered, active);
    let system = system_contrast_colors().is_some();
    if system {
        paint_strip_cell(gfx, &clip, colors);
    } else if let Some(tint) = colors.highlight {
        let pad = ((bar_h - 30.0) * 0.5).max(2.0);
        if let Some(rect) = cell_rect(x - 1.0, y_off + pad, cell_w + 2.0, bar_h - 2.0 * pad) {
            fill_shape(gfx, &rect, 5.0, tint);
        }
    }
    with_clip(gfx, &clip, || match &item.content {
        CellContent::Gauge {
            label,
            reading,
            percent,
            accent,
        } => draw_gauge(
            gfx,
            &item.key,
            &prefs.style_for(&item.key),
            label,
            reading,
            *percent,
            accent,
            prefs,
            x,
            y_off,
            cell_w,
            bar_h,
            light_surface,
            colors,
        ),
        CellContent::Network { up, down } => draw_network_cell(
            gfx,
            &item.key,
            up,
            down,
            prefs,
            x,
            y_off,
            cell_w,
            bar_h,
            light_surface,
            colors,
        ),
        CellContent::Weather {
            city,
            temp,
            weather_code,
            is_day,
            stale,
        } => draw_weather_cell(
            gfx,
            &item.key,
            city,
            *temp,
            *weather_code,
            *is_day,
            *stale,
            prefs,
            x,
            y_off,
            cell_w,
            bar_h,
            light_surface,
            colors,
            animate_secs,
        ),
    });
}

fn with_clip(gfx: &Graphics, clip: &D2D_RECT_F, draw: impl FnOnce()) {
    unsafe {
        gfx.dc_target
            .PushAxisAlignedClip(clip, D2D1_ANTIALIAS_MODE_ALIASED)
    };
    draw();
    unsafe { gfx.dc_target.PopAxisAlignedClip() };
}

#[allow(clippy::too_many_arguments)]
pub fn draw_band_cell_with_style(
    gfx: &Graphics,
    key: &str,
    style: &MeterStyle,
    label: &str,
    reading: &str,
    percent: Option<f64>,
    accent: &'static str,
    prefs: &Prefs,
    x: f32,
    y_off: f32,
    cell_w: f32,
    bar_h: f32,
    light_surface: bool,
) {
    let Some(clip) = cell_rect(x, y_off, cell_w, bar_h) else {
        return;
    };
    let colors = strip_colors(prefs.color_scheme, light_surface, false, false);
    paint_strip_cell(gfx, &clip, colors);
    with_clip(gfx, &clip, || {
        draw_gauge(
            gfx,
            key,
            style,
            label,
            reading,
            percent,
            accent,
            prefs,
            x,
            y_off,
            cell_w,
            bar_h,
            light_surface,
            colors,
        )
    });
}

fn light_gauge_track(style: &MeterStyle, prefs: &Prefs, light: bool) -> bool {
    // A dark bar or pie needs a bright fill even when its label sits on a light taskbar.
    light && (style.kind() == MeterKind::Ring || !prefs.dark_gauge_track)
}

fn gauge_accent(
    style: &MeterStyle,
    base: &'static str,
    key: &str,
    percent: Option<f64>,
    prefs: &Prefs,
    light: bool,
) -> &'static str {
    if let Some(color) = style.explicit_color() {
        return strip_ink(color, light);
    }
    let scheme = scheme(prefs.color_scheme);
    let pal = scheme.palette(light);
    // Power sources reuse the GPU and disk keys for low and critical battery levels.
    if key.starts_with("power:") {
        match base {
            CORAL => return pal.danger,
            GOLD => return pal.warning,
            _ => {}
        }
    } else if key.starts_with("ai:") {
        if let Some(value) = percent {
            let remaining = if prefs.show_used_quota { 100.0 - value } else { value };
            return if remaining < 80.0 {
                pal.quota_color(remaining)
            } else {
                scheme.strip_accent(crate::theme::MINT, light)
            };
        }
    }
    scheme.strip_accent(base, light)
}

#[allow(clippy::too_many_arguments)]
fn draw_gauge(
    gfx: &Graphics,
    key: &str,
    style: &MeterStyle,
    label: &str,
    reading: &str,
    percent: Option<f64>,
    accent: &'static str,
    prefs: &Prefs,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    light: bool,
    colors: StripColors,
) {
    let kind = style.kind();
    let graph_only = kind != MeterKind::Text && style.text_mode == 2;
    let label_only = kind != MeterKind::Text && style.text_mode == 3;
    let missing = meter_fraction(percent).is_none();
    let display = if missing && kind != MeterKind::Text {
        "—"
    } else {
        reading
    };
    let font = strip_font(prefs, style, compact_gauge_font(style));
    let Ok(fmt) = format(gfx, prefs, font) else {
        return;
    };
    let row = row_height(gfx, &fmt, font, label, display);
    let read_w = reading_width(gfx, &fmt, display, "");
    let text_w = (w - 2.0 * TEXT_PAD).max(0.0);
    let tx = x + TEXT_PAD;
    let read_color = if kind == MeterKind::Text && system_contrast_colors().is_none() {
        style.explicit_color().map_or(colors.ink, |color| hex_color(strip_ink(color, light)))
    } else {
        colors.ink
    };
    let accent_for = |light| gauge_accent(style, accent, key, percent, prefs, light);
    let caption_color = if kind == MeterKind::Text && style.explicit_color().is_some() {
        read_color
    } else if colors.tint_text {
        colors.label_ink(hex_color(accent_for(light)))
    } else {
        colors.muted
    };
    let draw_value = |xx, yy, ww, hh| {
        draw_reading(
            gfx, prefs, &fmt, display, read_w, read_color, xx, yy, ww, hh, row,
        );
    };
    let draw_graph = |gx, gy, gw, gh| {
        draw_meter_on(
            gfx,
            style,
            accent_for(light_gauge_track(style, prefs, light)),
            percent,
            gx,
            gy,
            gw,
            gh,
            prefs.dark_gauge_track,
            Some(light),
            colors,
        );
    };
    if style.text_mode == 0 && text_w >= read_w {
        if kind == MeterKind::Horizontal {
            let (gw, gh) = fit_meter(style, prefs, text_w, h - 2.0);
            if horizontal_stacked(gh, row, h) && gw.min(gh) >= MIN_MARK {
                let top = y + (h - row - HORIZ_GAP - gh) * 0.5;
                let label_w = gfx.measure_text_width(label, &fmt).min(96.0);
                let pair_w = if label.is_empty() {
                    read_w
                } else {
                    label_w + GAP + read_w
                };
                let row_w = gw.max(pair_w).min(text_w);
                let row_x = tx + (text_w - row_w) * 0.5;
                let label_avail = row_w - read_w - GAP;
                if !label.is_empty() && label_avail >= font {
                    if let Ok(lead_fmt) =
                        format_aligned(gfx, prefs, font, DWRITE_TEXT_ALIGNMENT_LEADING)
                    {
                        draw_caption(
                            gfx,
                            &lead_fmt,
                            label,
                            caption_color,
                            row_x,
                            top,
                            label_avail,
                            row,
                        );
                    }
                    if let Ok(trail_fmt) =
                        format_aligned(gfx, prefs, font, DWRITE_TEXT_ALIGNMENT_TRAILING)
                    {
                        draw_reading(
                            gfx,
                            prefs,
                            &trail_fmt,
                            display,
                            read_w,
                            read_color,
                            row_x + row_w - read_w,
                            top,
                            read_w,
                            row,
                            row,
                        );
                    }
                } else {
                    draw_value(tx, top, text_w, row);
                }
                draw_graph(x + (w - gw) * 0.5, top + row + HORIZ_GAP, gw, gh);
                return;
            }
        }
        let mut left = tx;
        if kind != MeterKind::Text {
            let (gw, gh) = fit_meter(style, prefs, text_w - GAP - read_w, h - 2.0);
            if gw.min(gh) >= MIN_MARK {
                draw_graph(tx, y + (h - gh) * 0.5, gw, gh);
                left += gw + GAP;
            }
        }
        draw_pair(
            gfx,
            prefs,
            font,
            label,
            display,
            caption_color,
            read_color,
            left,
            y,
            tx + text_w - left,
            h,
        );
        return;
    }
    if kind == MeterKind::Text {
        draw_value(tx, y, text_w, h);
        return;
    }
    if graph_only {
        let (gw, gh) = fit_meter(style, prefs, text_w, h - 2.0);
        if missing || gw.min(gh) < MIN_MARK {
            draw_value(tx, y, text_w, h);
        } else {
            draw_graph(x + (w - gw) * 0.5, y + (h - gh) * 0.5, gw, gh);
        }
        return;
    }
    if h < row || text_w < read_w {
        draw_value(tx, y, text_w, h);
        return;
    }
    if kind == MeterKind::Horizontal {
        let (gw, gh) = fit_meter(style, prefs, text_w, h - 2.0);
        if horizontal_stacked(gh, row, h) && gw.min(gh) >= MIN_MARK {
            let top = y + (h - row - HORIZ_GAP - gh) * 0.5;
            if label_only && !missing && gfx.measure_text_width(label, &fmt) <= text_w {
                draw_caption(gfx, &fmt, label, caption_color, tx, top, text_w, row);
            } else {
                draw_value(tx, top, text_w, row);
            }
            draw_graph(x + (w - gw) * 0.5, top + row + HORIZ_GAP, gw, gh);
            return;
        }
    }
    let (gw, gh) = fit_meter(style, prefs, text_w - GAP - read_w, h - 2.0);
    if gw.min(gh) < MIN_MARK {
        draw_value(tx, y, text_w, h);
        return;
    }
    let words = text_w - gw - GAP;
    let text_left = if kind == MeterKind::Horizontal || label_only {
        tx
    } else {
        tx + gw + GAP
    };
    let graph_left = if kind == MeterKind::Horizontal || label_only {
        tx + words + GAP
    } else {
        tx
    };
    if label_only && !missing && gfx.measure_text_width(label, &fmt) <= words {
        draw_caption(gfx, &fmt, label, caption_color, text_left, y, words, h);
    } else {
        draw_value(text_left, y, words, h);
    }
    draw_graph(graph_left, y + (h - gh) * 0.5, gw, gh);
}

#[allow(clippy::too_many_arguments)]
fn draw_caption(
    gfx: &Graphics,
    fmt: &IDWriteTextFormat,
    text: &str,
    color: D2D1_COLOR_F,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    if let Some(rect) = cell_rect(x, y, w, h) {
        gfx.draw_text(text, fmt, rect, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_reading(
    gfx: &Graphics,
    prefs: &Prefs,
    fmt: &IDWriteTextFormat,
    reading: &str,
    read_w: f32,
    color: D2D1_COLOR_F,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    row: f32,
) {
    let Some(rect) = cell_rect(x, y, w, h) else {
        return;
    };
    if w >= read_w && h + 0.01 >= row {
        gfx.draw_text_tabular(reading, fmt, rect, color);
    } else if let Ok(compact) = format(gfx, prefs, 10.0) {
        // The whole cell remains a detail entry; do not show a misleading truncated number or unit.
        let mark = if reading == "—" { "—" } else { "…" };
        gfx.draw_text(mark, &compact, rect, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pair(
    gfx: &Graphics,
    prefs: &Prefs,
    font: f32,
    top: &str,
    bottom: &str,
    top_color: D2D1_COLOR_F,
    bottom_color: D2D1_COLOR_F,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    let row = (font * 1.16).min(14.0).min((h - 2.0).max(2.0) * 0.5);
    let Ok(fmt) = format(gfx, prefs, font.min(row)) else {
        return;
    };
    let mid = y + h * 0.5;
    draw_caption(gfx, &fmt, top, top_color, x, mid - row, w, row);
    let needed = reading_width(gfx, &fmt, bottom, "");
    draw_reading(
        gfx,
        prefs,
        &fmt,
        bottom,
        needed,
        bottom_color,
        x,
        mid,
        w,
        row,
        row,
    );
}

fn weather_label<'a>(prefs: &Prefs, city: &'a str, code: Option<i32>) -> &'a str {
    if prefs.weather_condition {
        code.map(describe_code).unwrap_or("天气")
    } else {
        city
    }
}

fn temperature(temp: Option<f64>, stale: bool) -> String {
    temp.filter(|t| t.is_finite()).map_or_else(
        || "—".into(),
        |t| format!("{t:.0}°{}", if stale { "*" } else { "" }),
    )
}

fn weather_icon_size(prefs: &Prefs, code: Option<i32>, h: f32) -> Option<f32> {
    let size = (prefs.weather_size() as f32).min(h - 4.0);
    (prefs.weather_icon_mode != 0
        && size >= 10.0
        && code.is_some_and(|c| describe_code(c) != "未知"))
    .then_some(size)
}

#[allow(clippy::too_many_arguments)]
fn draw_weather_cell(
    gfx: &Graphics,
    key: &str,
    city: &str,
    temp: Option<f64>,
    code: Option<i32>,
    is_day: i32,
    stale: bool,
    prefs: &Prefs,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    light: bool,
    colors: StripColors,
    animate_secs: f32,
) {
    let font = strip_font(prefs, &prefs.style_for(key), !prefs.temperature_only);
    let Ok(fmt) = format(gfx, prefs, font) else {
        return;
    };
    let value = temperature(temp, stale);
    let label = weather_label(prefs, city, code);
    let row = row_height(gfx, &fmt, font, label, &value);
    let vw = reading_width(gfx, &fmt, &value, "");
    let mut tx = x + TEXT_PAD;
    let mut tw = (w - 2.0 * TEXT_PAD).max(0.0);
    if let (Some(size), Some(code)) = (weather_icon_size(prefs, code, h), code) {
        let icon_gap = (prefs.weather_gap() as f32).min((tw - size - vw).max(0.0));
        if tw >= vw + size && h >= row {
            let anim = (prefs.weather_icon_mode == 2
                && animate_secs.is_finite()
                && gfx.animations_enabled)
                .then_some(animate_secs);
            draw_strip_weather_icon(
                gfx,
                code,
                is_day,
                tx,
                y + (h - size) * 0.5,
                size,
                light,
                prefs.color_scheme,
                system_contrast_colors().map(|_| colors.ink),
                anim,
            );
            tx += size + icon_gap;
            tw -= size + icon_gap;
        }
    }
    if !prefs.temperature_only && tw >= vw {
        draw_pair(
            gfx,
            prefs,
            font,
            label,
            &value,
            colors.muted,
            colors.ink,
            tx,
            y,
            tw,
            h,
        );
    } else {
        draw_reading(gfx, prefs, &fmt, &value, vw, colors.ink, tx, y, tw, h, row);
    }
}

fn network_arrow_metrics(font: f32) -> (f32, f32, f32) {
    let arrow_h = (font * 0.82).clamp(6.8, 15.0);
    let arrow_col_w = (arrow_h * 0.96).ceil().max(7.0);
    let arrow_gap = (font * 0.28).clamp(2.5, 4.5).round();
    (arrow_col_w, arrow_h, arrow_gap)
}

fn network_arrow_color(
    palette: i32,
    up: bool,
    prefs: &Prefs,
    light: bool,
    colors: StripColors,
) -> D2D1_COLOR_F {
    if system_contrast_colors().is_some() || prefs.network_arrow_color_mode == 1 {
        return colors.ink;
    }
    let chosen = if prefs.network_arrow_color_mode == 2 {
        usize::try_from(palette)
            .ok()
            .and_then(|i| PALETTE_COLORS.get(i).copied().flatten())
    } else {
        None
    };
    if let Some(explicit) = chosen {
        if explicit == WHITE {
            return colors.ink;
        }
        return hex_color(strip_ink(explicit, light));
    }
    let pal = colors.scheme.palette(light);
    hex_color(if up { pal.net_up } else { pal.net_down })
}

fn draw_network_arrow(
    gfx: &Graphics,
    up: bool,
    weight: i32,
    rect: D2D_RECT_F,
    arrow_h: f32,
    color: D2D1_COLOR_F,
) {
    let Ok(brush) = gfx.brush(color) else {
        return;
    };
    let cx = (rect.left + rect.right) * 0.5;
    let cy = (rect.top + rect.bottom) * 0.5;
    let avail_w = (rect.right - rect.left).max(4.0);
    let h = arrow_h.min((rect.bottom - rect.top - 1.0).max(5.0));
    let half_h = h * 0.5;
    let dir = if up { -1.0f32 } else { 1.0f32 };

    if weight >= 2 {
        // Bold solid vector arrow: crisp filled arrowhead + thick shaft even at 9 DIP.
        let head_half_w = (h * 0.45).min(avail_w * 0.5);
        let stem_half_w = (h * 0.175).clamp(1.15, 2.7).min(head_half_w * 0.55);
        let tip_y = cy + dir * half_h;
        let head_base_y = cy + dir * (half_h - h * 0.48);
        let tail_y = cy - dir * half_h;
        let Ok(geo) = (unsafe { gfx.d2d.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else {
            return;
        };
        unsafe {
            sink.BeginFigure(D2D_POINT_2F { x: cx, y: tip_y }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(D2D_POINT_2F {
                x: cx + head_half_w,
                y: head_base_y,
            });
            sink.AddLine(D2D_POINT_2F {
                x: cx + stem_half_w,
                y: head_base_y,
            });
            sink.AddLine(D2D_POINT_2F {
                x: cx + stem_half_w,
                y: tail_y,
            });
            sink.AddLine(D2D_POINT_2F {
                x: cx - stem_half_w,
                y: tail_y,
            });
            sink.AddLine(D2D_POINT_2F {
                x: cx - stem_half_w,
                y: head_base_y,
            });
            sink.AddLine(D2D_POINT_2F {
                x: cx - head_half_w,
                y: head_base_y,
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                gfx.dc_target.FillGeometry(&geo, &brush, None);
            }
        }
        return;
    }

    // Thin (0) and Medium (1): crisp stroked stem + chevron with round caps.
    let stroke = if weight == 0 {
        (h * 0.13).clamp(1.0, 1.55)
    } else {
        (h * 0.19).clamp(1.4, 2.2)
    };
    let half_s = stroke * 0.5;
    let tip_y = cy + dir * (half_h - half_s);
    let tail_y = cy - dir * (half_h - half_s);
    let wing_dx = (h * if weight == 0 { 0.36 } else { 0.40 })
        .min((avail_w * 0.5 - half_s).max(1.5));
    let wing_y = tip_y - dir * (h * 0.36);

    unsafe {
        gfx.dc_target.DrawLine(
            D2D_POINT_2F { x: cx, y: tail_y },
            D2D_POINT_2F { x: cx, y: tip_y },
            &brush,
            stroke,
            Some(&gfx.round_stroke),
        );
    }
    let Ok(geo) = (unsafe { gfx.d2d.CreatePathGeometry() }) else {
        return;
    };
    let Ok(sink) = (unsafe { geo.Open() }) else {
        return;
    };
    unsafe {
        sink.BeginFigure(
            D2D_POINT_2F {
                x: cx - wing_dx,
                y: wing_y,
            },
            D2D1_FIGURE_BEGIN_HOLLOW,
        );
        sink.AddLine(D2D_POINT_2F { x: cx, y: tip_y });
        sink.AddLine(D2D_POINT_2F {
            x: cx + wing_dx,
            y: wing_y,
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        if sink.Close().is_ok() {
            gfx.dc_target
                .DrawGeometry(&geo, &brush, stroke, Some(&gfx.round_stroke));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_network_row(
    gfx: &Graphics,
    prefs: &Prefs,
    fmt: &IDWriteTextFormat,
    up: bool,
    value: &str,
    val_w_needed: f32,
    show_arrow: bool,
    arrow_col_w: f32,
    arrow_h: f32,
    arrow_gap: f32,
    arrow_color: D2D1_COLOR_F,
    colors: StripColors,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    min_row_h: f32,
) {
    let mut vx = x;
    let mut vw = w;
    if show_arrow {
        if let Some(arrow_rect) = cell_rect(x, y, arrow_col_w, h) {
            draw_network_arrow(
                gfx,
                up,
                prefs.network_arrow_weight,
                arrow_rect,
                arrow_h,
                arrow_color,
            );
        }
        vx += arrow_col_w + arrow_gap;
        vw = (w - arrow_col_w - arrow_gap).max(0.0);
    }
    draw_reading(
        gfx,
        prefs,
        fmt,
        value,
        val_w_needed,
        if colors.tint_text { colors.label_ink(arrow_color) } else { colors.ink },
        vx,
        y,
        vw,
        h,
        min_row_h,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_network_cell(
    gfx: &Graphics,
    key: &str,
    up: &str,
    down: &str,
    prefs: &Prefs,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    light: bool,
    colors: StripColors,
) {
    let mode = prefs.network_mode;
    let font = strip_font(prefs, &prefs.style_for(key), mode == 0);
    let tx = x + NET_PAD;
    let tw = (w - 2.0 * NET_PAD).max(0.0);
    let up_color = network_arrow_color(prefs.network_up_palette, true, prefs, light, colors);
    let down_color = network_arrow_color(prefs.network_down_palette, false, prefs, light, colors);

    if mode == 0 {
        let row = (font * 1.16).min(14.0).min((h - 2.0).max(2.0) * 0.5);
        let row_font = font.min(row);
        let Ok(fmt) = format_aligned(gfx, prefs, row_font, DWRITE_TEXT_ALIGNMENT_TRAILING) else {
            return;
        };
        let up_w = reading_width(gfx, &fmt, up, "");
        let down_w = reading_width(gfx, &fmt, down, "");
        let needed_val = up_w.max(down_w);
        let (arrow_col_w, arrow_h, pref_gap) = network_arrow_metrics(row_font);
        let show_arrow =
            !prefs.hide_network_arrows && tw >= needed_val + arrow_col_w + 1.0;
        let arrow_gap = if show_arrow {
            pref_gap.min((tw - needed_val - arrow_col_w).max(1.0))
        } else {
            0.0
        };
        let mid = y + h * 0.5;
        draw_network_row(
            gfx,
            prefs,
            &fmt,
            true,
            up,
            up_w,
            show_arrow,
            arrow_col_w,
            arrow_h,
            arrow_gap,
            up_color,
            colors,
            tx,
            mid - row,
            tw,
            row,
            row,
        );
        draw_network_row(
            gfx,
            prefs,
            &fmt,
            false,
            down,
            down_w,
            show_arrow,
            arrow_col_w,
            arrow_h,
            arrow_gap,
            down_color,
            colors,
            tx,
            mid,
            tw,
            row,
            row,
        );
    } else {
        let Ok(fmt) = format_aligned(gfx, prefs, font, DWRITE_TEXT_ALIGNMENT_TRAILING) else {
            return;
        };
        let is_up = mode != 1;
        let value = if is_up { up } else { down };
        let arrow_color = if is_up { up_color } else { down_color };
        let row = row_height(gfx, &fmt, font, value, "");
        let val_w = reading_width(gfx, &fmt, value, "");
        let (arrow_col_w, arrow_h, pref_gap) = network_arrow_metrics(font);
        let show_arrow =
            !prefs.hide_network_arrows && tw >= val_w + arrow_col_w + 1.0;
        let arrow_gap = if show_arrow {
            pref_gap.min((tw - val_w - arrow_col_w).max(1.0))
        } else {
            0.0
        };
        draw_network_row(
            gfx,
            prefs,
            &fmt,
            is_up,
            value,
            val_w,
            show_arrow,
            arrow_col_w,
            arrow_h,
            arrow_gap,
            arrow_color,
            colors,
            tx,
            y,
            tw,
            h,
            row,
        );
    }
}

pub(crate) fn blend(a: D2D1_COLOR_F, b: D2D1_COLOR_F, t: f32) -> D2D1_COLOR_F {
    let lerp = |u, v| u + (v - u) * t;
    D2D1_COLOR_F {
        r: lerp(a.r, b.r),
        g: lerp(a.g, b.g),
        b: lerp(a.b, b.b),
        a: 1.0,
    }
}

// Allow a small margin above the text and mark thresholds for 8-bit channel rounding.
pub(crate) fn chart_label_ink(mark: D2D1_COLOR_F, bg: D2D1_COLOR_F) -> D2D1_COLOR_F {
    contrasting_ink(mark, bg, 4.55)
}

pub(crate) fn contrasting_ink(fg: D2D1_COLOR_F, bg: D2D1_COLOR_F, min: f32) -> D2D1_COLOR_F {
    let fg = blend(bg, fg, fg.a);
    if contrast(fg, bg) >= min {
        return fg;
    }
    let (white, black) = (hex_color("#FFFFFF"), hex_color("#000000"));
    let pole = if contrast(white, bg) > contrast(black, bg) {
        white
    } else {
        black
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..9 {
        let mid = (lo + hi) * 0.5;
        if contrast(blend(fg, pole, mid), bg) >= min {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    blend(fg, pole, hi)
}

fn meter_fraction(value: Option<f64>) -> Option<f32> {
    let raw = value.filter(|p| p.is_finite())?;
    if raw <= 0.0 {
        return Some(0.0);
    }
    if raw >= 100.0 {
        return Some(1.0);
    }
    Some(((raw / 100.0) as f32).clamp(f32::MIN_POSITIVE, 1.0 - f32::EPSILON))
}

// The shell is transparent: keep the original tint and translucent track instead of a card outline.
fn strip_meter_colors(
    style: &MeterStyle,
    accent: &str,
    light: bool,
    dark: bool,
    colors: StripColors,
) -> (D2D1_COLOR_F, D2D1_COLOR_F, D2D1_COLOR_F) {
    let kind = style.kind();
    let (mut track, edge) = match (light, dark) {
        (true, true) => (hex_color("#D61F2023"), hex_color("#CF202125")),
        (true, false) => (
            hex_with_alpha("#1E2430", 0.08),
            if kind == MeterKind::Pie {
                hex_color("#727984")
            } else {
                hex_with_alpha("#1E2430", 0.24)
            },
        ),
        (false, true) => (hex_color("#20111214"), hex_color("#91FFFFFF")),
        (false, false) => (
            hex_with_alpha("#FFFFFF", if kind == MeterKind::Pie { 0.16 } else { 0.10 }),
            if kind == MeterKind::Pie {
                hex_with_alpha("#FFFFFF", 0.56)
            } else {
                hex_with_alpha("#FFFFFF", 0.36)
            },
        ),
    };
    let edge = if matches!(kind, MeterKind::Column | MeterKind::Horizontal) {
        if dark {
            track = hex_color("#34363D");
        }
        match (light, dark) {
            (true, true) => hex_color("#373B44"),
            (true, false) => hex_color("#727984"),
            (false, _) => hex_color("#DAE1EB"),
        }
    } else {
        edge
    };
    if kind == MeterKind::Ring {
        track = colors.ring_track;
    }
    let mut fill = hex_color(accent);
    if style.explicit_color().is_none() {
        // Only adjust automatic marks that need it on the composited taskbar track.
        fill = contrasting_ink(fill, blend(colors.surface(), track, track.a), 3.05);
    }
    (track, fill, edge)
}

pub fn draw_strip_sample(
    gfx: &Graphics,
    prefs: &Prefs,
    style: &MeterStyle,
    base: &'static str,
    rect: D2D_RECT_F,
    light: bool,
) {
    let colors = strip_colors(prefs.color_scheme, light, false, false);
    let accent = gauge_accent(style, base, "", None, prefs, light_gauge_track(style, prefs, light));
    draw_meter_on(
        gfx,
        style,
        accent,
        Some(68.0),
        rect.left,
        rect.top,
        rect.right - rect.left,
        rect.bottom - rect.top,
        prefs.dark_gauge_track,
        Some(light),
        colors,
    );
}

/// Renders a gauge with an already resolved semantic accent; explicit per-item color has priority.
#[allow(dead_code, clippy::too_many_arguments)]
pub fn draw_meter(
    gfx: &Graphics,
    style: &MeterStyle,
    accent: &str,
    percent: Option<f64>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    light: bool,
    dark_track: bool,
) {
    let colors = strip_colors(DEFAULT_SCHEME, light, false, false);
    draw_meter_on(
        gfx,
        style,
        style.color(accent),
        percent,
        x,
        y,
        w,
        h,
        dark_track,
        None,
        colors,
    );
}

fn raw_meter_track(dark_track: bool, surface: D2D1_COLOR_F, ink: D2D1_COLOR_F) -> D2D1_COLOR_F {
    if dark_track {
        hex_color(DARK_PALETTE.canvas)
    } else {
        blend(surface, ink, 0.20)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_meter_on(
    gfx: &Graphics,
    style: &MeterStyle,
    accent: &str,
    percent: Option<f64>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    dark_track: bool,
    strip_light: Option<bool>,
    colors: StripColors,
) {
    let StripColors { bg: surface, ink, .. } = colors;
    let Some(bounds) = cell_rect(x, y, w, h) else {
        return;
    };
    let side = w.min(h);
    if side < MIN_MARK || style.kind() == MeterKind::Text {
        return;
    }
    let system = system_contrast_colors();
    let classic = strip_light.filter(|_| system.is_none());
    let (track, fill, edge) = if system.is_some() {
        (surface, ink, ink)
    } else if let Some(light) = classic {
        strip_meter_colors(style, accent, light, dark_track, colors)
    } else {
        let raw_track = raw_meter_track(dark_track, surface, ink);
        let edge = contrasting_ink(ink, surface, 3.0);
        let fill = contrasting_ink(hex_color(accent), raw_track, 3.0);
        (raw_track, fill, edge)
    };
    let fraction = meter_fraction(percent);
    let stroke = fraction.is_none().then_some(&gfx.dashed_stroke);
    match style.kind() {
        MeterKind::Horizontal | MeterKind::Column => {
            let radius = 2.5;
            let horizontal = style.kind() == MeterKind::Horizontal;
            let white_rim = classic.is_some() && dark_track;
            let inset = if white_rim { 2.0 } else { 1.5 };
            let Some(area) = cell_rect(x + inset, y + inset, w - 2.0 * inset, h - 2.0 * inset)
            else {
                return;
            };
            let border = D2D_RECT_F {
                left: x + 0.5,
                top: y + 0.5,
                right: bounds.right - 0.5,
                bottom: bounds.bottom - 0.5,
            };
            if let Ok(brush) = gfx.brush(edge) {
                unsafe {
                    gfx.dc_target.DrawRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: border,
                            radiusX: radius,
                            radiusY: radius,
                        },
                        &brush,
                        1.0,
                        stroke,
                    );
                }
            }
            if let Some(frac) = fraction {
                if white_rim {
                    // A transparent gap disappears on a tinted or hovered taskbar.
                    let rim = D2D_RECT_F {
                        left: x + 1.0,
                        top: y + 1.0,
                        right: bounds.right - 1.0,
                        bottom: bounds.bottom - 1.0,
                    };
                    fill_shape(gfx, &rim, 1.6, hex_color("#FFFFFF"));
                }
                let radius = if white_rim { 1.1 } else { radius };
                fill_shape(gfx, &area, radius, track);
                if frac > 0.0 {
                    let mut mark = area;
                    if horizontal {
                        mark.right = area.left + (area.right - area.left) * frac;
                    } else {
                        mark.top = area.bottom - (area.bottom - area.top) * frac;
                    }
                    if mark.right > mark.left && mark.bottom > mark.top {
                        fill_shape(gfx, &mark, radius, fill);
                    }
                }
            }
        }
        MeterKind::Ring | MeterKind::Pie => {
            let pie = style.kind() == MeterKind::Pie;
            let stroke_w = (match style.weight {
                0 => 1.7f32,
                2 => 4.0,
                _ => 2.7,
            })
            .min(side / 3.0);
            let center = D2D_POINT_2F {
                x: x + w * 0.5,
                y: y + h * 0.5,
            };
            let outer_r = (side - 1.0) * 0.5;
            let mark_r = if pie {
                outer_r - 1.0
            } else {
                outer_r - stroke_w * 0.5
            };
            let outer = D2D1_ELLIPSE {
                point: center,
                radiusX: outer_r,
                radiusY: outer_r,
            };
            let inner = D2D1_ELLIPSE {
                point: center,
                radiusX: mark_r,
                radiusY: mark_r,
            };
            if pie || classic.is_none() {
                if let Ok(brush) = gfx.brush(edge) {
                    unsafe { gfx.dc_target.DrawEllipse(&outer, &brush, 1.0, stroke) };
                }
            }
            let Some(frac) = fraction else { return };
            if let Ok(brush) = gfx.brush(track) {
                unsafe {
                    if pie {
                        gfx.dc_target.FillEllipse(&inner, &brush);
                    } else {
                        gfx.dc_target.DrawEllipse(&inner, &brush, stroke_w, None);
                    }
                }
            }
            if frac <= 0.0 {
                return;
            }
            let Ok(brush) = gfx.brush(fill) else { return };
            if frac == 1.0 {
                unsafe {
                    if pie {
                        gfx.dc_target.FillEllipse(&inner, &brush);
                    } else {
                        gfx.dc_target.DrawEllipse(&inner, &brush, stroke_w, None);
                    }
                }
                return;
            }
            let Ok(geo) = (unsafe { gfx.d2d.CreatePathGeometry() }) else {
                return;
            };
            let Ok(sink) = (unsafe { geo.Open() }) else {
                return;
            };
            let top = D2D_POINT_2F {
                x: center.x,
                y: center.y - mark_r,
            };
            let angle = frac * TAU;
            unsafe {
                if pie {
                    sink.BeginFigure(center, D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLine(top);
                } else {
                    sink.BeginFigure(top, D2D1_FIGURE_BEGIN_HOLLOW);
                }
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: D2D_POINT_2F {
                        x: center.x + mark_r * angle.sin(),
                        y: center.y - mark_r * angle.cos(),
                    },
                    size: D2D_SIZE_F {
                        width: mark_r,
                        height: mark_r,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: if frac > 0.5 {
                        D2D1_ARC_SIZE_LARGE
                    } else {
                        D2D1_ARC_SIZE_SMALL
                    },
                });
                sink.EndFigure(if pie {
                    D2D1_FIGURE_END_CLOSED
                } else {
                    D2D1_FIGURE_END_OPEN
                });
                if sink.Close().is_ok() {
                    if pie {
                        gfx.dc_target.FillGeometry(&geo, &brush, None);
                    } else {
                        gfx.dc_target.DrawGeometry(
                            &geo,
                            &brush,
                            stroke_w,
                            Some(&gfx.round_stroke),
                        );
                    }
                }
            }
        }
        MeterKind::Text => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{BLUE, LIGHT_PALETTE, MINT, SCHEMES};

    #[test]
    fn meter_endpoints_are_unique_and_missing_is_not_zero() {
        assert_eq!(meter_fraction(Some(0.0)), Some(0.0));
        assert_eq!(meter_fraction(Some(100.0)), Some(1.0));
        for value in [1.0, 8.0, 50.0, 92.0, 99.0, 99.999_999_99] {
            let fraction = meter_fraction(Some(value)).unwrap();
            assert!(fraction > 0.0 && fraction < 1.0);
        }
        assert_eq!(meter_fraction(None), None);
        assert_eq!(meter_fraction(Some(f64::NAN)), None);
        assert_eq!(meter_fraction(Some(f64::INFINITY)), None);
    }

    #[test]
    fn explicit_accents_survive_scheme_selection() {
        let explicit = MeterStyle {
            palette: 2,
            ..Default::default()
        };
        for s in &SCHEMES {
            let mut prefs = Prefs::default();
            prefs.color_scheme = s.id;
            for light in [false, true] {
                let get = |style| gauge_accent(style, BLUE, "system:CPU", Some(36.0), &prefs, light);
                assert_eq!(get(&explicit), strip_ink(MINT, light));
                assert_eq!(get(&MeterStyle::default()), s.strip_accent(BLUE, light));
            }
        }
    }

    #[test]
    fn schemes_distinguish_alerts_from_hardware_and_follow_remaining_quota() {
        let style = MeterStyle::default();
        for s in &SCHEMES {
            let mut prefs = Prefs::default();
            prefs.color_scheme = s.id;
            for light in [false, true] {
                let pal = s.palette(light);
                let power = |base| gauge_accent(&style, base, "power:pc", None, &prefs, light);
                assert_eq!(power(GOLD), pal.warning);
                assert_eq!(power(CORAL), pal.danger);
                assert_ne!(power(GOLD), s.strip_accent(GOLD, light));
                assert_ne!(power(CORAL), s.strip_accent(CORAL, light));
                for used in [false, true] {
                    prefs.show_used_quota = used;
                    for (left, color) in [(10.0, pal.danger), (20.0, pal.quota_low),
                        (39.0, pal.warning), (40.0, pal.net_down),
                        (80.0, s.strip_accent(MINT, light))]
                    {
                        let percent = if used { 100.0 - left } else { left };
                        assert_eq!(gauge_accent(&style, CORAL, "ai:test", Some(percent), &prefs, light), color);
                    }
                }
            }
        }
    }

    #[test]
    fn taskbar_meters_contrast_with_shared_composited_tracks() {
        if system_contrast_colors().is_some() {
            return;
        }
        for s in &SCHEMES {
            for light in [true, false] {
                for (hover, active) in [(false, false), (true, false), (true, true)] {
                    let colors = strip_colors(s.id, light, hover, active);
                    let base = strip_colors(DEFAULT_SCHEME, light, hover, active);
                    assert_eq!(colors.bg, base.bg);
                    assert_eq!(colors.highlight, base.highlight);
                    let bg = colors.surface();
                    assert!(contrast(colors.ink, bg) >= 4.5);
                    assert!(contrast(colors.muted, bg) >= 4.5);
                    if s.id == PRISM {
                        let pal = s.palette(light);
                        for ink in pal.series().into_iter().chain([pal.net_up, pal.net_down, pal.danger, pal.warning, pal.quota_low]) {
                            let mark = hex_color(ink);
                            assert!(contrast(colors.label_ink(mark), bg) >= 4.5, "{ink} label on {}", pal.preview_bg);
                        }
                    }
                    for dark in [true, false] {
                        for kind in [MeterKind::Ring, MeterKind::Pie, MeterKind::Column, MeterKind::Horizontal] {
                            let light_fill = light && (kind == MeterKind::Ring || !dark);
                            let pal = s.palette(light_fill);
                            let style = MeterStyle { shape: kind as i32, ..Default::default() };
                            let (base_track, _, _) = strip_meter_colors(&style, BLUE, light, dark, base);
                            let check = |color| {
                                let (track, fill, _) = strip_meter_colors(&style, color, light, dark, colors);
                                assert_eq!(track, base_track);
                                assert!(contrast(fill, blend(bg, track, track.a)) >= 3.0,
                                    "{} {kind:?} {color} light={light} dark_track={dark} active={active}", s.name);
                                fill
                            };
                            for color in pal.series().into_iter().chain([pal.net_up, pal.net_down, pal.danger, pal.warning, pal.quota_low]) {
                                check(color);
                            }
                            crate::theme::assert_pair_separation(
                                check(pal.net_up),
                                check(pal.net_down),
                                if s.id == crate::theme::MONO { 0.15 } else { 0.12 },
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn contrast_adjustments_are_local_and_pass_on_light_and_dark_tracks() {
        for light in [false, true] {
            let surface = hex_color(if light {
                LIGHT_PALETTE.preview_bg
            } else {
                DARK_PALETTE.preview_bg
            });
            let ink = hex_color(if light {
                LIGHT_PALETTE.ink
            } else {
                DARK_PALETTE.ink
            });
            for track in [hex_color(DARK_PALETTE.canvas), blend(surface, ink, 0.20)] {
                for color in crate::config::PALETTE_COLORS.into_iter().flatten() {
                    let c = hex_color(color);
                    let fill = contrasting_ink(c, track, 3.0);
                    let read = contrasting_ink(c, surface, 4.5);
                    assert!(contrast(fill, track) >= 3.0);
                    assert!(contrast(read, surface) >= 4.5);
                    if contrast(c, track) >= 3.0 {
                        assert!((fill.r - c.r).abs() < 0.000_01);
                    }
                }
            }
        }
    }

    #[test]
    fn taskbar_bar_edges_contrast_with_light_and_dark_shells() {
        for (light, bg) in [
            (true, LIGHT_PALETTE.preview_bg),
            (false, DARK_PALETTE.preview_bg),
        ] {
            for dark in [false, true] {
                for kind in [MeterKind::Column, MeterKind::Horizontal] {
                    let style = MeterStyle { shape: kind as i32, ..Default::default() };
                    let (_, _, edge) = strip_meter_colors(&style, BLUE, light, dark, strip_colors(0, light, false, false));
                    assert!(contrast(edge, hex_color(bg)) >= 3.0);
                }
            }
        }
    }

    #[test]
    fn explicit_strip_colors_keep_their_tints_on_light_and_dark_tracks() {
        if system_contrast_colors().is_some() {
            return;
        }
        for light in [false, true] {
            for dark in [false, true] {
                for kind in [MeterKind::Ring, MeterKind::Column, MeterKind::Pie] {
                    let mut prefs = Prefs::default();
                    prefs.color_scheme = 0;
                    prefs.dark_gauge_track = dark;
                    for (index, base) in PALETTE_COLORS.iter().enumerate().skip(1) {
                        let base = base.unwrap();
                        let style = MeterStyle { shape: kind as i32, palette: index as i32, ..Default::default() };
                        let fill_light = light_gauge_track(&style, &prefs, light);
                        let accent = gauge_accent(&style, BLUE, "system:CPU", None, &prefs, fill_light);
                        let (track, fill, _) = strip_meter_colors(&style, accent, light, dark, strip_colors(0, light, false, false));
                        if dark && kind == MeterKind::Column {
                            assert_eq!(track.a, 1.0);
                            assert!(contrast(track, hex_color("#FFFFFF")) >= 3.0);
                        } else {
                            assert!(track.a < 1.0);
                        }
                        let expected = if light && (kind == MeterKind::Ring || !dark) {
                            strip_ink(base, true)
                        } else {
                            base
                        };
                        assert_eq!(fill, hex_color(expected));
                    }
                }
            }
        }
        assert_ne!(scheme(0).strip_accent(BLUE, false), BLUE);
        assert_eq!(
            crate::theme::SERIES_KEYS.map(|key| strip_ink(key, true)),
            ["#0070E0", "#D6336C", "#D97706", "#0D9668", "#7C3AED", "#E04F5F"]
        );
        assert_eq!(strip_ink(WHITE, true), "#1E2430");
    }

    #[test]
    fn strip_reserves_one_column_for_name_above_value() {
        let gfx = Graphics::new().expect("Windows DirectWrite");
        let prefs = Prefs::default();
        let item = StripItem {
            key: "system:MEM".into(),
            title: "内存".into(),
            hint: String::new(),
            content: CellContent::Gauge {
                label: "MEM".into(),
                reading: "100%".into(),
                percent: Some(100.0),
                accent: BLUE,
            },
        };
        let style = prefs.style_for(&item.key);
        let font = strip_font(&prefs, &style, true);
        let fmt = format(&gfx, &prefs, font).unwrap();
        let words = gfx
            .measure_text_width("MEM", &fmt)
            .max(reading_width(&gfx, &fmt, "100%", "100%"));
        for height in [22.0, 32.0, 48.0] {
            let (gauge, _) = fit_meter(&style, &prefs, f32::INFINITY, height - 2.0);
            assert_eq!(
                item.measured_cell_width(&gfx, &prefs, height),
                gauge + GAP + words + 2.0 * TEXT_PAD
            );
        }
    }

    #[test]
    fn visual_limits_leave_configured_dimensions_intact() {
        let prefs = Prefs::default();
        let ring = MeterStyle {
            diameter: Some(28),
            ..Default::default()
        };
        assert_eq!(gauge_dims(&ring, &prefs), (28.0, 28.0));
        assert_eq!(fit_meter(&ring, &prefs, 20.0, 17.0), (17.0, 17.0));
        let bar = MeterStyle {
            shape: MeterKind::Horizontal as i32,
            horizontal_width: Some(96),
            horizontal_height: Some(26),
            ..Default::default()
        };
        assert_eq!(fit_meter(&bar, &prefs, 61.0, 20.0), (61.0, 20.0));
        assert_eq!(gauge_dims(&bar, &prefs), (96.0, 26.0));
        assert!(cell_rect(f32::NAN, 0.0, 8.0, 24.0).is_none());
        assert!(cell_rect(0.0, 0.0, 0.0, 24.0).is_none());
    }

    #[test]
    fn network_arrow_colors_respect_modes_schemes_and_contrast() {
        if system_contrast_colors().is_some() {
            return;
        }
        for light in [false, true] {
            for choice in &SCHEMES {
                let scheme = choice.id;
                let colors = strip_colors(scheme, light, false, false);
                let bg = colors.bg;
                let mut prefs = Prefs::default();
                prefs.color_scheme = scheme;
                // Auto mode: Upload and Download contrast against taskbar surface.
                let up = network_arrow_color(0, true, &prefs, light, colors);
                let down = network_arrow_color(0, false, &prefs, light, colors);
                assert!(
                    contrast(up, bg) >= 3.0,
                    "up light={light} scheme={scheme}"
                );
                assert!(
                    contrast(down, bg) >= 3.0,
                    "down light={light} scheme={scheme}"
                );
                assert_ne!(up, down);
                assert_eq!(up, hex_color(choice.palette(light).net_up));
                assert_eq!(down, hex_color(choice.palette(light).net_down));
                // Monochrome mode matches taskbar ink.
                prefs.network_arrow_color_mode = 1;
                assert_eq!(
                    network_arrow_color(4, true, &prefs, light, colors),
                    colors.ink
                );
                // Custom mode picks explicit palette color and falls back to auto on 0.
                prefs.network_arrow_color_mode = 2;
                assert_eq!(
                    network_arrow_color(0, true, &prefs, light, colors),
                    up
                );
                assert_eq!(
                    network_arrow_color(6, true, &prefs, light, colors),
                    colors.ink
                );
                let custom_mint = network_arrow_color(2, true, &prefs, light, colors);
                assert_ne!(custom_mint, colors.ink);
            }
        }
    }

    #[test]
    fn network_arrows_stay_fixed_in_column_when_speeds_change() {
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetPixel, SelectObject,
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
        };
        if system_contrast_colors().is_some() {
            return;
        }
        let gfx = Graphics::new().unwrap();
        let mut prefs = Prefs::default();
        prefs.font_size = 9;
        prefs.strip_weight = 2;
        prefs.network_arrow_weight = 2;
        prefs.network_arrow_color_mode = 0;

        let render_arrow_xs = |prefs: &Prefs, up: &str, down: &str| -> ((i32, i32), (i32, i32)) {
            let selected = scheme(prefs.color_scheme);
            let item = StripItem {
                key: "system:NET".into(),
                title: "网络".into(),
                hint: String::new(),
                content: CellContent::Network {
                    up: up.into(),
                    down: down.into(),
                },
            };
            let cell_w = item.measured_cell_width(&gfx, prefs, 40.0);
            let w = cell_w.ceil() as i32 + 4;
            let h = 40;
            let dc = unsafe { CreateCompatibleDC(None) };
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bmp = unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0) }
                .unwrap();
            let old = unsafe { SelectObject(dc, HGDIOBJ(bmp.0)) };
            gfx.paint_dc_buffered(dc, w, h, 96.0, |g, _, _| {
                unsafe {
                    g.dc_target.Clear(Some(&hex_color(selected.light.preview_bg)));
                }
                draw_strip_item(g, &item, prefs, 0.0, 0.0, cell_w, h as f32, true, false, false, 0.0);
            })
            .unwrap();
            // Prism tints both arrows (raw series color) and speed text (label_ink).
            let arrow_end = (NET_PAD + network_arrow_metrics(prefs.font_size as f32).0) as i32;
            let colors = strip_colors(prefs.color_scheme, true, false, false);
            let up_raw = hex_color(selected.palette(true).net_up);
            let down_raw = hex_color(selected.palette(true).net_down);
            let color_ref_d2d = |c: D2D1_COLOR_F| {
                let (r, g, b) = (
                    (c.r.clamp(0.0, 1.0) * 255.0).round() as u32,
                    (c.g.clamp(0.0, 1.0) * 255.0).round() as u32,
                    (c.b.clamp(0.0, 1.0) * 255.0).round() as u32,
                );
                windows::Win32::Foundation::COLORREF(r | (g << 8) | (b << 16))
            };
            let up_ink = color_ref_d2d(up_raw);
            let down_ink = color_ref_d2d(down_raw);
            let up_text = color_ref_d2d(colors.label_ink(up_raw));
            let down_text = color_ref_d2d(colors.label_ink(down_raw));
            let mut up_bounds = (i32::MAX, i32::MIN);
            let mut down_bounds = (i32::MAX, i32::MIN);
            let mut tinted = [false; 2];
            for py in 0..h {
                let up_row = prefs.network_mode == 2 || (prefs.network_mode == 0 && py < h / 2);
                for px in 0..w {
                    let c = unsafe { GetPixel(dc, px, py) };
                    if px >= arrow_end {
                        tinted[usize::from(!up_row)] |= c == if up_row { up_text } else { down_text };
                    } else if up_row && c == up_ink {
                        up_bounds.0 = up_bounds.0.min(px);
                        up_bounds.1 = up_bounds.1.max(px);
                    } else if !up_row && c == down_ink {
                        down_bounds.0 = down_bounds.0.min(px);
                        down_bounds.1 = down_bounds.1.max(px);
                    }
                }
            }
            unsafe {
                SelectObject(dc, old);
                let _ = DeleteObject(HGDIOBJ(bmp.0));
                let _ = DeleteDC(dc);
            }
            let prism = selected.id == PRISM;
            assert_eq!(tinted, [prism && prefs.network_mode != 1, prism && prefs.network_mode != 2]);
            (up_bounds, down_bounds)
        };

        for choice in &SCHEMES {
            prefs.color_scheme = choice.id;
            let (up1, down1) = render_arrow_xs(&prefs, "80B/s", "222B/s");
            let (up2, down2) = render_arrow_xs(&prefs, "12.5MB/s", "1B/s");
            assert!(up1.0 <= up1.1, "{}: missing up arrow", choice.name);
            assert!(down1.0 <= down1.1, "{}: missing down arrow", choice.name);
            assert_eq!(up1, down1, "up and down arrows must align vertically");
            assert_eq!(up1, up2, "up arrow must not move when speed text changes");
            assert_eq!(down1, down2, "down arrow must not move when speed text changes");
        }
        prefs.color_scheme = PRISM;
        prefs.hide_network_arrows = true;
        for mode in 0..=2 {
            prefs.network_mode = mode;
            render_arrow_xs(&prefs, "88KB/s", "88MB/s");
        }
    }

    #[test]
    fn horizontal_gauge_stacks_label_and_value_above_bar_when_room_allows() {
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetPixel, SelectObject,
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
        };
        if system_contrast_colors().is_some() {
            return;
        }
        let gfx = Graphics::new().unwrap();
        let mut prefs = Prefs::default();
        prefs.font_size = 9;
        prefs.set_meter_kind("power:mouse", MeterKind::Horizontal);
        prefs.edit_style("power:mouse", |s| {
            s.horizontal_width = Some(45);
            s.horizontal_height = Some(6);
        });
        let item = StripItem {
            key: "power:mouse".into(),
            title: "鼠标".into(),
            hint: String::new(),
            content: CellContent::Gauge {
                label: "鼠标".into(),
                reading: "90%".into(),
                percent: Some(90.0),
                accent: crate::theme::MINT,
            },
        };
        let bar_h = 40.0;
        let cell_w = item.measured_cell_width(&gfx, &prefs, bar_h);
        // Stacked cell must not reserve separate side-by-side width for bar + label.
        assert!(cell_w < 45.0 + GAP + 25.0);

        let w = cell_w.ceil() as i32 + 4;
        let h = bar_h as i32;
        let dc = unsafe { CreateCompatibleDC(None) };
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bmp =
            unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0) }.unwrap();
        let old = unsafe { SelectObject(dc, HGDIOBJ(bmp.0)) };
        gfx.paint_dc_buffered(dc, w, h, 96.0, |g, _, _| {
            unsafe {
                g.dc_target.Clear(Some(&hex_color(LIGHT_PALETTE.preview_bg)));
            }
            draw_strip_item(g, &item, &prefs, 0.0, 0.0, cell_w, bar_h, true, false, false, 0.0);
        })
        .unwrap();
        // Light taskbar, dark bar track: the caption needs the darker battery tint.
        let label = crate::color_ref(LIGHT_PALETTE.chart_mint);
        let fill = crate::color_ref(DARK_PALETTE.chart_mint);
        let reading = crate::color_ref("#020408");
        let mut min_bar_y = i32::MAX;
        let mut min_label_y = i32::MAX;
        let mut min_ink_y = i32::MAX;
        for py in 0..h {
            for px in 0..w {
                let c = unsafe { GetPixel(dc, px, py) };
                if c == fill {
                    min_bar_y = min_bar_y.min(py);
                } else if c == label {
                    min_label_y = min_label_y.min(py);
                } else if c == reading {
                    min_ink_y = min_ink_y.min(py);
                }
            }
        }
        unsafe {
            SelectObject(dc, old);
            let _ = DeleteObject(HGDIOBJ(bmp.0));
            let _ = DeleteDC(dc);
        }
        assert!(min_bar_y < h, "horizontal bar fill must render");
        assert!(min_label_y < min_bar_y, "label must use the taskbar tint above the bar");
        assert!(min_ink_y < min_bar_y, "value must sit above the horizontal bar");
    }

    #[test]
    #[ignore]
    fn dump_taskbar_strip_previews() {
        let Ok(out_dir) = std::env::var("STATBAR_TASKBAR_DUMP_DIR") else {
            return;
        };
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject,
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
        };
        std::fs::create_dir_all(&out_dir).unwrap();
        let gfx = Graphics::new().unwrap();
        let dpi = 144.0f32;
        let scale = dpi / 96.0;
        let bar_h = 40.0f32;
        let pad_x = 12.0f32;
        let pad_y = 6.0f32;
        let items = [
            StripItem {
                key: "system:NET".into(), title: "网络".into(), hint: String::new(),
                content: CellContent::Network { up: "12.9KB/s".into(), down: "34.1KB/s".into() },
            },
            StripItem {
                key: "system:CPU".into(), title: "CPU".into(), hint: String::new(),
                content: CellContent::Gauge { label: "CPU".into(), reading: "28%".into(), percent: Some(28.0), accent: BLUE },
            },
            StripItem {
                key: "system:MEM".into(), title: "内存".into(), hint: String::new(),
                content: CellContent::Gauge { label: "MEM".into(), reading: "76%".into(), percent: Some(76.0), accent: crate::theme::PURPLE },
            },
            StripItem {
                key: "system:GPU".into(), title: "GPU".into(), hint: String::new(),
                content: CellContent::Gauge { label: "GPU".into(), reading: "42%".into(), percent: Some(42.0), accent: GOLD },
            },
            StripItem {
                key: "system:DISK".into(), title: "磁盘".into(), hint: String::new(),
                content: CellContent::Gauge { label: "DISK".into(), reading: "54%".into(), percent: Some(54.0), accent: CORAL },
            },
            StripItem {
                key: "power:pc".into(), title: "电池".into(), hint: String::new(),
                content: CellContent::Gauge { label: "电池".into(), reading: "82%".into(), percent: Some(82.0), accent: MINT },
            },
            StripItem {
                key: "ai:CODEX:10080:1".into(), title: "Codex".into(), hint: String::new(),
                content: CellContent::Gauge { label: "Codex".into(), reading: "96%".into(), percent: Some(96.0), accent: CORAL },
            },
            StripItem {
                key: "weather".into(), title: "天气".into(), hint: String::new(),
                content: CellContent::Weather { city: "厦门".into(), temp: Some(22.0), weather_code: Some(2), is_day: 1, stale: false },
            },
        ];
        let dc = unsafe { CreateCompatibleDC(None) };
        let render_one = |scheme_tag: &str, scheme_id: i32| {
            for (tag, light, dark_track, shape) in [
                ("light_darktrack", true, true, 1),
                ("light_ring", true, false, 0),
                ("dark_darktrack", false, true, 1),
            ] {
                let mut prefs = Prefs::default();
                prefs.color_scheme = scheme_id;
                prefs.dark_gauge_track = dark_track;
                prefs.font_size = 10;
                prefs.gap = Some(4);
                prefs.gauges.column_width = Some(8);
                let kind = if shape == 1 { MeterKind::Column } else { MeterKind::Ring };
                for key in ["system:CPU", "system:MEM", "system:GPU", "system:DISK", "power:pc"] {
                    prefs.set_meter_kind(key, kind);
                }
                let widths: Vec<f32> = items.iter().map(|it| it.measured_cell_width(&gfx, &prefs, bar_h)).collect();
                let total_w: f32 = widths.iter().sum::<f32>() + (items.len().saturating_sub(1) as f32) * 4.0;
                let logical_w = total_w + pad_x * 2.0;
                let logical_h = bar_h + pad_y * 2.0;
                let phys_w = (logical_w * scale).ceil() as i32;
                let phys_h = (logical_h * scale).ceil() as i32;
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: phys_w,
                        biHeight: -phys_h,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                let bmp = unsafe { CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }.unwrap();
                let old = unsafe { SelectObject(dc, HGDIOBJ(bmp.0)) };
                let bg_hex = scheme(scheme_id).palette(light).preview_bg;
                gfx.paint_dc_buffered(dc, phys_w, phys_h, dpi, |g, _, _| {
                    unsafe { g.dc_target.Clear(Some(&hex_color(bg_hex))); }
                    let mut x = pad_x;
                    for (it, &w) in items.iter().zip(&widths) {
                        draw_strip_item(g, it, &prefs, x, pad_y, w, bar_h, light, false, false, 0.0);
                        x += w + 4.0;
                    }
                }).unwrap();
                let row_bytes = (phys_w * 4) as usize;
                let pixel_bytes = row_bytes * phys_h as usize;
                let raw = unsafe { std::slice::from_raw_parts(bits as *const u8, pixel_bytes) };
                let mut bmp_bytes = Vec::with_capacity(54 + pixel_bytes);
                let file_size = (54 + pixel_bytes) as u32;
                bmp_bytes.extend_from_slice(b"BM");
                bmp_bytes.extend_from_slice(&file_size.to_le_bytes());
                bmp_bytes.extend_from_slice(&0u32.to_le_bytes());
                bmp_bytes.extend_from_slice(&54u32.to_le_bytes());
                bmp_bytes.extend_from_slice(&40u32.to_le_bytes());
                bmp_bytes.extend_from_slice(&phys_w.to_le_bytes());
                bmp_bytes.extend_from_slice(&(-phys_h).to_le_bytes());
                bmp_bytes.extend_from_slice(&1u16.to_le_bytes());
                bmp_bytes.extend_from_slice(&32u16.to_le_bytes());
                bmp_bytes.extend_from_slice(&0u32.to_le_bytes());
                bmp_bytes.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
                bmp_bytes.extend_from_slice(&0u32.to_le_bytes());
                bmp_bytes.extend_from_slice(&0u32.to_le_bytes());
                bmp_bytes.extend_from_slice(&0u32.to_le_bytes());
                bmp_bytes.extend_from_slice(&0u32.to_le_bytes());
                bmp_bytes.extend_from_slice(raw);
                std::fs::write(format!("{out_dir}/{scheme_tag}_{tag}.bmp"), bmp_bytes).unwrap();
                unsafe {
                    SelectObject(dc, old);
                    let _ = DeleteObject(HGDIOBJ(bmp.0));
                }
            }
        };
        for choice in &SCHEMES {
            let scheme_tag = if choice.id == PRISM { "colorful" } else { "mono" };
            render_one(scheme_tag, choice.id);
        }
        unsafe { let _ = DeleteDC(dc); }
    }
}
