use super::Graphics;
use crate::theme::{hex_color, hex_with_alpha, system_high_contrast, Palette};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_GRADIENT_STOP, D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};

pub(super) const SECTION_HEADER_H: f32 = 24.0;
pub(super) const SECTION_ACTION_HEADER_H: f32 = super::button::HEIGHT;
pub(super) const SECTION_GAP: f32 = 12.0;
pub(super) const TITLE_SIZE: f32 = 11.5;

/// Center on the whole row, moving or shortening the title only to clear side controls.
pub(super) fn centered(row: D2D_RECT_F, width: f32, left: f32, right: f32) -> D2D_RECT_F {
    let width = width.min((right - left).max(0.0));
    let x = ((row.left + row.right - width) * 0.5).clamp(left, (right - width).max(left));
    D2D_RECT_F {
        left: x,
        right: x + width,
        ..row
    }
}

/// A shared section label with hairlines limited to the space between the side controls.
pub(super) fn draw(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    title: &str,
    rect: D2D_RECT_F,
    start: f32,
    end: f32,
) {
    let hc = system_high_contrast();
    let y = (rect.top + rect.bottom) * 0.5;
    if let Ok(brush) = g.brush(hex_with_alpha(pal.line, if hc { 1.0 } else { 0.72 })) {
        for (x0, x1) in [(start, rect.left - 8.0), (rect.right + 8.0, end)] {
            if x1 - x0 >= 8.0 {
                unsafe {
                    g.dc_target.DrawLine(
                        D2D_POINT_2F { x: x0, y },
                        D2D_POINT_2F { x: x1, y },
                        &brush,
                        1.0,
                        None,
                    );
                }
            }
        }
    }
    if rect.right - rect.left < 8.0 {
        return;
    }
    if let Ok(fmt) = g.text_format(
        family,
        g.ui_size(TITLE_SIZE, rect.bottom - rect.top),
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) {
        g.draw_text(
            title,
            &fmt,
            rect,
            hex_color(if hc { pal.ink } else { pal.muted }),
        );
    }
}

pub(super) enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

/// Blend a clipped row into its own surface, starting opaque at the viewport edge.
pub(super) fn fade(g: &Graphics, rect: D2D_RECT_F, surface: &str, edge: Edge) {
    if system_high_contrast() || rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let origin = D2D_POINT_2F {
        x: rect.left,
        y: rect.top,
    };
    let bottom = D2D_POINT_2F {
        y: rect.bottom,
        ..origin
    };
    let right = D2D_POINT_2F {
        x: rect.right,
        ..origin
    };
    let (start, end) = match edge {
        Edge::Top => (origin, bottom),
        Edge::Bottom => (bottom, origin),
        Edge::Left => (origin, right),
        Edge::Right => (right, origin),
    };
    let stops =
        [(0.0, 1.0), (0.42, 0.78), (1.0, 0.0)].map(|(position, alpha)| D2D1_GRADIENT_STOP {
            position,
            color: hex_with_alpha(surface, alpha),
        });
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: start,
        endPoint: end,
    };
    unsafe {
        let Ok(collection) = g.dc_target.CreateGradientStopCollection(
            &stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        ) else {
            return;
        };
        if let Ok(brush) = g
            .dc_target
            .CreateLinearGradientBrush(&props, None, &collection)
        {
            g.dc_target.FillRectangle(&rect, &brush);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_stays_centered_until_it_reaches_an_action() {
        let row = D2D_RECT_F {
            left: 20.0,
            top: 8.0,
            right: 420.0,
            bottom: 32.0,
        };
        let title = centered(row, 60.0, 40.0, 300.0);
        assert_eq!((title.left, title.right), (190.0, 250.0));
        let shifted = centered(row, 60.0, 40.0, 220.0);
        assert_eq!((shifted.left, shifted.right), (160.0, 220.0));
        let trimmed = centered(row, 240.0, 60.0, 220.0);
        assert_eq!((trimmed.left, trimmed.right), (60.0, 220.0));
        assert_eq!(centered(row, 60.0, 90.0, 80.0).right, 90.0);
    }
}
