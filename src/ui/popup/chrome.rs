use std::f32::consts::TAU;

use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN, D2D_POINT_2F, D2D_RECT_F,
    D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_ELLIPSE,
    D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};

use super::*;
use crate::ui::section;
pub(super) use section::{SECTION_ACTION_HEADER_H, SECTION_GAP, SECTION_HEADER_H};

pub(super) fn surface(pal: &Palette) -> &'static str {
    pal.card
}

/// Maximum bar columns rendered in an iStat-style time-series bar chart before downsampling.
const MAX_BAR_COLS: usize = 42;

/// Configurable side-slot item for a centered section header.
#[allow(dead_code)]
pub(super) enum HeaderSlot<'a> {
    Empty,
    Meta(&'a str),
    MetaColor(&'a str, &'static str),
    Icon(Icon),
    IconAction {
        icon: Icon,
        action: Option<PopupAction>,
    },
    IconMeta(Icon, &'a str),
    Action {
        label: &'a str,
        action: PopupAction,
        accent: bool,
    },
    DisabledAction(&'a str),
    Selector {
        label: &'a str,
        kind: MenuKind,
        open: bool,
    },
    PeriodPill {
        key: &'a str,
        open: bool,
    },
}

impl HeaderSlot<'_> {
    fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Meta(s) | Self::MetaColor(s, _) => s.is_empty(),
            _ => false,
        }
    }

    fn is_button_tall(&self) -> bool {
        matches!(self, Self::Action { .. } | Self::DisabledAction(_))
    }
}

fn section_title_width(gfx: &Graphics, family: Option<&str>, title: &str, w: f32) -> f32 {
    (measure_ui_text(gfx, family, title, section::TITLE_SIZE, DWRITE_FONT_WEIGHT_SEMI_BOLD, 20.0)
        + 4.0).min(w * 0.56)
}

/// Draws a centered section header with configurable left/right slots and flanking hairlines:
/// `[ left slot ] ─── Title ─── [ right slot ]`
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_section_header(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    prefs: &Prefs,
    title: &str,
    left: HeaderSlot<'_>,
    right: HeaderSlot<'_>,
    x: f32,
    y: f32,
    w: f32,
    hits: &mut Vec<PopupHit>,
) -> f32 {
    let row_h = if left.is_button_tall() || right.is_button_tall() {
        SECTION_ACTION_HEADER_H
    } else {
        SECTION_HEADER_H
    };
    if w <= 8.0 {
        return row_h;
    }

    let row = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + row_h };
    let title_w = section_title_width(gfx, family, title, w);

    // Measure and place side slots first so the title never collides with clickable controls.
    let max_side = ((w - title_w) * 0.5 - 8.0).max(0.0);
    let left_used = measure_slot(gfx, family, prefs, &left, (w * 0.36).max(max_side));
    let right_used = measure_slot(gfx, family, prefs, &right, (w * 0.36).max(max_side));

    let min_left = if left_used > 0.0 { x + left_used + 6.0 } else { x };
    let max_right = if right_used > 0.0 { x + w - right_used - 6.0 } else { x + w };
    let title_rect = section::centered(row, title_w, min_left, max_right);

    // Render left & right slots
    let left_end = draw_slot(
        gfx,
        family,
        pal,
        prefs,
        &left,
        x,
        y,
        row_h,
        (title_rect.left - x - 6.0).max(0.0),
        true,
        hits,
    );
    let right_start = draw_slot(
        gfx,
        family,
        pal,
        prefs,
        &right,
        x + w,
        y,
        row_h,
        (x + w - title_rect.right - 6.0).max(0.0),
        false,
        hits,
    );

    let start = if left_end > x { left_end + 8.0 } else { x };
    let end = if right_start < x + w { right_start - 8.0 } else { x + w };
    // With two controls, avoid leaving a lone stub on one side of a narrow title.
    let paired = !left.is_empty() && !right.is_empty();
    if paired && (title_rect.left - start).min(end - title_rect.right) < 16.0 {
        section::draw(gfx, family, pal, title, title_rect, title_rect.left, title_rect.right);
    } else {
        section::draw(gfx, family, pal, title, title_rect, start, end);
    }
    row_h
}

fn measure_slot(
    gfx: &Graphics,
    family: Option<&str>,
    prefs: &Prefs,
    slot: &HeaderSlot<'_>,
    max_w: f32,
) -> f32 {
    if slot.is_empty() || max_w <= 0.0 {
        return 0.0;
    }
    let raw = match slot {
        HeaderSlot::Empty => 0.0,
        HeaderSlot::Meta(s) | HeaderSlot::MetaColor(s, _) => {
            let weight = if matches!(slot, HeaderSlot::MetaColor(..)) {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            };
            measure_tabular(gfx, family, s, 11.0, weight, 20.0) + 2.0
        }
        HeaderSlot::Icon(_) => 15.0,
        HeaderSlot::IconAction { .. } => 22.0,
        HeaderSlot::IconMeta(_, s) => {
            16.0 + measure_ui_text(gfx, family, s, 11.0, DWRITE_FONT_WEIGHT_NORMAL, 20.0) + 2.0
        }
        HeaderSlot::Action { label, .. } => {
            (measure_ui_text(gfx, family, label, 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, 24.0) + 8.0)
                .clamp(28.0, 82.0)
        }
        HeaderSlot::DisabledAction(label) => {
            (measure_ui_text(gfx, family, label, 11.5, DWRITE_FONT_WEIGHT_NORMAL, 24.0) + 8.0)
                .clamp(34.0, 82.0)
        }
        HeaderSlot::Selector { label, .. } => {
            measure_ui_text(gfx, family, label, 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, 24.0) + 18.0
        }
        HeaderSlot::PeriodPill { key, .. } => {
            let label = history_period_spec(prefs.period_seconds(key)).pill_label;
            let tw = measure_ui_text(gfx, family, label, 11.0, DWRITE_FONT_WEIGHT_NORMAL, 22.0);
            if max_w < tw + 18.0 { 22.0 } else { tw + 18.0 }
        }
    };
    raw.min(max_w)
}

#[allow(clippy::too_many_arguments)]
fn draw_slot(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    prefs: &Prefs,
    slot: &HeaderSlot<'_>,
    anchor_x: f32,
    y: f32,
    row_h: f32,
    max_w: f32,
    align_left: bool,
    hits: &mut Vec<PopupHit>,
) -> f32 {
    if slot.is_empty() || max_w < 12.0 {
        return anchor_x;
    }
    let used = measure_slot(gfx, family, prefs, slot, max_w);
    if used <= 0.0 {
        return anchor_x;
    }
    let (left, right) = if align_left {
        (anchor_x, anchor_x + used)
    } else {
        (anchor_x - used, anchor_x)
    };
    let rect = D2D_RECT_F {
        left,
        top: y,
        right,
        bottom: y + row_h,
    };
    let align = if align_left {
        DWRITE_TEXT_ALIGNMENT_LEADING
    } else {
        DWRITE_TEXT_ALIGNMENT_TRAILING
    };

    match slot {
        HeaderSlot::Empty => {}
        HeaderSlot::Meta(s) => {
            draw_label_tabular(
                gfx,
                family,
                s,
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                align,
                rect,
                hex_color(pal.muted),
            );
        }
        HeaderSlot::MetaColor(s, color) => {
            draw_label_tabular(
                gfx,
                family,
                s,
                11.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                align,
                rect,
                hex_color(color),
            );
        }
        HeaderSlot::Icon(icon) => {
            draw_vector_icon(gfx, *icon, 13.0, rect, hex_color(pal.muted));
        }
        HeaderSlot::IconAction { icon, action } => {
            let side = 22.0f32.min(row_h);
            let btn = D2D_RECT_F {
                left: (left + right - side) * 0.5,
                top: y + (row_h - side) * 0.5,
                right: (left + right + side) * 0.5,
                bottom: y + (row_h + side) * 0.5,
            };
            if let Some(act) = action {
                if crate::theme::system_high_contrast() {
                    button::icon(gfx, pal, btn, *icon, ButtonStyle::Normal);
                } else {
                    draw_vector_icon(gfx, *icon, 13.0, btn, hex_color(pal.muted));
                }
                hits.push(PopupHit {
                    rect: btn,
                    action: act.clone(),
                });
            } else {
                draw_vector_icon(gfx, *icon, 13.0, btn, hex_color(pal.dim));
            }
        }
        HeaderSlot::IconMeta(icon, s) => {
            let icon_r = D2D_RECT_F {
                left,
                top: y + (row_h - 14.0) * 0.5,
                right: left + 14.0,
                bottom: y + (row_h + 14.0) * 0.5,
            };
            draw_vector_icon(gfx, *icon, 12.5, icon_r, hex_color(pal.muted));
            draw_label_tabular(
                gfx,
                family,
                s,
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F { left: left + 16.0, ..rect },
                hex_color(pal.muted),
            );
        }
        HeaderSlot::Action {
            label,
            action,
            accent,
        } => {
            let bh = 24.0f32.min(row_h);
            let btn = D2D_RECT_F {
                left,
                top: y + (row_h - bh) * 0.5,
                right,
                bottom: y + (row_h + bh) * 0.5,
            };
            if crate::theme::system_high_contrast() {
                popup_button(gfx, family, pal, label, btn, action.clone(), false, hits);
            } else {
                let fg = if *accent { pal.accent } else { pal.muted };
                draw_label(
                    gfx,
                    family,
                    label,
                    11.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    align,
                    btn,
                    hex_color(fg),
                );
                hits.push(PopupHit {
                    rect: btn,
                    action: action.clone(),
                });
            }
        }
        HeaderSlot::DisabledAction(label) => {
            let bh = 24.0f32.min(row_h);
            let btn = D2D_RECT_F {
                left,
                top: y + (row_h - bh) * 0.5,
                right,
                bottom: y + (row_h + bh) * 0.5,
            };
            draw_label(
                gfx,
                family,
                label,
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                align,
                btn,
                hex_color(pal.dim),
            );
        }
        HeaderSlot::Selector { label, kind, open } => {
            selector::draw_trigger(gfx, family, pal, label, rect, *kind, *open, hits);
        }
        HeaderSlot::PeriodPill { key, open } => {
            let pill_top = y + (row_h - 24.0) * 0.5;
            let pill = draw_period_pill(
                gfx,
                family,
                pal,
                prefs,
                key,
                right,
                pill_top,
                max_w,
                *open,
                hits,
            );
            return if align_left { pill.right } else { pill.left };
        }
    }

    if align_left { right } else { left }
}

/// Multi-segment circular ring gauge for Hero Overviews (CPU / MEM / GPU / Disk).
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_hero_ring(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    cx: f32,
    cy: f32,
    diameter: f32,
    stroke: f32,
    segments: &[(f32, D2D1_COLOR_F)],
    center_value: &str,
    center_sub: &str,
) {
    let radius = ((diameter - stroke) * 0.5).max(8.0);
    let hc = crate::theme::system_high_contrast();
    let track_col = if hc {
        hex_with_alpha(pal.ink, 0.25)
    } else {
        hex_color(pal.track)
    };
    if let Ok(tb) = gfx.brush(track_col) {
        unsafe {
            gfx.dc_target.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: radius,
                    radiusY: radius,
                },
                &tb,
                stroke,
                None,
            );
        }
    }

    let active: Vec<(f32, D2D1_COLOR_F)> = segments
        .iter()
        .copied()
        .filter(|&(frac, _)| frac.is_finite() && frac > 0.002)
        .collect();

    // Separate monochrome arcs in high-contrast mode only; colored segments meet seamlessly.
    let mut cursor = 0.0f32;
    let total_active: f32 = active.iter().map(|(f, _)| *f).sum();
    let scale = if total_active > 1.0 { 1.0 / total_active } else { 1.0 };

    for (idx, &(raw_frac, col)) in active.iter().enumerate() {
        let frac = (raw_frac * scale).clamp(0.0, 1.0);
        let draw_frac = if hc && active.len() > 1 {
            let gap = (frac * 0.25).min(0.012);
            (frac - gap).max(0.004)
        } else {
            frac
        };
        let start_a = -TAU * 0.25 + cursor * TAU;
        // Extend non-final colored arcs slightly underneath the next arc to avoid a 1px AA seam.
        let seam_pad = if !hc && idx + 1 < active.len() { 0.003 } else { 0.0 };
        let sweep_a = (draw_frac * TAU + seam_pad).min(TAU - 0.002);
        let mark = if hc {
            hex_color(pal.ink)
        } else {
            checked_mark(col, surface(pal), pal.ink)
        };
        if draw_frac >= 0.996 && active.len() == 1 {
            if let Ok(b) = gfx.brush(mark) {
                unsafe {
                    gfx.dc_target.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: cx, y: cy },
                            radiusX: radius,
                            radiusY: radius,
                        },
                        &b,
                        stroke,
                        None,
                    );
                }
            }
        } else if sweep_a > 0.01 {
            draw_arc_segment(
                gfx,
                cx,
                cy,
                radius,
                start_a,
                sweep_a,
                stroke,
                mark,
                active.len() == 1,
            );
        }
        cursor += frac;
        if idx + 1 < active.len() && cursor >= 0.995 {
            break;
        }
    }

    // Center reading + subtitle (scaled proportionally to ring diameter like macOS Stats)
    let inner_w = (diameter - stroke * 2.0 - 4.0).max(30.0);
    let val_size = if diameter >= 98.0 {
        23.0
    } else if diameter >= 86.0 {
        20.0
    } else if diameter >= 68.0 {
        17.5
    } else {
        14.0
    };
    let val_rect = if center_sub.is_empty() {
        D2D_RECT_F {
            left: cx - inner_w * 0.5,
            top: cy - val_size * 0.65,
            right: cx + inner_w * 0.5,
            bottom: cy + val_size * 0.65,
        }
    } else {
        let lift = if diameter >= 98.0 { 19.0 } else { 16.0 };
        D2D_RECT_F {
            left: cx - inner_w * 0.5,
            top: cy - lift,
            right: cx + inner_w * 0.5,
            bottom: cy + 7.0,
        }
    };
    // Fractional percentages and over-quota readings can have more digits than 100%.
    let val_size = if center_value.chars().count() > 4 {
        let h = val_rect.bottom - val_rect.top;
        let size = gfx.ui_size(val_size, h);
        let w = measure_tabular(gfx, family, center_value, val_size, DWRITE_FONT_WEIGHT_SEMI_BOLD, h);
        if w + 3.0 > inner_w {
            size * (inner_w - 3.0) / w / gfx.ui_font_scale
        } else {
            val_size
        }
    } else {
        val_size
    };
    draw_label_tabular(
        gfx,
        family,
        center_value,
        val_size,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        val_rect,
        hex_color(pal.ink),
    );
    if !center_sub.is_empty() {
        draw_label(
            gfx,
            family,
            center_sub,
            if diameter >= 98.0 { 11.0 } else { 10.0 },
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            D2D_RECT_F {
                left: cx - inner_w * 0.5,
                top: cy + if diameter >= 98.0 { 7.0 } else { 5.0 },
                right: cx + inner_w * 0.5,
                bottom: cy + if diameter >= 98.0 { 23.0 } else { 19.0 },
            },
            hex_color(pal.muted),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_arc_segment(
    gfx: &Graphics,
    cx: f32,
    cy: f32,
    radius: f32,
    start_angle: f32,
    sweep_angle: f32,
    stroke: f32,
    color: D2D1_COLOR_F,
    rounded: bool,
) {
    let end_angle = start_angle + sweep_angle;
    let start = D2D_POINT_2F {
        x: cx + radius * start_angle.cos(),
        y: cy + radius * start_angle.sin(),
    };
    let end = D2D_POINT_2F {
        x: cx + radius * end_angle.cos(),
        y: cy + radius * end_angle.sin(),
    };
    let Ok(brush) = gfx.brush(color) else { return };
    let Ok(geo) = (unsafe { gfx.d2d.CreatePathGeometry() }) else { return };
    let Ok(sink) = (unsafe { geo.Open() }) else { return };
    unsafe {
        sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: end,
            size: D2D_SIZE_F {
                width: radius,
                height: radius,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if sweep_angle > std::f32::consts::PI {
                D2D1_ARC_SIZE_LARGE
            } else {
                D2D1_ARC_SIZE_SMALL
            },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        if sink.Close().is_ok() {
            let style = rounded.then_some(&gfx.round_stroke);
            gfx.dc_target.DrawGeometry(&geo, &brush, stroke, style);
        }
    }
}

/// Horizontal battery graphic (inspired by macOS Stats, scales cleanly from compact rows to full hero).
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_hero_battery(
    gfx: &Graphics,
    pal: &Palette,
    rect: D2D_RECT_F,
    percent: Option<i32>,
    charging: bool,
    fill_hex: &str,
) {
    let hc = crate::theme::system_high_contrast();
    let raw_h = (rect.bottom - rect.top).max(16.0);
    let compact = raw_h < 32.0;
    let cap_w = if compact { 3.2 } else { 5.5 };
    let cap_gap = if compact { 1.5 } else { 2.0 };
    let stroke = if compact { 1.4 } else { 2.0 };
    let body = D2D_RECT_F {
        left: rect.left,
        top: rect.top,
        right: (rect.right - cap_w - cap_gap).max(rect.left + 24.0),
        bottom: rect.bottom,
    };
    let body_h = (body.bottom - body.top).max(16.0);
    let body_r = (body_h * 0.24).clamp(4.0, 11.0);
    let body_rr = round_rect(body, body_r);

    // Subtle track inside battery body
    let inner_pad = if compact { 2.4 } else { 4.0 };
    let inner = D2D_RECT_F {
        left: body.left + inner_pad,
        top: body.top + inner_pad,
        right: body.right - inner_pad,
        bottom: body.bottom - inner_pad,
    };
    let inner_r = (body_r - if compact { 1.6 } else { 2.5 }).max(2.0);
    if !hc {
        if let Ok(bg) = gfx.brush(hex_with_alpha(pal.track, 0.55)) {
            unsafe {
                gfx.dc_target.FillRoundedRectangle(&round_rect(inner, inner_r), &bg);
            }
        }
    }

    // Proportional battery charge fill
    if let Some(pct) = percent {
        let frac = (pct as f32 / 100.0).clamp(0.0, 1.0);
        let fill_w = (inner.right - inner.left) * frac;
        if fill_w >= 2.0 {
            let fill_rect = D2D_RECT_F {
                left: inner.left,
                top: inner.top,
                right: inner.left + fill_w,
                bottom: inner.bottom,
            };
            let fill_col = if hc {
                hex_color(pal.ink)
            } else {
                checked_mark(hex_color(fill_hex), surface(pal), pal.ink)
            };
            if let Ok(fb) = gfx.brush(fill_col) {
                unsafe {
                    gfx.dc_target.FillRoundedRectangle(
                        &round_rect(fill_rect, inner_r.min(fill_w * 0.5)),
                        &fb,
                    );
                }
            }
        }
    }

    // Crisp battery outer frame
    let frame_col = if hc {
        hex_color(pal.ink)
    } else {
        hex_with_alpha(pal.muted, 0.65)
    };
    if let Ok(bd) = gfx.brush(frame_col) {
        unsafe {
            gfx.dc_target.DrawRoundedRectangle(&body_rr, &bd, stroke, None);
        }
        // Positive terminal cap on the right
        let cap_h = (body_h * 0.38).clamp(7.5, 20.0);
        let cap_top = (body.top + body.bottom - cap_h) * 0.5;
        let cap = D2D_RECT_F {
            left: body.right + cap_gap,
            top: cap_top,
            right: body.right + cap_gap + cap_w,
            bottom: cap_top + cap_h,
        };
        unsafe {
            gfx.dc_target.FillRoundedRectangle(&round_rect(cap, if compact { 1.5 } else { 2.5 }), &bd);
        }
    }

    // Horizontal AC plug glyph centered inside the battery body when plugged in / charging.
    if charging {
        let cx = (body.left + body.right) * 0.5;
        let cy = (body.top + body.bottom) * 0.5;
        let u = (body_h * 0.23).clamp(4.5, 12.5);
        let plug_right_frac = ((cx + u * 1.04 - inner.left) / (inner.right - inner.left).max(1.0)).clamp(0.0, 1.0);
        let plug_col = if hc || percent.is_some_and(|p| (p as f32 / 100.0) >= plug_right_frac) {
            hex_color(surface(pal))
        } else {
            hex_color(pal.ink)
        };
        if let Ok(brush) = gfx.brush(plug_col) {
            // Left power cord stub
            let cord_h = (u * 0.28).max(1.3);
            let cord = D2D_RECT_F {
                left: cx - u * 1.10,
                top: cy - cord_h * 0.5,
                right: cx - u * 0.48,
                bottom: cy + cord_h * 0.5,
            };
            unsafe {
                gfx.dc_target.FillRoundedRectangle(&round_rect(cord, cord_h * 0.5), &brush);
            }
            // Plug body (flat right face, softly rounded left back)
            let head = D2D_RECT_F {
                left: cx - u * 0.55,
                top: cy - u * 0.50,
                right: cx + u * 0.42,
                bottom: cy + u * 0.50,
            };
            unsafe {
                gfx.dc_target.FillRoundedRectangle(&round_rect(head, u * 0.36), &brush);
                let front = D2D_RECT_F {
                    left: cx + u * 0.05,
                    top: head.top,
                    right: head.right,
                    bottom: head.bottom,
                };
                gfx.dc_target.FillRectangle(&front, &brush);
            }
            // Two crisp horizontal prongs extending to the right
            let prong_h = (u * 0.22).max(1.3);
            let prong_gap = u * 0.26;
            for sign in [-1.0f32, 1.0f32] {
                let py = cy + sign * prong_gap;
                let prong = D2D_RECT_F {
                    left: head.right - 0.5,
                    top: py - prong_h * 0.5,
                    right: head.right + u * 0.60,
                    bottom: py + prong_h * 0.5,
                };
                unsafe {
                    gfx.dc_target.FillRoundedRectangle(&round_rect(prong, prong_h * 0.45), &brush);
                }
            }
        }
    }
}

pub(super) struct HeroKpi<'a> {
    pub value: String,
    pub caption: &'a str,
    pub accent: D2D1_COLOR_F,
    pub value_ink: Option<&'static str>,
}

/// Symmetrical 50% / 50% horizontal split for a Hero Ring (left half) + KPI stack (right half).
pub(super) fn hero_split(left: f32, right: f32, ring_d: f32) -> (f32, f32) {
    let w = (right - left).max(0.0);
    if w >= ring_d * 2.25 {
        let mid = left + w * 0.5;
        (left + w * 0.25, mid + 6.0)
    } else {
        (left + ring_d * 0.5 + 4.0, left + ring_d + 14.0)
    }
}

/// Right-hand stacked KPI rows paired with a Hero Ring inside the symmetrical right 50% column.
pub(super) fn draw_hero_kpi_stack(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    items: &[HeroKpi<'_>],
) {
    if items.is_empty() || rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let count = items.len();
    let total_h = rect.bottom - rect.top;
    let hc = crate::theme::system_high_contrast();
    let row_h = (total_h / count as f32).min(31.0);
    let block_h = row_h * count as f32;
    let start_y = rect.top + (total_h - block_h) * 0.5;

    for (i, item) in items.iter().enumerate() {
        let ry = start_y + i as f32 * row_h;
        let dot_cy = ry + row_h * 0.5;
        let bar = D2D_RECT_F {
            left: rect.left,
            top: dot_cy - 8.0,
            right: rect.left + 3.0,
            bottom: dot_cy + 8.0,
        };
        let col = if hc {
            hex_color(pal.ink)
        } else {
            checked_mark(item.accent, surface(pal), pal.ink)
        };
        if let Ok(b) = gfx.brush(col) {
            unsafe {
                gfx.dc_target.FillRoundedRectangle(&round_rect(bar, 1.5), &b);
            }
        }
        let text_x = rect.left + 10.0;
        let val_color = item.value_ink.map(hex_color).unwrap_or_else(|| hex_color(pal.ink));
        let value_top = if item.caption.is_empty() { dot_cy - 8.25 } else { ry };
        draw_label_tabular(
            gfx,
            family,
            &item.value,
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F {
                left: text_x,
                top: value_top,
                right: rect.right,
                bottom: value_top + 16.5,
            },
            val_color,
        );
        draw_label(
            gfx,
            family,
            item.caption,
            10.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F {
                left: text_x,
                top: ry + 15.0,
                right: rect.right,
                bottom: ry + row_h,
            },
            hex_color(pal.muted),
        );
    }
}

/// Dual big speed hero row (Network Upload/Download or fallback Disk Read/Write).
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_dual_speed_hero(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    left_label: &str,
    left_val: &str,
    left_color: D2D1_COLOR_F,
    right_label: &str,
    right_val: &str,
    right_color: D2D1_COLOR_F,
) {
    let mid_x = (rect.left + rect.right) * 0.5;
    if let Ok(line) = gfx.brush(hex_color(pal.line)) {
        unsafe {
            gfx.dc_target.DrawLine(
                D2D_POINT_2F { x: mid_x, y: rect.top + 8.0 },
                D2D_POINT_2F { x: mid_x, y: rect.bottom - 8.0 },
                &line,
                1.0,
                None,
            );
        }
    }
    let hc = crate::theme::system_high_contrast();
    let half_w = (mid_x - rect.left - 6.0).max(20.0);
    let val_size = if half_w < 110.0 * gfx.ui_font_scale { 15.5 } else { 18.5 };
    for (left_x, right_x, label, val, col) in [
        (rect.left, mid_x - 6.0, left_label, left_val, left_color),
        (mid_x + 6.0, rect.right, right_label, right_val, right_color),
    ] {
        let mark = if hc {
            hex_color(pal.ink)
        } else {
            checked_mark(col, surface(pal), pal.ink)
        };
        draw_label_tabular(
            gfx,
            family,
            val,
            val_size,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            D2D_RECT_F {
                left: left_x,
                top: rect.top + 2.0,
                right: right_x,
                bottom: rect.top + 30.0,
            },
            crate::ui::meter::chart_label_ink(mark, hex_color(surface(pal))),
        );
        // Dot + caption centered below
        let lw = measure_ui_text(gfx, family, label, 11.5, DWRITE_FONT_WEIGHT_NORMAL, 18.0);
        let group_w = lw + 12.0;
        let gx = left_x + ((right_x - left_x) - group_w).max(0.0) * 0.5;
        let cap_y = rect.top + 30.0;
        chart_dot(gfx, D2D_POINT_2F { x: gx + 3.5, y: cap_y + 9.0 }, 3.5, mark);
        draw_label(
            gfx,
            family,
            label,
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F {
                left: gx + 11.0,
                top: cap_y,
                right: right_x,
                bottom: rect.bottom,
            },
            hex_color(pal.muted),
        );
    }
}

/// The plot and its tooltip share the same sample range and reduced values.
#[derive(Clone, Default)]
pub(super) struct HistoryBar {
    pub range: std::ops::Range<usize>,
    pub first: Option<f64>,
    pub second: Option<f64>,
    pub span_ms: Option<(i64, i64)>,
}

pub(super) fn timed_bars(
    query: &SeriesQuery,
    summarize: impl Fn(&[HistoryPoint]) -> (Option<f64>, Option<f64>),
) -> Vec<HistoryBar> {
    let duration = query.window_secs as i64 * 1000;
    let steps = (duration / query.sample_ms).clamp(1, MAX_BAR_COLS as i64 - 1);
    let step_ms = duration / steps;
    // Anchor boundaries to the clock: only the two edge buckets can change between ticks.
    let newest = query.now_ms.div_euclid(step_ms) * step_ms;
    let mut left = query.now_ms - duration;
    let mut start = 0;
    (0..=steps).map(|i| {
        let right = if i == steps { query.now_ms } else { newest - (steps - i - 1) * step_ms };
        let end = if i == steps { query.points.len() } else {
            start + query.points[start..].partition_point(|p| p.ts < right)
        };
        let (first, second) = summarize(&query.points[start..end]);
        let bar = HistoryBar { range: start..end, first, second, span_ms: Some((left, right)) };
        left = right;
        start = end;
        bar
    }).collect()
}

pub(super) fn throughput_bars(
    query: &SeriesQuery,
    peaks: impl Fn(&HistoryPoint) -> (Option<f64>, Option<f64>),
) -> Vec<HistoryBar> {
    timed_bars(query, |points| {
        let mut first = None;
        let mut second = None;
        for (a, b) in points.iter().map(&peaks) {
            first = observed_peak(first.into_iter().chain(a));
            second = observed_peak(second.into_iter().chain(b));
        }
        (first, second)
    })
}

/// Power readings arrive on events as well as ticks. Give each recorded reading one fixed slot.
pub(super) fn sample_bars(
    capacity: usize,
    samples: impl ExactSizeIterator<Item = (i64, Option<f64>, Option<f64>)>,
) -> Vec<HistoryBar> {
    let mut bars = Vec::with_capacity(capacity);
    bars.resize_with(capacity - samples.len(), HistoryBar::default);
    bars.extend(samples.enumerate().map(|(i, (ts, first, second))| HistoryBar {
        range: i..i + 1, first, second, span_ms: Some((ts, ts)),
    }));
    bars
}

#[derive(Default)]
pub(super) struct BarMotion {
    newest: Option<i64>,
    oldest: Option<HistoryBar>,
    leaving: Option<HistoryBar>,
    started: Option<Instant>,
}

impl BarMotion {
    pub(super) fn running(&self) -> bool {
        self.started.is_some()
    }

    fn advance(&mut self, bars: &[HistoryBar], now: Instant) -> f32 {
        let mut tail = bars.iter().rev().map(|b| b.span_ms.map(|span| span.0));
        let newest = tail.next().flatten();
        if self.newest != newest {
            // Only animate a single new column, not the first paint or a long recording gap.
            let adjacent = self.newest.is_some() && tail.next().flatten() == self.newest;
            self.started = adjacent.then_some(now);
            self.leaving = if adjacent { self.oldest.take() } else { None };
            self.newest = newest;
        }
        self.oldest = bars.first().cloned();
        let Some(start) = self.started else { return 0.0 };
        let t = now.saturating_duration_since(start).as_secs_f32() / 0.28;
        if t >= 1.0 {
            self.started = None;
            self.leaving = None;
            return 0.0;
        }
        1.0 - t * t * (3.0 - 2.0 * t)
    }
}

struct BarGrid<'a> {
    origin: f32,
    step: f32,
    width: f32,
    selected: Option<usize>,
    leaving: Option<&'a HistoryBar>,
}

impl<'a> BarGrid<'a> {
    fn new(rect: D2D_RECT_F, bars: &[HistoryBar], charts: &'a mut ChartInput<'_>) -> Option<Self> {
        let first = bars.iter().position(|bar| bar.first.is_some() || bar.second.is_some())?;
        let step = (rect.right - rect.left) / bars.len() as f32;
        let gap = if step >= 6.0 { 2.0 } else if step >= 3.5 { 1.2 } else { 0.8 };
        let width = (step - gap).max(1.5);
        // The empty space before recording started isn't a keyboard or hover target.
        let active = D2D_RECT_F { left: rect.left + first as f32 * step, ..rect };
        let (pointer, cursor) = charts.select(active, bars.len() - first);
        let selected = cursor.map(|i| first + i).or_else(|| {
            pointer.map(|x| (((x - rect.left) / step) as usize).clamp(first, bars.len() - 1))
        });
        let (shift, leaving) = match charts.motion.as_mut() {
            Some((motion, now)) => {
                let shift = motion.advance(bars, *now);
                (shift, motion.leaving.as_ref())
            }
            None => (0.0, None),
        };
        let origin = rect.left + shift * step + gap * 0.5;
        Some(Self { origin, step, width, selected, leaving })
    }

    fn columns(&self, bars: &'a [HistoryBar]) -> impl Iterator<Item = (f32, bool, &'a HistoryBar)> + '_ {
        let exiting = self.leaving.map(|bar| (self.origin - self.step, false, bar));
        exiting.into_iter().chain(bars.iter().enumerate().map(|(i, bar)| {
            (self.origin + i as f32 * self.step, self.selected == Some(i), bar)
        }))
    }
}

fn history_mark(pal: &Palette, color: D2D1_COLOR_F, fallback: &str) -> D2D1_COLOR_F {
    let color = checked_mark(color, surface(pal), fallback);
    let bg = hex_color(surface(pal));
    // A hand-picked color may only meet the contrast threshold at full opacity.
    let visible = crate::ui::meter::blend(bg, color, pal.history_opacity);
    if rgb_contrast(visible, bg) >= 3.0 {
        D2D1_COLOR_F { a: pal.history_opacity, ..color }
    } else {
        color
    }
}

/// iStat-style vertical bar chart (single-series or stacked dual-series).
/// Replaces all line charts for CPU, Memory, GPU, and Power.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_bar_history(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    bars: &[HistoryBar],
    max_val: f64,
    bottom_color: D2D1_COLOR_F,
    top_color: D2D1_COLOR_F,
    hover_label: impl Fn(&HistoryBar) -> String,
    charts: &mut ChartInput<'_>,
    stacked: bool,
) {
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let Some(grid) = BarGrid::new(rect, bars, charts) else {
        draw_label(gfx, family, "暂无历史数据", 11.5, DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER, rect, hex_color(pal.muted));
        return;
    };
    let bar_w = grid.width;
    let bottom_y = rect.bottom - 1.0;
    let plot_h = (bottom_y - rect.top - 2.0).max(4.0);
    let span = max_val.max(0.001);
    let hc = crate::theme::system_high_contrast();

    let c1 = if hc {
        hex_color(pal.ink)
    } else {
        history_mark(pal, bottom_color, pal.ink)
    };
    let c2 = if hc {
        hex_with_alpha(pal.ink, 0.65)
    } else {
        history_mark(pal, top_color, pal.muted)
    };

    // Subtle baseline & midpoint guide
    if let Ok(line) = gfx.brush(hex_with_alpha(pal.line, if hc { 1.0 } else { 0.65 })) {
        unsafe {
            gfx.dc_target.DrawLine(
                D2D_POINT_2F { x: rect.left, y: bottom_y },
                D2D_POINT_2F { x: rect.right, y: bottom_y },
                &line,
                1.0,
                None,
            );
        }
    }

    let b1 = gfx.brush(c1).ok();
    let b2 = gfx.brush(c2).ok();
    let hi_b = gfx.brush(hex_with_alpha(pal.ink, if hc { 0.25 } else { 0.08 })).ok();
    let rad = (bar_w * 0.35).min(2.0);

    let mut sel_point = None;

    unsafe { gfx.dc_target.PushAxisAlignedClip(&rect, D2D1_ANTIALIAS_MODE_ALIASED); }
    for (bx, is_sel, bar) in grid.columns(bars) {
        if is_sel {
            if let Some(ref hb) = hi_b {
                unsafe {
                    gfx.dc_target.FillRoundedRectangle(
                        &round_rect(
                            D2D_RECT_F {
                                left: (bx - 1.0).max(rect.left),
                                top: rect.top,
                                right: (bx + bar_w + 1.0).min(rect.right),
                                bottom: bottom_y,
                            },
                            2.0,
                        ),
                        hb,
                    );
                }
            }
        }

        let (v1, v2) = (bar.first, bar.second);
        if v1.is_none() && v2.is_none() {
            if is_sel {
                sel_point = Some((bx + bar_w * 0.5, bottom_y, bar));
            }
            continue;
        }

        let a = v1.unwrap_or(0.0).max(0.0);
        let b = v2.unwrap_or(0.0).max(0.0);
        let h1 = (a / span).clamp(0.0, 1.0) as f32 * plot_h;
        let total = if stacked { a + b } else { a.max(b) };
        let h_total = (total / span).clamp(0.0, 1.0) as f32 * plot_h;
        let h2 = (h_total - h1).max(0.0);

        // Minimum crisp 2 DIP base height for valid non-missing samples
        let draw_h1 = if h1 > 0.0 { h1.max(2.0) } else if h2 == 0.0 { 2.0 } else { 0.0 };
        let top1 = (bottom_y - draw_h1).max(rect.top);
        if draw_h1 > 0.0 {
            if let Some(ref br) = b1 {
                unsafe {
                    gfx.dc_target.FillRoundedRectangle(
                        &round_rect(
                            D2D_RECT_F {
                                left: bx,
                                top: top1,
                                right: bx + bar_w,
                                bottom: bottom_y,
                            },
                            if h2 >= 1.0 { 0.8 } else { rad.min(draw_h1 * 0.5) },
                        ),
                        br,
                    );
                }
            }
        }
        let mut bar_top = top1;
        if stacked && h2 >= 1.0 {
            let gap_seg = if draw_h1 >= 3.0 { 0.8 } else { 0.0 };
            let seg_bottom = (top1 - gap_seg).max(rect.top + 1.0);
            let seg_top = (seg_bottom - h2.max(1.8)).max(rect.top);
            bar_top = seg_top;
            if let Some(ref br) = b2 {
                unsafe {
                    gfx.dc_target.FillRoundedRectangle(
                        &round_rect(
                            D2D_RECT_F {
                                left: bx,
                                top: seg_top,
                                right: bx + bar_w,
                                bottom: seg_bottom,
                            },
                            rad.min((seg_bottom - seg_top) * 0.5),
                        ),
                        br,
                    );
                }
            }
        }

        if is_sel {
            sel_point = Some((bx + bar_w * 0.5, bar_top, bar));
        }
    }

    unsafe { gfx.dc_target.PopAxisAlignedClip(); }
    if let Some((px, py, bar)) = sel_point {
        draw_chart_tooltip(gfx, family, pal, rect, px, Some(py), c1, &hover_label(bar));
    }
}

/// iStat-style bidirectional mirrored vertical bar chart (Read/Write or Upload/Download).
/// Upper bars grow UP from the center baseline; lower bars grow DOWN from the center baseline.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_mirrored_bar_history(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    bars: &[HistoryBar],
    up_max: f64,
    down_max: f64,
    up_color: D2D1_COLOR_F,
    down_color: D2D1_COLOR_F,
    hover_label: impl Fn(&HistoryBar) -> String,
    charts: &mut ChartInput<'_>,
) {
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let Some(grid) = BarGrid::new(rect, bars, charts) else {
        draw_label(gfx, family, "暂无历史数据", 11.5, DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER, rect, hex_color(pal.muted));
        return;
    };
    let bar_w = grid.width;
    let mid_y = (rect.top + rect.bottom) * 0.5;
    let half_h = ((rect.bottom - rect.top) * 0.5 - 2.5).max(4.0);
    let up_scale = up_max.max(1024.0);
    let dn_scale = down_max.max(1024.0);
    let hc = crate::theme::system_high_contrast();

    let c_up = if hc {
        hex_color(pal.ink)
    } else {
        history_mark(pal, up_color, pal.ink)
    };
    let c_dn = if hc {
        hex_with_alpha(pal.ink, 0.72)
    } else {
        history_mark(pal, down_color, pal.muted)
    };

    let b_up = gfx.brush(c_up).ok();
    let b_dn = gfx.brush(c_dn).ok();
    let mid_b = gfx.brush(hex_with_alpha(pal.track, if hc { 0.8 } else { 0.95 })).ok();
    let hi_b = gfx.brush(hex_with_alpha(pal.ink, if hc { 0.25 } else { 0.08 })).ok();
    let rad = (bar_w * 0.35).min(2.0);
    let mut sel_point = None;

    unsafe { gfx.dc_target.PushAxisAlignedClip(&rect, D2D1_ANTIALIAS_MODE_ALIASED); }
    for (bx, is_sel, bar) in grid.columns(bars) {
        if is_sel {
            if let Some(ref hb) = hi_b {
                unsafe {
                    gfx.dc_target.FillRoundedRectangle(
                        &round_rect(
                            D2D_RECT_F {
                                left: (bx - 1.0).max(rect.left),
                                top: rect.top,
                                right: (bx + bar_w + 1.0).min(rect.right),
                                bottom: rect.bottom,
                            },
                            2.0,
                        ),
                        hb,
                    );
                }
            }
        }

        if bar.first.is_none() && bar.second.is_none() {
            if is_sel {
                sel_point = Some((bx + bar_w * 0.5, mid_y, bar));
            }
            continue;
        }
        // A baseline tick distinguishes measured zero traffic from a missing interval.
        if let Some(ref mb) = mid_b {
            unsafe {
                gfx.dc_target.FillRoundedRectangle(
                    &round_rect(
                        D2D_RECT_F {
                            left: bx,
                            top: mid_y - 1.0,
                            right: bx + bar_w,
                            bottom: mid_y + 1.0,
                        },
                        0.8,
                    ),
                    mb,
                );
            }
        }

        let vu = bar.first.unwrap_or(0.0);
        let vd = bar.second.unwrap_or(0.0);

        let mut focus_y = mid_y;
        if vu > 1.0 {
            let uh = ((vu / up_scale).clamp(0.0, 1.0) as f32 * half_h).max(2.0);
            let top = (mid_y - 1.5 - uh).max(rect.top);
            focus_y = top;
            if let Some(ref br) = b_up {
                unsafe {
                    gfx.dc_target.FillRoundedRectangle(
                        &round_rect(
                            D2D_RECT_F {
                                left: bx,
                                top,
                                right: bx + bar_w,
                                bottom: mid_y - 1.5,
                            },
                            rad.min(uh * 0.5),
                        ),
                        br,
                    );
                }
            }
        }
        if vd > 1.0 {
            let dh = ((vd / dn_scale).clamp(0.0, 1.0) as f32 * half_h).max(2.0);
            let bot = (mid_y + 1.5 + dh).min(rect.bottom);
            if vu <= 1.0 {
                focus_y = bot;
            }
            if let Some(ref br) = b_dn {
                unsafe {
                    gfx.dc_target.FillRoundedRectangle(
                        &round_rect(
                            D2D_RECT_F {
                                left: bx,
                                top: mid_y + 1.5,
                                right: bx + bar_w,
                                bottom: bot,
                            },
                            rad.min(dh * 0.5),
                        ),
                        br,
                    );
                }
            }
        }

        if is_sel {
            sel_point = Some((bx + bar_w * 0.5, focus_y, bar));
        }
    }

    unsafe { gfx.dc_target.PopAxisAlignedClip(); }
    if let Some((px, py, bar)) = sel_point {
        draw_chart_tooltip(gfx, family, pal, rect, px, Some(py), c_up, &hover_label(bar));
    }
}

/// Clean subtle horizontal proportion bar for process rows, latency rows, and AI model rows.
pub(super) fn draw_inline_bar(
    gfx: &Graphics,
    pal: &Palette,
    rect: D2D_RECT_F,
    fraction: f32,
    color: D2D1_COLOR_F,
) {
    let frac = fraction.clamp(0.0, 1.0);
    let col = if crate::theme::system_high_contrast() {
        hex_color(pal.ink)
    } else {
        checked_mark(color, surface(pal), pal.ink)
    };
    draw_segmented_bar(gfx, rect, hex_color(pal.track), &[(frac, col)]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn power_columns_keep_their_width_and_slide_out_after_the_buffer_fills() {
        let rect = D2D_RECT_F { left: 0.0, right: 336.0, top: 0.0, bottom: 56.0 };
        let mut motion = BarMotion::default();
        let start = Instant::now();
        let mut frame = |samples: std::ops::Range<usize>, ms| {
            let bars = sample_bars(42, samples.map(|i| (i as i64, Some(i as f64), None)));
            let mut charts = Vec::new();
            let mut input = ChartInput {
                motion: Some((&mut motion, start + Duration::from_millis(ms))),
                pointer: None, focused: None, charts: &mut charts,
            };
            let grid = BarGrid::new(rect, &bars, &mut input).unwrap();
            assert_eq!(grid.width, 6.0);
            let mut visible = grid.columns(&bars).filter(|(_, _, bar)| bar.first.is_some());
            let first = visible.next().unwrap();
            (first.0, first.2.first.unwrap())
        };
        assert_eq!(frame(0..1, 0), (329.0, 0.0));
        assert_eq!(frame(0..2, 1000), (329.0, 0.0));
        assert_eq!(frame(0..2, 1140), (325.0, 0.0));
        assert_eq!(frame(0..2, 1280), (321.0, 0.0));
        assert_eq!(frame(0..42, 2000), (1.0, 0.0));
        assert_eq!(frame(1..43, 3000), (1.0, 0.0));
        assert_eq!(frame(1..43, 3140), (-3.0, 0.0));
        assert_eq!(frame(1..43, 3280), (1.0, 1.0));
        assert!(!motion.running());
    }

    #[test]
    fn pointer_and_keyboard_skip_leading_empty_slots() {
        let rect = D2D_RECT_F { left: 0.0, right: 336.0, top: 0.0, bottom: 56.0 };
        let bars = sample_bars(42, [0, 1].into_iter().map(|i| (i, Some(20.0), None)));
        for (pointer, cursor, selected) in [
            (Some((40.0, 20.0)), None, None),
            (Some((322.0, 20.0)), None, Some(40)),
            (Some((334.0, 20.0)), None, Some(41)),
            (None, Some((0, None)), Some(41)),
            (None, Some((0, Some(0))), Some(40)),
        ] {
            let mut charts = Vec::new();
            let mut input = ChartInput { motion: None, pointer, focused: cursor, charts: &mut charts };
            assert_eq!(BarGrid::new(rect, &bars, &mut input).unwrap().selected, selected);
            assert_eq!(charts[0].samples, 2);
        }
    }
}
