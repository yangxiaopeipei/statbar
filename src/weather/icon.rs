use std::f32::consts::PI;

use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D_POINT_2F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Brush, ID2D1Geometry, ID2D1PathGeometry, D2D1_ARC_SEGMENT,
    D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_COMBINE_MODE_EXCLUDE, D2D1_COMBINE_MODE_UNION,
    D2D1_ELLIPSE, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
};

use crate::theme::{hex_color, hex_with_alpha, system_contrast_colors};
use crate::ui::Graphics;

/// Draws a weather icon inside `[x, x + size] x [y, y + size]` (logical DIPs) for popup cards.
#[allow(clippy::too_many_arguments)]
pub fn draw_weather_icon(
    gfx: &Graphics,
    code: i32,
    is_day: i32,
    x: f32,
    y: f32,
    size: f32,
    light_surface: bool,
    color_scheme: i32,
    animate_secs: Option<f32>,
) {
    let contrast_ink = system_contrast_colors().map(|c| hex_color(c.ink));
    draw_icon(
        gfx,
        code,
        is_day,
        x,
        y,
        size,
        light_surface,
        color_scheme,
        contrast_ink,
        animate_secs,
    );
}

/// Draws a weather icon inside `[x, x + size] x [y, y + size]` (logical DIPs) for the taskbar strip.
#[allow(clippy::too_many_arguments)]
pub fn draw_strip_weather_icon(
    gfx: &Graphics,
    code: i32,
    is_day: i32,
    x: f32,
    y: f32,
    size: f32,
    light_surface: bool,
    color_scheme: i32,
    high_contrast_ink: Option<D2D1_COLOR_F>,
    animate_secs: Option<f32>,
) {
    let contrast_ink = high_contrast_ink
        .or_else(|| system_contrast_colors().map(|c| hex_color(c.ink)));
    draw_icon(
        gfx,
        code,
        is_day,
        x,
        y,
        size,
        light_surface,
        color_scheme,
        contrast_ink,
        animate_secs,
    );
}

#[derive(Clone, Copy)]
struct LinePalette {
    sun_ink: D2D1_COLOR_F,
    sun_tint: D2D1_COLOR_F,
    moon_ink: D2D1_COLOR_F,
    moon_tint: D2D1_COLOR_F,
    cloud_ink: D2D1_COLOR_F,
    cloud_tint: D2D1_COLOR_F,
    back_cloud_ink: D2D1_COLOR_F,
    rain_ink: D2D1_COLOR_F,
    snow_ink: D2D1_COLOR_F,
    fog_ink: D2D1_COLOR_F,
}

fn line_palette(
    light: bool,
    scheme: i32,
    contrast_ink: Option<D2D1_COLOR_F>,
) -> LinePalette {
    if let Some(ink) = contrast_ink {
        let clear = D2D1_COLOR_F { a: 0.0, ..ink };
        return LinePalette {
            sun_ink: ink,
            sun_tint: clear,
            moon_ink: ink,
            moon_tint: clear,
            cloud_ink: ink,
            cloud_tint: clear,
            back_cloud_ink: ink,
            rain_ink: ink,
            snow_ink: ink,
            fog_ink: ink,
        };
    }
    let scheme = crate::theme::scheme(scheme);
    let pal = scheme.palette(light);
    // Prism's memory series is yellow; keep the moon distinct from the sun.
    let moon = match (scheme.id, light) {
        (crate::theme::PRISM, true) => "#4E00FF",
        (crate::theme::PRISM, false) => "#B48BFF",
        _ => pal.chart_purple,
    };
    LinePalette {
        sun_ink: hex_color(pal.warning),
        sun_tint: hex_with_alpha(pal.warning, if light { 0.22 } else { 0.20 }),
        moon_ink: hex_color(moon),
        moon_tint: hex_with_alpha(moon, 0.18),
        cloud_ink: hex_color(pal.muted),
        cloud_tint: hex_with_alpha(pal.muted, if light { 0.11 } else { 0.13 }),
        back_cloud_ink: hex_color(pal.dim),
        rain_ink: hex_color(pal.accent),
        snow_ink: hex_color(pal.accent),
        fog_ink: hex_color(pal.dim),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_icon(
    gfx: &Graphics,
    code: i32,
    is_day: i32,
    x: f32,
    y: f32,
    size: f32,
    light_surface: bool,
    color_scheme: i32,
    contrast_ink: Option<D2D1_COLOR_F>,
    animate_secs: Option<f32>,
) {
    if size < 6.0 {
        return;
    }
    let s = size / 32.0;
    let t = animate_secs.filter(|v| v.is_finite()).unwrap_or(0.0);
    let animated = animate_secs.is_some_and(f32::is_finite);
    let pt = |vx: f32, vy: f32| D2D_POINT_2F {
        x: x + vx * s,
        y: y + vy * s,
    };
    let sw = (1.85 * s).max(1.25);
    let pad = (1.1 * s).max(0.8);
    let pal = line_palette(light_surface, color_scheme, contrast_ink);

    let paint_clipped = |fill_geo: Option<&ID2D1Geometry>,
                         stroke_geo: &ID2D1Geometry,
                         mask: Option<&ID2D1Geometry>,
                         tint: Option<D2D1_COLOR_F>,
                         ink: D2D1_COLOR_F,
                         stroke_w: f32| {
        if let (Some(fg), Some(tc)) = (fill_geo, tint.filter(|c| c.a > 0.001)) {
            if let Ok(fb) = gfx.brush(tc) {
                if let Some(m) = mask {
                    if let Some(cut) = exclude_geometry(gfx, fg, m) {
                        unsafe { gfx.dc_target.FillGeometry(&cut, &fb, None) };
                    }
                } else {
                    unsafe { gfx.dc_target.FillGeometry(fg, &fb, None) };
                }
            }
        }
        if let Ok(sb) = gfx.brush(ink) {
            if let Some(m) = mask {
                if let Some(w) = widen_stroke(gfx, stroke_geo, stroke_w) {
                    if let Some(cut) = exclude_geometry(gfx, &w.into(), m) {
                        unsafe { gfx.dc_target.FillGeometry(&cut, &sb, None) };
                    }
                }
            } else {
                unsafe {
                    gfx.dc_target.DrawGeometry(
                        stroke_geo,
                        &sb,
                        stroke_w,
                        Some(&gfx.round_stroke),
                    );
                }
            }
        }
    };

    let draw_sun = |cx: f32, cy: f32, r: f32, r1: f32, r2: f32, mask: Option<&ID2D1Geometry>| {
        if let Ok(eg) = unsafe {
            gfx.d2d.CreateEllipseGeometry(&D2D1_ELLIPSE {
                point: pt(cx, cy),
                radiusX: r * s,
                radiusY: r * s,
            })
        } {
            let g_ref: ID2D1Geometry = eg.into();
            paint_clipped(
                Some(&g_ref),
                &g_ref,
                mask,
                Some(pal.sun_tint),
                pal.sun_ink,
                sw,
            );
        }
        let angle_off = if animated {
            ((t % 6.0) / 6.0) * (PI / 4.0)
        } else {
            0.0
        };
        if let Ok(rays) = unsafe { gfx.d2d.CreatePathGeometry() } {
            if let Ok(sink) = unsafe { rays.Open() } {
                for i in 0..8 {
                    let a = angle_off + i as f32 * PI / 4.0;
                    unsafe {
                        sink.BeginFigure(
                            pt(cx + r1 * a.cos(), cy + r1 * a.sin()),
                            D2D1_FIGURE_BEGIN_HOLLOW,
                        );
                        sink.AddLine(pt(cx + r2 * a.cos(), cy + r2 * a.sin()));
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                }
                if unsafe { sink.Close() }.is_ok() {
                    let g_ref: ID2D1Geometry = rays.into();
                    paint_clipped(
                        None,
                        &g_ref,
                        mask,
                        None,
                        pal.sun_ink,
                        (sw * 0.92).max(1.15),
                    );
                }
            }
        }
    };

    let draw_moon =
        |cx: f32, cy: f32, r1: f32, star: (f32, f32, f32), mask: Option<&ID2D1Geometry>| {
            if let Some(geo) = crescent_geometry(
                gfx,
                x + cx * s,
                y + cy * s,
                r1 * s,
                r1 * 0.56 * s,
                -r1 * 0.44 * s,
                r1 * 0.84 * s,
            ) {
                let g_ref: ID2D1Geometry = geo.into();
                paint_clipped(
                    Some(&g_ref),
                    &g_ref,
                    mask,
                    Some(pal.moon_tint),
                    pal.moon_ink,
                    sw,
                );
            }
            let (sx, sy, sr) = star;
            let star_alpha = if animated && contrast_ink.is_none() {
                0.45 + 0.55 * (0.5 + 0.5 * (t * PI / 1.3).sin())
            } else {
                1.0
            };
            if let Some(st) = sparkle_geometry(gfx, x + sx * s, y + sy * s, sr * s) {
                if let Ok(sb) = gfx.brush(D2D1_COLOR_F {
                    a: pal.sun_ink.a * star_alpha,
                    ..pal.sun_ink
                }) {
                    unsafe { gfx.dc_target.FillGeometry(&st, &sb, None) };
                }
            }
            if size >= 30.0 && code == 0 {
                if let Some(s2) = sparkle_geometry(gfx, x + 26.6 * s, y + 15.6 * s, 1.9 * s) {
                    if let Ok(sb) = gfx.brush(D2D1_COLOR_F {
                        a: pal.sun_ink.a * (0.72 * star_alpha),
                        ..pal.sun_ink
                    }) {
                        unsafe { gfx.dc_target.FillGeometry(&s2, &sb, None) };
                    }
                }
            }
        };

    let draw_cloud =
        |ox: f32, oy: f32, cw: f32, ch: f32, mask: Option<&ID2D1Geometry>, back: bool| {
            if let Some(geo) = cloud_geometry(gfx, x + ox * s, y + oy * s, cw * s, ch * s) {
                let g_ref: ID2D1Geometry = geo.into();
                paint_clipped(
                    Some(&g_ref),
                    &g_ref,
                    mask,
                    Some(if back {
                        D2D1_COLOR_F {
                            a: pal.cloud_tint.a * 0.65,
                            ..pal.cloud_tint
                        }
                    } else {
                        pal.cloud_tint
                    }),
                    if back {
                        pal.back_cloud_ink
                    } else {
                        pal.cloud_ink
                    },
                    if back { (sw * 0.88).max(1.1) } else { sw },
                );
            }
        };

    let sway = if animated {
        0.75 * (t * PI / 2.6).sin()
    } else {
        0.0
    };

    match code {
        0 => {
            if is_day == 1 {
                draw_sun(16.0, 16.0, 5.8, 9.4, 12.8, None);
            } else {
                draw_moon(
                    14.2,
                    16.6,
                    9.6,
                    (24.5, 8.2, if size < 22.0 { 4.2 } else { 3.8 }),
                    None,
                );
            }
        }
        1 => {
            let cx = 2.4 + sway;
            let front = cloud_geometry(gfx, x + cx * s, y + 14.4 * s, 20.2 * s, 12.0 * s);
            let mask = front
                .as_ref()
                .and_then(|g| expand_geometry(gfx, &g.clone().into(), pad))
                .map(ID2D1Geometry::from);
            if is_day == 1 {
                draw_sun(20.0, 11.2, 5.0, 7.8, 10.2, mask.as_ref());
            } else {
                draw_moon(20.0, 11.2, 6.7, (27.0, 6.0, 2.8), mask.as_ref());
            }
            draw_cloud(cx, 14.4, 20.2, 12.0, None, false);
        }
        2 => {
            let cx = 2.2 + sway * 0.7;
            let front = cloud_geometry(gfx, x + cx * s, y + 11.6 * s, 25.2 * s, 14.6 * s);
            let mask = front
                .as_ref()
                .and_then(|g| expand_geometry(gfx, &g.clone().into(), pad))
                .map(ID2D1Geometry::from);
            if is_day == 1 {
                draw_sun(21.6, 11.6, 3.8, 6.0, 7.9, mask.as_ref());
            } else {
                draw_moon(21.6, 11.4, 5.3, (27.4, 6.2, 2.3), mask.as_ref());
            }
            draw_cloud(cx, 11.6, 25.2, 14.6, None, false);
        }
        3 => {
            let cx = 2.4 + sway * 0.5;
            let front = cloud_geometry(gfx, x + cx * s, y + 12.4 * s, 23.6 * s, 13.8 * s);
            let mask = front
                .as_ref()
                .and_then(|g| expand_geometry(gfx, &g.clone().into(), pad))
                .map(ID2D1Geometry::from);
            draw_cloud(9.4 - sway * 0.4, 7.2, 19.6, 11.6, mask.as_ref(), true);
            draw_cloud(cx, 12.4, 23.6, 13.8, None, false);
        }
        45 | 48 => {
            draw_cloud(3.4, 4.4, 24.8, 14.0, None, false);
            let fog_drift = if animated {
                1.0 * (t * PI / 2.2).sin()
            } else {
                0.0
            };
            for (i, &(x1, x2, fy, alpha, dir)) in [
                (5.2, 24.8, 22.0, 0.95, 1.0f32),
                (7.8, 26.8, 25.4, 0.78, -1.0),
                (6.2, 21.4, 28.8, 0.58, 0.7),
            ]
            .iter()
            .enumerate()
            {
                if size < 16.0 && i == 2 {
                    continue;
                }
                let a = if contrast_ink.is_some() { 1.0 } else { alpha };
                if let Ok(b) = gfx.brush(D2D1_COLOR_F { a, ..pal.fog_ink }) {
                    unsafe {
                        gfx.dc_target.DrawLine(
                            pt(x1 + fog_drift * dir, fy),
                            pt(x2 + fog_drift * dir, fy),
                            &b,
                            (sw * 0.92).max(1.15),
                            Some(&gfx.round_stroke),
                        );
                    }
                }
            }
        }
        51..=57 => {
            draw_cloud(3.4, 3.6, 25.0, 14.2, None, false);
            let freezing = code >= 56;
            for (j, &(dx, dy)) in [(9.6, 22.0), (16.2, 24.4), (22.4, 22.0)].iter().enumerate() {
                let fall = if animated {
                    let period = 1.2 + j as f32 * 0.18;
                    -1.2 + 2.8 * ((t % period) / period)
                } else {
                    0.0
                };
                let col = if freezing && j == 1 {
                    pal.snow_ink
                } else {
                    pal.rain_ink
                };
                if let Ok(b) = gfx.brush(col) {
                    unsafe {
                        gfx.dc_target.DrawLine(
                            pt(dx + 0.5, dy + fall),
                            pt(dx - 0.5, dy + 2.4 + fall),
                            &b,
                            sw,
                            Some(&gfx.round_stroke),
                        );
                    }
                }
            }
        }
        61 | 80 => {
            draw_cloud(3.4, 3.6, 25.0, 14.2, None, false);
            if let Ok(b) = gfx.brush(pal.rain_ink) {
                for (j, &(dx, dy)) in [(11.4, 21.4), (19.6, 21.4)].iter().enumerate() {
                    let fall = if animated {
                        let period = 0.95 + j as f32 * 0.16;
                        -1.2 + 3.0 * ((t % period) / period)
                    } else {
                        0.0
                    };
                    unsafe {
                        gfx.dc_target.DrawLine(
                            pt(dx + 0.9, dy + fall),
                            pt(dx - 1.1, dy + 5.6 + fall),
                            &b,
                            sw,
                            Some(&gfx.round_stroke),
                        );
                    }
                }
            }
        }
        63 | 65 | 81 | 82 => {
            draw_cloud(3.4, 3.4, 25.0, 14.0, None, false);
            let heavy = matches!(code, 65 | 81 | 82);
            let drops = if heavy {
                &[(9.0, 20.6, 6.8), (15.8, 21.8, 7.0), (22.4, 20.6, 6.8)][..]
            } else {
                &[(9.4, 21.0, 5.6), (16.0, 22.0, 5.8), (22.2, 21.0, 5.6)]
            };
            if let Ok(b) = gfx.brush(pal.rain_ink) {
                for (j, &(dx, dy, len)) in drops.iter().enumerate() {
                    let fall = if animated {
                        let period = if heavy { 0.80 } else { 0.95 } + j as f32 * 0.13;
                        -1.0 + 2.6 * ((t % period) / period)
                    } else {
                        0.0
                    };
                    unsafe {
                        gfx.dc_target.DrawLine(
                            pt(dx + 1.0, dy + fall),
                            pt(dx - 1.2, dy + len + fall),
                            &b,
                            sw,
                            Some(&gfx.round_stroke),
                        );
                    }
                }
            }
        }
        66 | 67 => {
            draw_cloud(3.4, 3.4, 25.0, 14.0, None, false);
            if let Ok(rb) = gfx.brush(pal.rain_ink) {
                for (j, &(dx, dy)) in [(9.6, 21.0), (22.0, 21.0)].iter().enumerate() {
                    let fall = if animated {
                        let period = 1.0 + j as f32 * 0.16;
                        -1.0 + 2.6 * ((t % period) / period)
                    } else {
                        0.0
                    };
                    unsafe {
                        gfx.dc_target.DrawLine(
                            pt(dx + 0.9, dy + fall),
                            pt(dx - 1.0, dy + 5.6 + fall),
                            &rb,
                            sw,
                            Some(&gfx.round_stroke),
                        );
                    }
                }
            }
            if let Ok(sb) = gfx.brush(pal.snow_ink) {
                let bi: ID2D1Brush = sb.into();
                let fall = if animated {
                    -0.8 + 2.2 * ((t % 1.4) / 1.4)
                } else {
                    0.0
                };
                draw_snowflake(
                    gfx,
                    x + 15.8 * s,
                    y + (25.4 + fall) * s,
                    2.8 * s,
                    (1.25 * s).max(0.95),
                    &bi,
                );
            }
        }
        71..=77 | 85 | 86 => {
            draw_cloud(3.4, 3.6, 25.0, 14.2, None, false);
            if let Ok(b) = gfx.brush(pal.snow_ink) {
                let bi: ID2D1Brush = b.into();
                let (flakes, fsw): (&[(f32, f32, f32)], f32) = if size < 20.0 {
                    (&[(10.6, 24.4, 3.3), (21.2, 24.4, 3.3)], (1.05 * s).max(0.85))
                } else {
                    (
                        &[(9.4, 23.2, 2.7), (16.2, 27.0, 2.7), (22.8, 23.2, 2.7)],
                        (1.3 * s).max(0.95),
                    )
                };
                for (j, &(fx, fy, fr)) in flakes.iter().enumerate() {
                    let fall = if animated {
                        let period = 1.7 + j as f32 * 0.2;
                        -1.0 + 2.2 * ((t % period) / period)
                    } else {
                        0.0
                    };
                    draw_snowflake(gfx, x + fx * s, y + (fy + fall) * s, fr * s, fsw, &bi);
                }
            }
        }
        95 | 96 | 99 => {
            let bolt = bolt_geometry(gfx, x, y, s);
            let mask = bolt
                .as_ref()
                .and_then(|g| expand_geometry(gfx, &g.clone().into(), pad * 0.72))
                .map(ID2D1Geometry::from);
            draw_cloud(3.4, 3.2, 25.0, 13.8, mask.as_ref(), false);
            if size >= 22.0 {
                if code == 95 {
                    if let Ok(rb) = gfx.brush(pal.rain_ink) {
                        for (j, &(dx, dy)) in [(8.6, 21.8), (23.4, 21.8)].iter().enumerate() {
                            let fall = if animated {
                                let period = 0.85 + j as f32 * 0.18;
                                -1.0 + 2.4 * ((t % period) / period)
                            } else {
                                0.0
                            };
                            unsafe {
                                gfx.dc_target.DrawLine(
                                    pt(dx + 0.7, dy + fall),
                                    pt(dx - 0.8, dy + 4.0 + fall),
                                    &rb,
                                    (sw * 0.88).max(1.05),
                                    Some(&gfx.round_stroke),
                                );
                            }
                        }
                    }
                } else if let Ok(hb) = gfx.brush(pal.snow_ink) {
                    for (j, &(dx, dy)) in [(8.8, 23.4), (23.2, 23.4)].iter().enumerate() {
                        let fall = if animated {
                            let period = 0.9 + j as f32 * 0.16;
                            -1.0 + 2.4 * ((t % period) / period)
                        } else {
                            0.0
                        };
                        let ell = D2D1_ELLIPSE {
                            point: pt(dx, dy + fall),
                            radiusX: (1.5 * s).max(1.0),
                            radiusY: (1.5 * s).max(1.0),
                        };
                        unsafe { gfx.dc_target.FillEllipse(&ell, &hb) };
                    }
                }
            }
            if let Some(bg) = bolt {
                let bolt_alpha = if animated && contrast_ink.is_none() {
                    0.55 + 0.45 * (0.5 + 0.5 * (t * PI / 0.9).sin())
                } else {
                    1.0
                };
                let g_ref: ID2D1Geometry = bg.into();
                paint_clipped(
                    Some(&g_ref),
                    &g_ref,
                    None,
                    Some(D2D1_COLOR_F {
                        a: pal.sun_tint.a * bolt_alpha,
                        ..pal.sun_tint
                    }),
                    D2D1_COLOR_F {
                        a: pal.sun_ink.a * bolt_alpha,
                        ..pal.sun_ink
                    },
                    (sw * 0.82).max(1.1),
                );
            }
        }
        _ => {
            // Unknown weather code: calm question glyph inside subtle circle
            if let Ok(sb) = gfx.brush(pal.cloud_ink) {
                if let Ok(geo) = unsafe { gfx.d2d.CreatePathGeometry() } {
                    if let Ok(sink) = unsafe { geo.Open() } {
                        unsafe {
                            sink.BeginFigure(pt(12.2, 12.2), D2D1_FIGURE_BEGIN_HOLLOW);
                            sink.AddArc(&D2D1_ARC_SEGMENT {
                                point: pt(19.8, 12.6),
                                size: D2D_SIZE_F {
                                    width: 3.9 * s,
                                    height: 3.9 * s,
                                },
                                rotationAngle: 0.0,
                                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                arcSize: D2D1_ARC_SIZE_LARGE,
                            });
                            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                                point1: pt(19.6, 15.8),
                                point2: pt(16.0, 16.0),
                                point3: pt(16.0, 19.2),
                            });
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                            if sink.Close().is_ok() {
                                gfx.dc_target.DrawGeometry(
                                    &geo,
                                    &sb,
                                    sw,
                                    Some(&gfx.round_stroke),
                                );
                            }
                        }
                    }
                }
                let dot = D2D1_ELLIPSE {
                    point: pt(16.0, 23.6),
                    radiusX: (1.35 * s).max(1.0),
                    radiusY: (1.35 * s).max(1.0),
                };
                unsafe { gfx.dc_target.FillEllipse(&dot, &sb) };
            }
        }
    }
}

// ============================================================================
// Direct2D geometric primitives for Option B minimalist duotone line icons
// ============================================================================
fn cloud_geometry(
    gfx: &Graphics,
    ox: f32,
    oy: f32,
    cw: f32,
    ch: f32,
) -> Option<ID2D1PathGeometry> {
    let sx = cw / 26.0;
    let sy = ch / 15.0;
    let p = |vx: f32, vy: f32| D2D_POINT_2F {
        x: ox + vx * sx,
        y: oy + vy * sy,
    };
    let geo = unsafe { gfx.d2d.CreatePathGeometry().ok()? };
    let sink = unsafe { geo.Open().ok()? };
    unsafe {
        sink.BeginFigure(p(5.8, 15.0), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: p(1.6, 15.0),
            point2: p(0.2, 11.4),
            point3: p(1.5, 8.2),
        });
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: p(2.4, 6.0),
            point2: p(4.8, 5.2),
            point3: p(6.8, 5.6),
        });
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: p(7.5, 1.4),
            point2: p(11.4, -0.3),
            point3: p(15.2, 0.5),
        });
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: p(18.5, 1.2),
            point2: p(20.4, 3.6),
            point3: p(20.6, 6.1),
        });
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: p(23.7, 6.0),
            point2: p(26.0, 8.2),
            point3: p(25.9, 11.1),
        });
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: p(25.8, 13.5),
            point2: p(23.7, 15.0),
            point3: p(20.8, 15.0),
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close().ok()?;
    }
    Some(geo)
}

fn crescent_geometry(
    gfx: &Graphics,
    cx: f32,
    cy: f32,
    r1: f32,
    dx: f32,
    dy: f32,
    r2: f32,
) -> Option<ID2D1PathGeometry> {
    let d = dx.hypot(dy);
    if d <= (r1 - r2).abs() || d >= r1 + r2 {
        return None;
    }
    let a = (r1 * r1 - r2 * r2 + d * d) / (2.0 * d);
    let h = (r1 * r1 - a * a).max(0.0).sqrt();
    let mx = cx + a * dx / d;
    let my = cy + a * dy / d;
    let ux = -dy / d;
    let uy = dx / d;
    let pa = D2D_POINT_2F {
        x: mx + h * ux,
        y: my + h * uy,
    };
    let pb = D2D_POINT_2F {
        x: mx - h * ux,
        y: my - h * uy,
    };
    let geo = unsafe { gfx.d2d.CreatePathGeometry().ok()? };
    let sink = unsafe { geo.Open().ok()? };
    unsafe {
        sink.BeginFigure(pa, D2D1_FIGURE_BEGIN_FILLED);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: pb,
            size: D2D_SIZE_F {
                width: r1,
                height: r1,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if a >= 0.0 {
                D2D1_ARC_SIZE_LARGE
            } else {
                D2D1_ARC_SIZE_SMALL
            },
        });
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: pa,
            size: D2D_SIZE_F {
                width: r2,
                height: r2,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close().ok()?;
    }
    Some(geo)
}

fn sparkle_geometry(gfx: &Graphics, cx: f32, cy: f32, r: f32) -> Option<ID2D1PathGeometry> {
    let q = r * 0.28;
    let geo = unsafe { gfx.d2d.CreatePathGeometry().ok()? };
    let sink = unsafe { geo.Open().ok()? };
    unsafe {
        sink.BeginFigure(D2D_POINT_2F { x: cx, y: cy - r }, D2D1_FIGURE_BEGIN_FILLED);
        for &(c1x, c1y, c2x, c2y, ex, ey) in &[
            (cx, cy - q, cx + q, cy, cx + r, cy),
            (cx + q, cy, cx, cy + q, cx, cy + r),
            (cx, cy + q, cx - q, cy, cx - r, cy),
            (cx - q, cy, cx, cy - q, cx, cy - r),
        ] {
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: c1x, y: c1y },
                point2: D2D_POINT_2F { x: c2x, y: c2y },
                point3: D2D_POINT_2F { x: ex, y: ey },
            });
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close().ok()?;
    }
    Some(geo)
}

fn bolt_geometry(gfx: &Graphics, x: f32, y: f32, s: f32) -> Option<ID2D1PathGeometry> {
    let pt = |vx: f32, vy: f32| D2D_POINT_2F {
        x: x + vx * s,
        y: y + vy * s,
    };
    let geo = unsafe { gfx.d2d.CreatePathGeometry().ok()? };
    let sink = unsafe { geo.Open().ok()? };
    unsafe {
        sink.BeginFigure(pt(16.6, 15.2), D2D1_FIGURE_BEGIN_FILLED);
        for &(px, py) in &[
            (11.8, 22.8),
            (15.7, 22.8),
            (13.8, 29.8),
            (21.4, 20.5),
            (17.3, 20.5),
            (19.6, 15.2),
        ] {
            sink.AddLine(pt(px, py));
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close().ok()?;
    }
    Some(geo)
}

fn expand_geometry(gfx: &Graphics, base: &ID2D1Geometry, pad: f32) -> Option<ID2D1PathGeometry> {
    let widened = unsafe { gfx.d2d.CreatePathGeometry().ok()? };
    let wsink = unsafe { widened.Open().ok()? };
    unsafe {
        base.Widen(pad * 2.0, Some(&gfx.round_stroke), None, 0.25, &wsink)
            .ok()?;
        wsink.Close().ok()?;
    }
    let out = unsafe { gfx.d2d.CreatePathGeometry().ok()? };
    let osink = unsafe { out.Open().ok()? };
    unsafe {
        base.CombineWithGeometry(&widened, D2D1_COMBINE_MODE_UNION, None, 0.25, &osink)
            .ok()?;
        osink.Close().ok()?;
    }
    Some(out)
}

fn exclude_geometry(
    gfx: &Graphics,
    subject: &ID2D1Geometry,
    mask: &ID2D1Geometry,
) -> Option<ID2D1PathGeometry> {
    let out = unsafe { gfx.d2d.CreatePathGeometry().ok()? };
    let sink = unsafe { out.Open().ok()? };
    unsafe {
        subject
            .CombineWithGeometry(mask, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &sink)
            .ok()?;
        sink.Close().ok()?;
    }
    Some(out)
}

fn widen_stroke(gfx: &Graphics, geo: &ID2D1Geometry, stroke_w: f32) -> Option<ID2D1PathGeometry> {
    let out = unsafe { gfx.d2d.CreatePathGeometry().ok()? };
    let sink = unsafe { out.Open().ok()? };
    unsafe {
        geo.Widen(stroke_w, Some(&gfx.round_stroke), None, 0.25, &sink)
            .ok()?;
        sink.Close().ok()?;
    }
    Some(out)
}

fn draw_snowflake(gfx: &Graphics, cx: f32, cy: f32, r: f32, sw: f32, brush: &ID2D1Brush) {
    for k in 0..3 {
        let a = k as f32 * PI / 3.0 - PI / 2.0;
        let dx = r * a.cos();
        let dy = r * a.sin();
        unsafe {
            gfx.dc_target.DrawLine(
                D2D_POINT_2F {
                    x: cx - dx,
                    y: cy - dy,
                },
                D2D_POINT_2F {
                    x: cx + dx,
                    y: cy + dy,
                },
                brush,
                sw,
                Some(&gfx.round_stroke),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{rgb_contrast, SCHEMES};

    #[test]
    fn weather_palettes_meet_graphic_contrast() {
        for choice in &SCHEMES {
            let scheme = choice.id;
            for light in [true, false] {
                let pal = choice.palette(light);
                let p = line_palette(light, scheme, None);
                for fg in [
                    p.sun_ink,
                    p.moon_ink,
                    p.cloud_ink,
                    p.back_cloud_ink,
                    p.rain_ink,
                    p.snow_ink,
                    p.fog_ink,
                ] {
                    for bg in [pal.card, pal.preview_bg] {
                        assert!(
                            rgb_contrast(fg, hex_color(bg)) >= 3.0,
                            "line light={light} scheme={scheme} on {bg}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn direct2d_renders_all_weather_modes_cleanly() {
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
            BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HGDIOBJ,
        };
        let gfx = Graphics::new().expect("Graphics");
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        assert!(!dc.0.is_null());
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 128,
                biHeight: -128,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bmp =
            unsafe { CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }.unwrap();
        let old = unsafe { SelectObject(dc, HGDIOBJ(bmp.0)) };

        gfx.paint_dc_buffered(dc, 128, 128, 96.0, |g, _, _| {
            for &code in &[0, 1, 2, 3, 45, 51, 56, 61, 63, 65, 66, 71, 95, 96, 999] {
                draw_weather_icon(g, code, 1, 0.0, 0.0, 56.0, true, 0, Some(0.8));
                draw_strip_weather_icon(g, code, 0, 64.0, 0.0, 18.0, false, SCHEMES[1].id, None, Some(0.8));
                draw_strip_weather_icon(
                    g,
                    code,
                    1,
                    64.0,
                    64.0,
                    18.0,
                    true,
                    0,
                    Some(hex_color("#000000")),
                    None,
                );
            }
        })
        .unwrap();
        unsafe {
            SelectObject(dc, old);
            let _ = DeleteObject(HGDIOBJ(bmp.0));
            let _ = DeleteDC(dc);
        }
    }
}
