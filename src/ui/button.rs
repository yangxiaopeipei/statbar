use super::icons::{draw_vector_icon, Icon};
use super::Graphics;
use crate::theme::{hex_color, hex_with_alpha, selected_colors, system_high_contrast, Palette};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ROUNDED_RECT};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER,
};

pub(super) const HEIGHT: f32 = 30.0;
pub(super) const TAB_LABEL_SIZE: f32 = 11.5;
const RADIUS: f32 = 6.0;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ButtonStyle {
    Normal,
    Primary,
    Link,
    Danger,
    Disabled,
}

impl ButtonStyle {
    pub(super) fn choice(selected: bool) -> Self {
        if selected { Self::Primary } else { Self::Normal }
    }

    pub(super) fn submit(enabled: bool) -> Self {
        if enabled { Self::Primary } else { Self::Disabled }
    }

    fn colors(self, pal: &Palette) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Normal => (pal.card, pal.button_border, pal.ink),
            Self::Link => (pal.card, pal.button_border, pal.accent),
            Self::Primary => {
                let (bg, fg) = selected_colors(pal);
                (bg, pal.selected_border, fg)
            }
            Self::Danger => (pal.card, pal.danger_border, pal.danger),
            Self::Disabled => (pal.tile, pal.card_border, pal.muted),
        }
    }

    fn soft_fill(self, pal: &Palette) -> Option<D2D1_COLOR_F> {
        match self {
            Self::Primary => Some(hex_color(pal.selected)),
            Self::Normal | Self::Disabled => Some(hex_with_alpha(pal.ink, 0.05)),
            Self::Danger => Some(hex_with_alpha(pal.danger, 0.07)),
            Self::Link => None,
        }
    }
}

pub(super) fn radius() -> f32 {
    if system_high_contrast() { 0.0 } else { RADIUS }
}

pub(super) enum Feedback {
    Hover,
    Pressed,
    // Preserve label contrast on selected fills.
    Outline { pressed: bool },
    Focus,
}

impl Feedback {
    pub(super) fn pointer(pressed: bool, outline: bool) -> Self {
        if outline { Self::Outline { pressed } }
        else if pressed { Self::Pressed }
        else { Self::Hover }
    }
}

pub(super) fn draw_feedback(
    g: &Graphics,
    pal: &Palette,
    rect: D2D_RECT_F,
    feedback: Feedback,
    clip: Option<D2D_RECT_F>,
) {
    // A scrolled control can have only a sliver of its hit area left in the viewport.
    if rect.bottom - rect.top < 2.0 * RADIUS || rect.right - rect.left < 2.0 * RADIUS {
        return;
    }
    let (inset, width, alpha) = match feedback {
        Feedback::Hover => (0.0, 1.25, 0.07),
        Feedback::Pressed => (0.0, 1.75, 0.14),
        Feedback::Outline { pressed: false } => (0.5, 1.0, 0.38),
        Feedback::Outline { pressed: true } => (0.75, 1.5, 0.75),
        Feedback::Focus => (-2.0, 2.0, 1.0),
    };
    let rect = D2D_RECT_F {
        left: rect.left + inset, right: rect.right - inset,
        top: rect.top + inset, bottom: rect.bottom - inset,
    };
    let contrast = system_high_contrast();
    let outline = contrast || matches!(feedback, Feedback::Focus | Feedback::Outline { .. });
    let color = hex_with_alpha(if outline { pal.accent } else { pal.ink }, if contrast { 1.0 } else { alpha });
    let Ok(brush) = g.brush(color) else { return };
    let r = if contrast { 0.0 } else { RADIUS - inset };
    let shape = D2D1_ROUNDED_RECT { rect, radiusX: r, radiusY: r };
    unsafe {
        if let Some(clip) = clip { g.dc_target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED); }
        if outline {
            g.dc_target.DrawRoundedRectangle(&shape, &brush, width, None);
        } else {
            g.dc_target.FillRoundedRectangle(&shape, &brush);
        }
        if clip.is_some() { g.dc_target.PopAxisAlignedClip(); }
    }
}

/// Flat list and toolbar items only need a background for the active item.
pub(super) fn segment(g: &Graphics, pal: &Palette, rect: D2D_RECT_F, selected: bool) -> &'static str {
    if !selected {
        return pal.ink;
    }
    let (bg, fg) = selected_colors(pal);
    super::meter::fill_shape(g, &rect, radius(), hex_color(bg));
    fg
}

/// Soft tabs for detail views and mutually exclusive settings.
pub(super) struct Tabs<'a> {
    g: &'a Graphics,
    family: Option<&'a str>,
    pal: &'a Palette,
    remaining: D2D_RECT_F,
}

impl<'a> Tabs<'a> {
    pub(super) fn new(g: &'a Graphics, family: Option<&'a str>, pal: &'a Palette, rect: D2D_RECT_F) -> Self {
        if rect.right > rect.left && rect.bottom > rect.top {
            let hc = system_high_contrast();
            let track = D2D_RECT_F {
                top: rect.top + 1.0,
                bottom: (rect.bottom - 1.0).max(rect.top + 2.0),
                ..rect
            };
            if hc {
                let outline = D2D1_ROUNDED_RECT { rect: track, radiusX: 0.0, radiusY: 0.0 };
                if let Ok(brush) = g.brush(hex_color(pal.line)) {
                    unsafe { g.dc_target.DrawRoundedRectangle(&outline, &brush, 1.0, None); }
                }
            } else {
                super::meter::fill_shape(g, &track, 7.0, hex_with_alpha(pal.ink, 0.05));
            }
        }
        Self { g, family, pal, remaining: rect }
    }

    /// Adjacent tabs share a hit boundary across the strip.
    pub(super) fn item(&mut self, right: f32, label: &str, selected: bool) -> D2D_RECT_F {
        let rect = D2D_RECT_F { right: right.min(self.remaining.right), ..self.remaining };
        self.remaining.left = rect.right;
        if rect.right - rect.left <= 3.0 || rect.bottom - rect.top <= 3.0 { return rect; }
        let g = self.g;
        let pal = self.pal;
        let fg = if selected {
            if system_high_contrast() {
                let (bg, fg) = selected_colors(pal);
                let fill = D2D_RECT_F {
                    left: rect.left + 1.0,
                    right: rect.right - 1.0,
                    top: rect.top + 2.0,
                    bottom: rect.bottom - 2.0,
                };
                super::meter::fill_shape(g, &fill, 0.0, hex_color(bg));
                fg
            } else {
                let pill = D2D_RECT_F {
                    left: rect.left + 2.5,
                    right: (rect.right - 2.5).max(rect.left + 4.0),
                    top: rect.top + 3.0,
                    bottom: (rect.bottom - 3.0).max(rect.top + 4.0),
                };
                super::meter::fill_shape(g, &pill, 5.5, hex_color(pal.selected));
                pal.accent
            }
        } else {
            pal.muted
        };
        let weight = if selected { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
        if let Ok(fmt) = g.text_format(self.family, g.ui_size(TAB_LABEL_SIZE, rect.bottom - rect.top), weight,
            DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
        {
            let content = D2D_RECT_F {
                left: rect.left + 4.0,
                right: rect.right - 4.0,
                ..rect
            };
            g.draw_text(label, &fmt, content, hex_color(fg));
        }
        rect
    }
}

pub(super) fn face(g: &Graphics, pal: &Palette, rect: D2D_RECT_F, style: ButtonStyle) -> &'static str {
    let (bg, edge, fg) = style.colors(pal);
    if !system_high_contrast() {
        if let Some(fill) = style.soft_fill(pal) {
            super::meter::fill_shape(g, &rect, RADIUS, fill);
        }
        return fg;
    }
    super::meter::fill_shape(g, &rect, 0.0, hex_color(bg));
    if let Ok(border) = g.brush(hex_color(edge)) {
        // In high contrast, disabled and enabled borders share the same system color.
        let stroke = (style == ButtonStyle::Disabled).then_some(&g.dashed_stroke);
        let width = if style == ButtonStyle::Primary { 1.5 } else { 1.0 };
        unsafe { g.dc_target.DrawRectangle(&rect, &border, width, stroke); }
    }
    fg
}

pub(super) fn icon(g: &Graphics, pal: &Palette, rect: D2D_RECT_F, glyph: Icon, style: ButtonStyle) {
    let fg = if system_high_contrast() {
        hex_color(face(g, pal, rect, style))
    } else if style == ButtonStyle::Disabled {
        hex_with_alpha(pal.dim, 0.4)
    } else {
        hex_color(pal.muted)
    };
    draw_vector_icon(g, glyph, 14.0, rect, fg);
}

pub(super) fn text(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    label: &str,
    style: ButtonStyle,
) {
    let fg = hex_color(face(g, pal, rect, style));
    let Ok(fmt) = g.text_format(
        family,
        g.ui_size(12.0, rect.bottom - rect.top),
        if style == ButtonStyle::Disabled { DWRITE_FONT_WEIGHT_NORMAL } else { DWRITE_FONT_WEIGHT_SEMI_BOLD },
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) else { return };
    let mut content = D2D_RECT_F { left: rect.left + 4.0, right: rect.right - 4.0, ..rect };
    if style == ButtonStyle::Link {
        let group_w = (g.measure_text_width(label, &fmt) + 18.0).min(content.right - content.left);
        let start = (rect.left + rect.right - group_w) * 0.5;
        content.left = start;
        content.right = start + group_w - 16.0;
        let arrow = D2D_RECT_F { left: content.right + 4.0, right: content.right + 16.0, ..rect };
        draw_vector_icon(g, Icon::ArrowUpRight, 12.0, arrow, fg);
    }
    g.draw_text(label, &fmt, content, fg);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{contrast, rgb_contrast, SCHEMES};

    #[test]
    fn button_labels_and_enabled_edges_remain_distinct() {
        for pal in SCHEMES.iter().flat_map(|s| [s.light, s.dark]) {
            let normal = ButtonStyle::Normal.soft_fill(&pal);
            assert!(normal.is_some());
            assert_eq!(ButtonStyle::Disabled.soft_fill(&pal), normal);
            for style in [ButtonStyle::Normal, ButtonStyle::Primary, ButtonStyle::Link,
                          ButtonStyle::Danger, ButtonStyle::Disabled] {
                let (bg, edge, fg) = style.colors(&pal);
                assert!(contrast(fg, bg) >= 4.5);
                for surface in [pal.card, pal.rail, pal.tile] {
                    let mut actual = hex_color(surface);
                    if let Some(fill) = style.soft_fill(&pal) {
                        actual.r += (fill.r - actual.r) * fill.a;
                        actual.g += (fill.g - actual.g) * fill.a;
                        actual.b += (fill.b - actual.b) * fill.a;
                    }
                    assert!(rgb_contrast(hex_color(fg), actual) >= 4.5, "{fg} on {surface}");
                }
                if style != ButtonStyle::Disabled {
                    for surface in [bg, pal.card, pal.canvas, pal.rail, pal.tile, pal.preview_bg] {
                        assert!(contrast(edge, surface) >= 3.0, "{edge} on {surface}");
                    }
                }
            }
        }
    }
}
