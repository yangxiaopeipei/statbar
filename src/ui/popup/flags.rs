use super::*;
use std::mem::ManuallyDrop;
use windows::core::Interface;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED};
use windows::Win32::Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_LAYER_PARAMETERS};

/// Draws a crisp 3:2 vector flag icon for common ISO 3166-1 alpha-2 country/region codes.
/// Returns `false` when the code is not built in (or in high-contrast mode) so the caller can
/// fall back to a text badge.
pub(super) fn draw_flag(
    gfx: &Graphics,
    code: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    pal: &Palette,
) -> bool {
    if crate::theme::system_high_contrast() || w <= 2.0 || h <= 2.0 {
        return false;
    }
    let dc = &gfx.dc_target;
    let (mut dpi_x, mut dpi_y) = (96.0, 96.0);
    unsafe { dc.GetDpi(&mut dpi_x, &mut dpi_y) };
    let snap = |v: f32, dpi: f32| (v * dpi / 96.0).round() * 96.0 / dpi;
    let r = D2D_RECT_F {
        left: snap(x, dpi_x),
        top: snap(y, dpi_y),
        right: snap(x + w, dpi_x),
        bottom: snap(y + h, dpi_y),
    };
    let (x, y) = (r.left, r.top);
    let (w, h) = (r.right - x, r.bottom - y);
    let fill = |rx: f32, ry: f32, rw: f32, rh: f32, hex: &str| {
        if let Ok(b) = gfx.brush(hex_color(hex)) {
            unsafe {
                dc.FillRectangle(
                    &D2D_RECT_F {
                        left: snap(x + rx * w, dpi_x),
                        top: snap(y + ry * h, dpi_y),
                        right: snap(x + (rx + rw) * w, dpi_x),
                        bottom: snap(y + (ry + rh) * h, dpi_y),
                    },
                    &b,
                );
            }
        }
    };
    let dot = |cx: f32, cy: f32, rx: f32, ry: f32, hex: &str| {
        if let Ok(b) = gfx.brush(hex_color(hex)) {
            unsafe {
                dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F {
                            x: x + cx * w,
                            y: y + cy * h,
                        },
                        radiusX: rx * w,
                        radiusY: ry * h,
                    },
                    &b,
                );
            }
        }
    };
    let line = |x1: f32, y1: f32, x2: f32, y2: f32, stroke: f32, hex: &str| {
        if let Ok(b) = gfx.brush(hex_color(hex)) {
            unsafe {
                dc.DrawLine(
                    D2D_POINT_2F {
                        x: x + x1 * w,
                        y: y + y1 * h,
                    },
                    D2D_POINT_2F {
                        x: x + x2 * w,
                        y: y + y2 * h,
                    },
                    &b,
                    stroke,
                    None,
                );
            }
        }
    };
    let star = |cx: f32, cy: f32, outer: f32, hex: &str| {
        let Ok(geo) = (unsafe { gfx.d2d.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else {
            return;
        };
        let px = x + cx * w;
        let py = y + cy * h;
        let inner = outer * 0.40;
        let pt = |i: usize| -> D2D_POINT_2F {
            let rad = (i as f32 * 36.0 - 90.0).to_radians();
            let rad_len = if i % 2 == 0 { outer } else { inner };
            D2D_POINT_2F {
                x: px + rad.cos() * rad_len,
                y: py + rad.sin() * rad_len,
            }
        };
        unsafe {
            sink.BeginFigure(pt(0), D2D1_FIGURE_BEGIN_FILLED);
            for i in 1..10 {
                sink.AddLine(pt(i));
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                if let Ok(b) = gfx.brush(hex_color(hex)) {
                    dc.FillGeometry(&geo, &b, None);
                }
            }
        }
    };

    let supported = matches!(
        code,
        "CN" | "US"
            | "HK"
            | "TW"
            | "MO"
            | "JP"
            | "KR"
            | "SG"
            | "GB"
            | "DE"
            | "FR"
            | "IT"
            | "NL"
            | "RU"
            | "CA"
            | "AU"
            | "CH"
            | "SE"
            | "PL"
            | "IN"
            | "TH"
            | "VN"
            | "MY"
            | "UA"
            | "BR"
            | "TR"
            | "ID"
            | "ES"
    );
    if !supported {
        return false;
    }

    let shape = round_rect(r, 2.0);
    let Ok(mask) = (unsafe { gfx.d2d.CreateRoundedRectangleGeometry(&shape) }) else {
        return false;
    };
    let (Ok(mask), Ok(layer)) = (mask.cast(), unsafe { dc.CreateLayer(None) }) else {
        return false;
    };
    let clip = D2D1_LAYER_PARAMETERS {
        contentBounds: r,
        geometricMask: ManuallyDrop::new(Some(mask)),
        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        maskTransform: Matrix3x2 { M11: 1.0, M22: 1.0, ..Default::default() },
        opacity: 1.0,
        ..Default::default()
    };
    unsafe { dc.PushLayer(&clip, &layer) };

    match code {
        "CN" => {
            fill(0.0, 0.0, 1.0, 1.0, "#DE2910");
            star(0.20, 0.30, h * 0.19, "#FFDE00");
            for (sx, sy) in [(0.36, 0.13), (0.43, 0.22), (0.43, 0.35), (0.36, 0.45)] {
                star(sx, sy, h * 0.072, "#FFDE00");
            }
        }
        "US" => {
            fill(0.0, 0.0, 1.0, 1.0, "#FFFFFF");
            for i in 0..7 {
                fill(0.0, i as f32 * (2.0 / 13.0), 1.0, 1.0 / 13.0, "#B22234");
            }
            fill(0.0, 0.0, 0.44, 7.0 / 13.0, "#3C3B6E");
            for row in 0..3 {
                for col in 0..4 {
                    dot(
                        0.075 + col as f32 * 0.095,
                        0.11 + row as f32 * 0.145,
                        0.017,
                        0.025,
                        "#FFFFFF",
                    );
                }
            }
        }
        "HK" => {
            fill(0.0, 0.0, 1.0, 1.0, "#DE2910");
            for i in 0..5 {
                let a = (i as f32 * 72.0 - 90.0).to_radians();
                dot(
                    0.50 + a.cos() * 0.14,
                    0.50 + a.sin() * 0.20,
                    0.068,
                    0.105,
                    "#FFFFFF",
                );
            }
            dot(0.50, 0.50, 0.04, 0.06, "#DE2910");
        }
        "TW" => {
            fill(0.0, 0.0, 1.0, 1.0, "#FE0000");
            fill(0.0, 0.0, 0.50, 0.50, "#000095");
            dot(0.25, 0.25, 0.10, 0.15, "#FFFFFF");
        }
        "MO" => {
            fill(0.0, 0.0, 1.0, 1.0, "#00785E");
            dot(0.50, 0.55, 0.17, 0.13, "#FFFFFF");
            dot(0.50, 0.46, 0.07, 0.13, "#FFFFFF");
            star(0.50, 0.23, h * 0.10, "#FFDE00");
        }
        "JP" => {
            fill(0.0, 0.0, 1.0, 1.0, "#FFFFFF");
            dot(0.50, 0.50, 0.19, 0.29, "#BC002D");
        }
        "KR" => {
            fill(0.0, 0.0, 1.0, 1.0, "#FFFFFF");
            dot(0.50, 0.50, 0.15, 0.23, "#C60C30");
            // Lower blue half approximation.
            unsafe {
                dc.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: x,
                        top: y + h * 0.50,
                        right: x + w,
                        bottom: y + h,
                    },
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
            }
            dot(0.50, 0.50, 0.15, 0.23, "#003478");
            unsafe {
                dc.PopAxisAlignedClip();
            }
            for (x1, y1, x2, y2) in [
                (0.16, 0.28, 0.26, 0.15),
                (0.74, 0.15, 0.84, 0.28),
                (0.16, 0.72, 0.26, 0.85),
                (0.74, 0.85, 0.84, 0.72),
            ] {
                line(x1, y1, x2, y2, 1.1, "#111111");
            }
        }
        "SG" => {
            fill(0.0, 0.0, 1.0, 0.50, "#EF3340");
            fill(0.0, 0.50, 1.0, 0.50, "#FFFFFF");
            dot(0.22, 0.25, 0.10, 0.15, "#FFFFFF");
            dot(0.26, 0.25, 0.088, 0.132, "#EF3340");
            for (sx, sy) in [(0.34, 0.16), (0.39, 0.25), (0.34, 0.34)] {
                dot(sx, sy, 0.022, 0.032, "#FFFFFF");
            }
        }
        "GB" => {
            fill(0.0, 0.0, 1.0, 1.0, "#012169");
            line(0.0, 0.0, 1.0, 1.0, 2.3, "#FFFFFF");
            line(1.0, 0.0, 0.0, 1.0, 2.3, "#FFFFFF");
            line(0.0, 0.0, 1.0, 1.0, 1.0, "#C8102E");
            line(1.0, 0.0, 0.0, 1.0, 1.0, "#C8102E");
            fill(0.41, 0.0, 0.18, 1.0, "#FFFFFF");
            fill(0.0, 0.36, 1.0, 0.28, "#FFFFFF");
            fill(0.445, 0.0, 0.11, 1.0, "#C8102E");
            fill(0.0, 0.415, 1.0, 0.17, "#C8102E");
        }
        "DE" => {
            fill(0.0, 0.0, 1.0, 1.0 / 3.0, "#1D1D1B");
            fill(0.0, 1.0 / 3.0, 1.0, 1.0 / 3.0, "#DD0000");
            fill(0.0, 2.0 / 3.0, 1.0, 1.0 / 3.0, "#FFCE00");
        }
        "FR" => {
            fill(0.0, 0.0, 1.0 / 3.0, 1.0, "#0055A4");
            fill(1.0 / 3.0, 0.0, 1.0 / 3.0, 1.0, "#FFFFFF");
            fill(2.0 / 3.0, 0.0, 1.0 / 3.0, 1.0, "#EF4135");
        }
        "IT" => {
            fill(0.0, 0.0, 1.0 / 3.0, 1.0, "#009246");
            fill(1.0 / 3.0, 0.0, 1.0 / 3.0, 1.0, "#FFFFFF");
            fill(2.0 / 3.0, 0.0, 1.0 / 3.0, 1.0, "#CE2B37");
        }
        "NL" => {
            fill(0.0, 0.0, 1.0, 1.0 / 3.0, "#AE1C28");
            fill(0.0, 1.0 / 3.0, 1.0, 1.0 / 3.0, "#FFFFFF");
            fill(0.0, 2.0 / 3.0, 1.0, 1.0 / 3.0, "#21468B");
        }
        "RU" => {
            fill(0.0, 0.0, 1.0, 1.0 / 3.0, "#FFFFFF");
            fill(0.0, 1.0 / 3.0, 1.0, 1.0 / 3.0, "#0039A6");
            fill(0.0, 2.0 / 3.0, 1.0, 1.0 / 3.0, "#D52B1E");
        }
        "CA" => {
            fill(0.0, 0.0, 0.25, 1.0, "#D80621");
            fill(0.25, 0.0, 0.50, 1.0, "#FFFFFF");
            fill(0.75, 0.0, 0.25, 1.0, "#D80621");
            star(0.50, 0.50, h * 0.22, "#D80621");
        }
        "AU" => {
            fill(0.0, 0.0, 1.0, 1.0, "#012169");
            line(0.0, 0.0, 0.48, 0.50, 1.2, "#FFFFFF");
            line(0.48, 0.0, 0.0, 0.50, 1.2, "#FFFFFF");
            fill(0.20, 0.0, 0.08, 0.50, "#FFFFFF");
            fill(0.0, 0.19, 0.48, 0.12, "#FFFFFF");
            fill(0.22, 0.0, 0.04, 0.50, "#C8102E");
            fill(0.0, 0.22, 0.48, 0.06, "#C8102E");
            for (sx, sy) in [(0.74, 0.28), (0.83, 0.47), (0.74, 0.72), (0.65, 0.52)] {
                dot(sx, sy, 0.025, 0.036, "#FFFFFF");
            }
            dot(0.24, 0.74, 0.035, 0.052, "#FFFFFF");
        }
        "CH" => {
            fill(0.0, 0.0, 1.0, 1.0, "#D52B1E");
            fill(0.43, 0.20, 0.14, 0.60, "#FFFFFF");
            fill(0.30, 0.395, 0.40, 0.21, "#FFFFFF");
        }
        "SE" => {
            fill(0.0, 0.0, 1.0, 1.0, "#006AA7");
            fill(0.31, 0.0, 0.12, 1.0, "#FECC00");
            fill(0.0, 0.41, 1.0, 0.18, "#FECC00");
        }
        "PL" => {
            fill(0.0, 0.0, 1.0, 0.50, "#FFFFFF");
            fill(0.0, 0.50, 1.0, 0.50, "#DC143C");
        }
        "ID" => {
            fill(0.0, 0.0, 1.0, 0.50, "#CE1126");
            fill(0.0, 0.50, 1.0, 0.50, "#FFFFFF");
        }
        "UA" => {
            fill(0.0, 0.0, 1.0, 0.50, "#005BBB");
            fill(0.0, 0.50, 1.0, 0.50, "#FFD500");
        }
        "IN" => {
            fill(0.0, 0.0, 1.0, 1.0 / 3.0, "#FF9933");
            fill(0.0, 1.0 / 3.0, 1.0, 1.0 / 3.0, "#FFFFFF");
            fill(0.0, 2.0 / 3.0, 1.0, 1.0 / 3.0, "#138808");
            dot(0.50, 0.50, 0.075, 0.11, "#000080");
        }
        "TH" => {
            fill(0.0, 0.0, 1.0, 1.0 / 6.0, "#A51931");
            fill(0.0, 1.0 / 6.0, 1.0, 1.0 / 6.0, "#FFFFFF");
            fill(0.0, 2.0 / 6.0, 1.0, 2.0 / 6.0, "#2D2A4A");
            fill(0.0, 4.0 / 6.0, 1.0, 1.0 / 6.0, "#FFFFFF");
            fill(0.0, 5.0 / 6.0, 1.0, 1.0 / 6.0, "#A51931");
        }
        "VN" => {
            fill(0.0, 0.0, 1.0, 1.0, "#DA251D");
            star(0.50, 0.50, h * 0.27, "#FFFF00");
        }
        "MY" => {
            fill(0.0, 0.0, 1.0, 1.0, "#FFFFFF");
            for i in 0..7 {
                fill(0.0, i as f32 * (2.0 / 14.0), 1.0, 1.0 / 14.0, "#CC0001");
            }
            fill(0.0, 0.0, 0.50, 8.0 / 14.0, "#010066");
            dot(0.20, 0.30, 0.10, 0.15, "#FFCC00");
            dot(0.24, 0.30, 0.088, 0.132, "#010066");
        }
        "BR" => {
            fill(0.0, 0.0, 1.0, 1.0, "#009C3B");
            fill(0.26, 0.24, 0.48, 0.52, "#FFDF00");
            dot(0.50, 0.50, 0.16, 0.24, "#002776");
        }
        "TR" => {
            fill(0.0, 0.0, 1.0, 1.0, "#E30A17");
            dot(0.40, 0.50, 0.16, 0.24, "#FFFFFF");
            dot(0.45, 0.50, 0.13, 0.195, "#E30A17");
            star(0.64, 0.50, h * 0.13, "#FFFFFF");
        }
        "ES" => {
            fill(0.0, 0.0, 1.0, 0.25, "#AA151B");
            fill(0.0, 0.25, 1.0, 0.50, "#F1BF00");
            fill(0.0, 0.75, 1.0, 0.25, "#AA151B");
        }
        _ => {}
    }

    unsafe { dc.PopLayer() };
    drop(ManuallyDrop::into_inner(clip.geometricMask));

    // Crisp subtle frame so white stripes remain legible on light cards.
    if let Ok(border) = gfx.brush(hex_with_alpha(pal.line, 0.85)) {
        unsafe {
            dc.DrawRoundedRectangle(&shape, &border, 0.75, None);
        }
    }
    true
}
