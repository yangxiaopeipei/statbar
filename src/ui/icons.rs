use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
    D2D1_ELLIPSE, D2D1_ROUNDED_RECT, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
};

use crate::power::receiver::{KEYBOARD_RECEIVER, MOUSE_RECEIVER};
use crate::power::Peripheral;
use crate::theme::{hex_color, system_high_contrast};
use crate::ui::tray::{brand_colors, brand_rects};
use crate::ui::Graphics;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    General,
    AiService,
    Devices,
    Cpu,
    Memory,
    Gpu,
    Disk,
    Network,
    PowerPc,
    Keyboard,
    Mouse,
    Headphones,
    Gamepad,
    Pen,
    Weather,
    AiMetric,
    Copy,
    Reset,
    ChevronDown,
    ChevronUp,
    ChevronLeft,
    ChevronRight,
    Check,
    ArrowUpRight,
    Pin,
    PinFilled,
    Close,
    AppDefault,
}

fn peripheral_icon_from_text(name: &str, receiver: Option<&str>) -> Icon {
    let lower = name.to_ascii_lowercase();
    let recv = receiver.unwrap_or("");
    if recv == MOUSE_RECEIVER
        || lower.contains("mouse")
        || lower.contains("鼠标")
        || lower.contains("vxe")
        || lower.contains("viper")
        || lower.contains("mx master")
        || lower.contains("superlight")
    {
        Icon::Mouse
    } else if recv == KEYBOARD_RECEIVER
        || lower.contains("keyboard")
        || lower.contains("键盘")
        || lower.contains("node 75")
        || lower.contains("keychron")
        || lower.contains("nuphy")
        || lower.contains("hhkb")
    {
        Icon::Keyboard
    } else if lower.contains("airpods")
        || lower.contains("buds")
        || lower.contains("headphone")
        || lower.contains("headset")
        || lower.contains("wh-")
        || lower.contains("wf-")
        || lower.contains("ear")
        || lower.contains("耳机")
        || lower.contains("audio")
    {
        Icon::Headphones
    } else if lower.contains("controller")
        || lower.contains("gamepad")
        || lower.contains("xbox")
        || lower.contains("dualsense")
        || lower.contains("手柄")
    {
        Icon::Gamepad
    } else if lower.contains("pen") || lower.contains("pencil") || lower.contains("触控笔") {
        Icon::Pen
    } else {
        Icon::Devices
    }
}

pub fn device_icon(device: Option<&Peripheral>) -> Icon {
    match device {
        Some(dev) => peripheral_icon_from_text(&dev.name, dev.receiver.as_deref()),
        None => Icon::Devices,
    }
}

pub fn item_icon(key: &str, title: &str) -> Icon {
    match key {
        "system:CPU" => Icon::Cpu,
        "system:MEM" => Icon::Memory,
        "system:GPU" => Icon::Gpu,
        "system:DISK" => Icon::Disk,
        "system:NET" => Icon::Network,
        "weather" => Icon::Weather,
        "power:pc" => Icon::PowerPc,
        "power:@all" => Icon::Devices,
        "ai:@overview" => Icon::AiService,
        k if k.starts_with("power:") => peripheral_icon_from_text(title, None),
        k if k.starts_with("ai:") => Icon::AiMetric,
        _ => Icon::General,
    }
}

pub fn draw_brand_emblem(g: &Graphics, light: bool, rect: D2D_RECT_F) {
    let (wave, peak) = brand_colors(light, system_high_contrast());
    let (Ok(b_wave), Ok(b_peak)) = (g.brush(hex_color(wave)), g.brush(hex_color(peak))) else {
        return;
    };

    unsafe {
        let (mut dpi_x, mut dpi_y) = (0.0, 0.0);
        g.dc_target.GetDpi(&mut dpi_x, &mut dpi_y);
        let (sx, sy) = (dpi_x / 96.0, dpi_y / 96.0);
        let side = ((rect.right - rect.left) * sx).min((rect.bottom - rect.top) * sy).round();
        let ox = (((rect.left + rect.right) * sx - side) * 0.5).round();
        let oy = (((rect.top + rect.bottom) * sy - side) * 0.5).round();
        let prev_aa = g.dc_target.GetAntialiasMode();
        g.dc_target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        brand_rects(side as usize, |x, y, w, h, peak| {
            g.dc_target.FillRectangle(
                &D2D_RECT_F {
                    left: (ox + x as f32) / sx,
                    top: (oy + y as f32) / sy,
                    right: (ox + (x + w) as f32) / sx,
                    bottom: (oy + (y + h) as f32) / sy,
                },
                if peak { &b_peak } else { &b_wave },
            );
        });
        g.dc_target.SetAntialiasMode(prev_aa);
    }
}

/// Draws a crisp Direct2D vector icon centered inside `rect` with unified stroke thickness.
pub fn draw_vector_icon(
    g: &Graphics,
    icon: Icon,
    size: f32,
    rect: D2D_RECT_F,
    color: D2D1_COLOR_F,
) {
    let Ok(brush) = g.brush(color) else { return };
    let cx = (rect.left + rect.right) * 0.5;
    let cy = (rect.top + rect.bottom) * 0.5;
    let ox = cx - size * 0.5;
    let oy = cy - size * 0.5;
    let s = size / 16.0;
    let sw = (size * 0.115).clamp(1.45, 2.0);

    let pt = |x: f32, y: f32| D2D_POINT_2F {
        x: ox + x * s,
        y: oy + y * s,
    };
    let line = |x1: f32, y1: f32, x2: f32, y2: f32, w: f32| unsafe {
        g.dc_target
            .DrawLine(pt(x1, y1), pt(x2, y2), &brush, w, Some(&g.round_stroke));
    };
    let rrect = |l: f32, t: f32, r: f32, b: f32, rad: f32, w: f32| unsafe {
        g.dc_target.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: ox + l * s,
                    top: oy + t * s,
                    right: ox + r * s,
                    bottom: oy + b * s,
                },
                radiusX: rad * s,
                radiusY: rad * s,
            },
            &brush,
            w,
            Some(&g.round_stroke),
        );
    };
    let fill_rrect = |l: f32, t: f32, r: f32, b: f32, rad: f32| unsafe {
        g.dc_target.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: ox + l * s,
                    top: oy + t * s,
                    right: ox + r * s,
                    bottom: oy + b * s,
                },
                radiusX: rad * s,
                radiusY: rad * s,
            },
            &brush,
        );
    };
    let circle = |x: f32, y: f32, r: f32, w: f32| unsafe {
        g.dc_target.DrawEllipse(
            &D2D1_ELLIPSE {
                point: pt(x, y),
                radiusX: r * s,
                radiusY: r * s,
            },
            &brush,
            w,
            Some(&g.round_stroke),
        );
    };
    let dot = |x: f32, y: f32, r: f32| unsafe {
        g.dc_target.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt(x, y),
                radiusX: r * s,
                radiusY: r * s,
            },
            &brush,
        );
    };
    let polyline = |pts: &[(f32, f32)], closed: bool, w: f32| {
        if pts.len() < 2 {
            return;
        }
        let Ok(geo) = (unsafe { g.d2d.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else {
            return;
        };
        unsafe {
            sink.BeginFigure(pt(pts[0].0, pts[0].1), D2D1_FIGURE_BEGIN_HOLLOW);
            for &(px, py) in &pts[1..] {
                sink.AddLine(pt(px, py));
            }
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            if sink.Close().is_ok() {
                g.dc_target
                    .DrawGeometry(&geo, &brush, w, Some(&g.round_stroke));
            }
        }
    };
    let polygon = |pts: &[(f32, f32)]| {
        if pts.len() < 3 {
            return;
        }
        let Ok(geo) = (unsafe { g.d2d.CreatePathGeometry() }) else {
            return;
        };
        let Ok(sink) = (unsafe { geo.Open() }) else {
            return;
        };
        unsafe {
            sink.BeginFigure(pt(pts[0].0, pts[0].1), D2D1_FIGURE_BEGIN_FILLED);
            for &(px, py) in &pts[1..] {
                sink.AddLine(pt(px, py));
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                g.dc_target.FillGeometry(&geo, &brush, None);
            }
        }
    };

    match icon {
        Icon::General => {
            circle(8.0, 8.0, 4.7, sw * 0.92);
            circle(8.0, 8.0, 1.85, sw * 0.82);
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (ca, sa) = (ang.cos(), ang.sin());
                line(
                    8.0 + 5.0 * ca,
                    8.0 + 5.0 * sa,
                    8.0 + 6.7 * ca,
                    8.0 + 6.7 * sa,
                    sw * 0.95,
                );
            }
        }
        Icon::AiService => {
            polyline(
                &[
                    (6.0, 2.4),
                    (4.4, 2.4),
                    (4.4, 6.2),
                    (2.5, 8.0),
                    (4.4, 9.8),
                    (4.4, 13.6),
                    (6.0, 13.6),
                ],
                false,
                sw,
            );
            polyline(
                &[
                    (10.0, 2.4),
                    (11.6, 2.4),
                    (11.6, 6.2),
                    (13.5, 8.0),
                    (11.6, 9.8),
                    (11.6, 13.6),
                    (10.0, 13.6),
                ],
                false,
                sw,
            );
        }
        Icon::Devices => {
            rrect(1.6, 4.1, 12.6, 11.9, 2.0, sw);
            fill_rrect(4.1, 6.4, 9.5, 9.6, 0.8);
            line(14.5, 6.6, 14.5, 9.4, sw * 1.05);
        }
        Icon::Cpu => {
            rrect(4.1, 4.1, 11.9, 11.9, 1.6, sw);
            fill_rrect(6.6, 6.6, 9.4, 9.4, 0.7);
            for offset in [6.2, 9.8] {
                line(offset, 1.7, offset, 3.8, sw * 0.92);
                line(offset, 12.2, offset, 14.3, sw * 0.92);
                line(1.7, offset, 3.8, offset, sw * 0.92);
                line(12.2, offset, 14.3, offset, sw * 0.92);
            }
        }
        Icon::Memory => {
            rrect(1.6, 4.6, 14.4, 10.6, 1.4, sw);
            for cx_bar in [4.6, 8.0, 11.4] {
                line(cx_bar, 6.7, cx_bar, 8.5, sw * 0.95);
            }
            for px in [3.8, 6.6, 9.4, 12.2] {
                line(px, 11.0, px, 12.8, sw * 0.88);
            }
        }
        Icon::Gpu => {
            rrect(1.8, 2.7, 14.2, 10.7, 1.6, sw);
            line(8.0, 10.9, 8.0, 13.5, sw);
            line(4.8, 13.5, 11.2, 13.5, sw);
        }
        Icon::Disk => {
            rrect(1.7, 5.2, 14.3, 10.8, 2.0, sw);
            line(4.3, 8.0, 7.8, 8.0, sw * 0.92);
            dot(11.4, 8.0, 1.15);
        }
        Icon::Network => {
            // Up & down transfer arrows: crisp and distinct from GPU monitor
            line(5.2, 13.1, 5.2, 3.1, sw);
            polyline(&[(2.7, 5.6), (5.2, 2.9), (7.7, 5.6)], false, sw);
            line(10.8, 2.9, 10.8, 12.9, sw);
            polyline(&[(8.3, 10.4), (10.8, 13.1), (13.3, 10.4)], false, sw);
        }
        Icon::PowerPc => {
            polyline(
                &[
                    (9.6, 1.8),
                    (3.5, 8.8),
                    (8.2, 8.8),
                    (6.4, 14.2),
                    (12.5, 7.2),
                    (7.8, 7.2),
                ],
                true,
                sw * 0.9,
            );
        }
        Icon::Keyboard => {
            rrect(1.6, 3.8, 14.4, 12.2, 1.8, sw);
            for kx in [4.6, 8.0, 11.4] {
                dot(kx, 6.7, 0.85);
            }
            line(5.0, 9.7, 11.0, 9.7, sw * 0.92);
        }
        Icon::Mouse => {
            rrect(4.1, 1.8, 11.9, 14.2, 3.9, sw);
            line(8.0, 4.7, 8.0, 7.4, sw);
        }
        Icon::Headphones => {
            if let Ok(geo) = unsafe { g.d2d.CreatePathGeometry() } {
                if let Ok(sink) = unsafe { geo.Open() } {
                    unsafe {
                        sink.BeginFigure(pt(2.6, 9.0), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: pt(13.4, 9.0),
                            size: D2D_SIZE_F {
                                width: 5.4 * s,
                                height: 5.8 * s,
                            },
                            rotationAngle: 0.0,
                            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            arcSize: D2D1_ARC_SIZE_SMALL,
                        });
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        if sink.Close().is_ok() {
                            g.dc_target
                                .DrawGeometry(&geo, &brush, sw, Some(&g.round_stroke));
                        }
                    }
                }
            }
            rrect(2.0, 8.6, 4.8, 13.2, 1.2, sw);
            rrect(11.2, 8.6, 14.0, 13.2, 1.2, sw);
        }
        Icon::Gamepad => {
            rrect(1.7, 4.4, 14.3, 11.8, 3.2, sw);
            line(4.4, 8.1, 7.0, 8.1, sw * 0.9);
            line(5.7, 6.8, 5.7, 9.4, sw * 0.9);
            dot(10.4, 7.4, 0.85);
            dot(11.9, 8.9, 0.85);
        }
        Icon::Pen => {
            polyline(
                &[
                    (11.4, 2.3),
                    (13.7, 4.6),
                    (5.6, 12.7),
                    (2.5, 13.5),
                    (3.3, 10.4),
                ],
                true,
                sw,
            );
        }
        Icon::Weather => {
            let Ok(geo) = (unsafe { g.d2d.CreatePathGeometry() }) else {
                return;
            };
            let Ok(sink) = (unsafe { geo.Open() }) else {
                return;
            };
            unsafe {
                sink.BeginFigure(pt(4.4, 12.1), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: pt(4.8, 7.5),
                    size: D2D_SIZE_F {
                        width: 2.4 * s,
                        height: 2.4 * s,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: pt(11.3, 7.7),
                    size: D2D_SIZE_F {
                        width: 3.4 * s,
                        height: 3.4 * s,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_LARGE,
                });
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: pt(11.6, 12.1),
                    size: D2D_SIZE_F {
                        width: 2.2 * s,
                        height: 2.2 * s,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    g.dc_target
                        .DrawGeometry(&geo, &brush, sw, Some(&g.round_stroke));
                }
            }
        }
        Icon::AiMetric => {
            line(8.0, 2.5, 8.0, 4.7, sw * 0.95);
            dot(8.0, 2.1, 0.95);
            rrect(2.5, 4.9, 13.5, 12.9, 2.4, sw);
            dot(5.8, 8.3, 1.05);
            dot(10.2, 8.3, 1.05);
            line(6.1, 10.8, 9.9, 10.8, sw * 0.88);
        }
        Icon::Copy => {
            polyline(&[(4.0, 10.5), (2.0, 10.5), (2.0, 1.8), (10.0, 1.8), (10.0, 3.6)], false, sw);
            rrect(5.5, 5.4, 13.8, 14.2, 1.4, sw);
        }
        Icon::Reset => {
            // Crisp counter-clockwise circular reset arrow with axis-aligned L-arrowhead
            if let Ok(geo) = unsafe { g.d2d.CreatePathGeometry() } {
                if let Ok(sink) = unsafe { geo.Open() } {
                    unsafe {
                        sink.BeginFigure(pt(3.1, 8.6), D2D1_FIGURE_BEGIN_HOLLOW);
                        sink.AddArc(&D2D1_ARC_SEGMENT {
                            point: pt(3.7, 5.4),
                            size: D2D_SIZE_F {
                                width: 4.9 * s,
                                height: 4.9 * s,
                            },
                            rotationAngle: 0.0,
                            sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                            arcSize: D2D1_ARC_SIZE_LARGE,
                        });
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        if sink.Close().is_ok() {
                            g.dc_target
                                .DrawGeometry(&geo, &brush, sw, Some(&g.round_stroke));
                        }
                    }
                }
            }
            polyline(&[(3.6, 2.5), (3.6, 5.5), (6.6, 5.5)], false, sw);
        }
        Icon::ChevronDown => {
            polyline(&[(4.2, 6.2), (8.0, 10.2), (11.8, 6.2)], false, sw);
        }
        Icon::ChevronUp => {
            polyline(&[(4.2, 10.2), (8.0, 6.2), (11.8, 10.2)], false, sw);
        }
        Icon::ChevronLeft => {
            polyline(&[(10.0, 3.8), (5.8, 8.0), (10.0, 12.2)], false, sw);
        }
        Icon::ChevronRight => {
            polyline(&[(6.0, 3.8), (10.2, 8.0), (6.0, 12.2)], false, sw);
        }
        Icon::Check => {
            polyline(&[(3.6, 8.4), (6.6, 11.4), (12.6, 4.8)], false, sw * 1.05);
        }
        Icon::ArrowUpRight => {
            line(4.5, 11.5, 11.4, 4.6, sw);
            polyline(&[(5.8, 4.6), (11.4, 4.6), (11.4, 10.2)], false, sw);
        }
        Icon::Pin => {
            // Angled outline pushpin (unpinned)
            polyline(
                &[
                    (9.4, 2.2),
                    (13.8, 6.6),
                    (12.2, 8.2),
                    (10.6, 7.6),
                    (8.2, 10.0),
                    (8.7, 11.5),
                    (7.5, 12.7),
                    (3.3, 8.5),
                    (4.5, 7.3),
                    (6.0, 7.8),
                    (8.4, 5.4),
                    (7.8, 3.8),
                ],
                true,
                sw * 0.9,
            );
            line(5.4, 10.6, 2.4, 13.6, sw);
        }
        Icon::PinFilled => {
            // Vertical solid pushpin (pinned / active)
            polygon(&[
                (5.2, 2.5),
                (10.8, 2.5),
                (10.8, 4.3),
                (9.8, 4.8),
                (9.8, 8.2),
                (12.0, 9.8),
                (12.0, 11.0),
                (4.0, 11.0),
                (4.0, 9.8),
                (6.2, 8.2),
                (6.2, 4.8),
                (5.2, 4.3),
            ]);
            line(8.0, 10.8, 8.0, 14.0, sw * 1.05);
        }
        Icon::Close => {
            line(4.0, 4.0, 12.0, 12.0, sw);
            line(12.0, 4.0, 4.0, 12.0, sw);
        }
        Icon::AppDefault => {
            rrect(2.2, 2.8, 13.8, 13.2, 1.8, sw);
            line(2.6, 6.0, 13.4, 6.0, sw * 0.85);
            dot(4.6, 4.4, 0.55);
            dot(6.6, 4.4, 0.55);
        }
    }
}
