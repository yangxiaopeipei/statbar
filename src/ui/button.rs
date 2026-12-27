use super::icons::{draw_vector_icon, Icon};
use super::Graphics;
use crate::theme::{hex_color, hex_with_alpha, selected_colors, system_high_contrast, Palette};
use windows::Win32::Graphics::Direct2D::{Common::D2D_RECT_F, D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ROUNDED_RECT};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER,
};

pub(super) const HEIGHT: f32 = 30.0;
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
            Self::Disabled => (pal.tile, pal.card_border, pal.dim),
        }
    }

    pub(super) fn border_width(self) -> f32 {
        match (self, system_high_contrast()) {
            (Self::Primary, true) => 1.5,
            (Self::Primary, false) | (_, true) => 1.0,
            _ => 0.75,
        }
    }
}

pub(super) fn radius() -> f32 {
    if system_high_contrast() { 0.0 } else { RADIUS }
}

pub(super) enum Feedback {
    Hover,
    Pressed,
    Focus,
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
        Feedback::Focus => (-2.0, 2.0, 1.0),
    };
    let rect = D2D_RECT_F {
        left: rect.left + inset, right: rect.right - inset,
        top: rect.top + inset, bottom: rect.bottom - inset,
    };
    let contrast = system_high_contrast();
    let color = if contrast { hex_color(pal.accent) } else { hex_with_alpha(pal.accent, alpha) };
    let Ok(brush) = g.brush(color) else { return };
    let r = if contrast { 0.0 } else { RADIUS - inset };
    let shape = D2D1_ROUNDED_RECT { rect, radiusX: r, radiusY: r };
    unsafe {
        if let Some(clip) = clip { g.dc_target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED); }
        if contrast || matches!(feedback, Feedback::Focus) {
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

/// A single outline groups related options without boxing each label separately.
pub(super) struct Segments<'a> {
    g: &'a Graphics,
    family: Option<&'a str>,
    pal: &'a Palette,
    remaining: D2D_RECT_F,
    divider: bool,
}

pub(super) fn choice_surface(g: &Graphics, pal: &Palette, rect: D2D_RECT_F, selected: bool) -> &'static str {
    let hc = system_high_contrast();
    let (fill, edge, fg) = if selected {
        let (bg, fg) = selected_colors(pal);
        (hex_color(bg), hex_with_alpha(pal.selected_border, if hc { 1.0 } else { 0.85 }), fg)
    } else {
        (hex_with_alpha(pal.ink, if hc { 0.0 } else { 0.065 }),
         hex_with_alpha(pal.button_border, if hc { 1.0 } else { 0.50 }), pal.ink)
    };
    let r = radius();
    super::meter::fill_shape(g, &rect, r, fill);
    if let Ok(brush) = g.brush(edge) {
        let outline = D2D1_ROUNDED_RECT { rect, radiusX: r, radiusY: r };
        let stroke = if hc || selected { 1.0 } else { 0.75 };
        unsafe { g.dc_target.DrawRoundedRectangle(&outline, &brush, stroke, None); }
    }
    fg
}

impl<'a> Segments<'a> {
    pub(super) fn new(g: &'a Graphics, family: Option<&'a str>, pal: &'a Palette, rect: D2D_RECT_F) -> Self {
        choice_surface(g, pal, rect, false);
        Self { g, family, pal, remaining: rect, divider: false }
    }

    /// Adjacent choices share a hit boundary, including the padding around the selected fill.
    pub(super) fn item(&mut self, right: f32, label: &str, selected: bool) -> D2D_RECT_F {
        let rect = D2D_RECT_F { right: right.min(self.remaining.right), ..self.remaining };
        self.remaining.left = rect.right;
        if rect.right - rect.left <= 3.0 || rect.bottom - rect.top <= 3.0 { return rect; }
        let g = self.g;
        let pal = self.pal;
        if self.divider && !selected {
            let line = D2D_RECT_F { left: rect.left - 0.5, right: rect.left + 0.5,
                top: rect.top + 7.0, bottom: rect.bottom - 7.0 };
            let alpha = if system_high_contrast() { 1.0 } else { 0.50 };
            super::meter::fill_shape(g, &line, 0.0, hex_with_alpha(pal.button_border, alpha));
        }
        self.divider = !selected;
        let fg = if selected {
            let inset = D2D_RECT_F { left: rect.left + 1.5, right: rect.right - 1.5,
                top: rect.top + 1.5, bottom: rect.bottom - 1.5 };
            choice_surface(g, pal, inset, true)
        } else {
            pal.ink
        };
        let weight = if selected { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
        if let Ok(fmt) = g.text_format(self.family, g.ui_size(12.0, rect.bottom - rect.top), weight,
            DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
        {
            let content = D2D_RECT_F { left: rect.left + 4.0, right: rect.right - 4.0, ..rect };
            g.draw_text(label, &fmt, content, hex_color(fg));
        }
        rect
    }
}

pub(super) fn face(g: &Graphics, pal: &Palette, rect: D2D_RECT_F, style: ButtonStyle) -> &'static str {
    let (bg, edge, fg) = style.colors(pal);
    let r = radius();
    let shape = D2D1_ROUNDED_RECT { rect, radiusX: r, radiusY: r };
    if let Ok(fill) = g.brush(hex_color(bg)) {
        unsafe { g.dc_target.FillRoundedRectangle(&shape, &fill); }
    }
    if let Ok(border) = g.brush(hex_color(edge)) {
        // In high contrast, disabled and enabled borders share the same system color.
        let stroke = (style == ButtonStyle::Disabled && system_high_contrast()).then_some(&g.dashed_stroke);
        unsafe { g.dc_target.DrawRoundedRectangle(&shape, &border, style.border_width(), stroke); }
    }
    fg
}

pub(super) fn icon(g: &Graphics, pal: &Palette, rect: D2D_RECT_F, glyph: Icon, style: ButtonStyle) {
    let fg = face(g, pal, rect, style);
    draw_vector_icon(g, glyph, 14.0, rect, hex_color(fg));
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
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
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
    use crate::theme::{contrast, DARK_PALETTE, LIGHT_PALETTE};

    #[test]
    fn button_labels_and_enabled_edges_remain_distinct() {
        for pal in [LIGHT_PALETTE, DARK_PALETTE] {
            for style in [ButtonStyle::Normal, ButtonStyle::Primary, ButtonStyle::Link,
                          ButtonStyle::Danger, ButtonStyle::Disabled] {
                let (bg, edge, fg) = style.colors(&pal);
                assert!(contrast(fg, bg) >= 4.5);
                if style != ButtonStyle::Disabled {
                    for surface in [bg, pal.card, pal.canvas, pal.rail, pal.tile, pal.preview_bg] {
                        assert!(contrast(edge, surface) >= 3.0, "{edge} on {surface}");
                    }
                }
            }
        }
    }
}
