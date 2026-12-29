use super::{D2D_RECT_F, POINT, POPUP_WIDTH_DIP, RECT, SHADOW_PAD};

pub(super) const HEADER_BAR: f32 = 44.0;
pub(super) const HEADER: f32 = HEADER_BAR + 8.0;
pub(super) const FOOTER: f32 = 48.0;
#[allow(dead_code)]
pub(super) const PAGING_FOOTER: f32 = 86.0;

pub(super) struct Frame {
    pub origin: POINT,
    pub width: i32,
    pub height: i32,
    pub pad: f32,
    pub shell_width: f32,
    pub shell_height: f32,
}

pub(super) fn fit(anchor: RECT, work: RECT, scale: f32, content: f32) -> Frame {
    let work_w = (work.right - work.left).max(1);
    let work_h = (work.bottom - work.top).max(1);
    let margin = ((4.0 * scale).round() as i32).min((work_w.min(work_h) - 1) / 2);
    let max_w = work_w - 2 * margin;
    let max_h = work_h - 2 * margin;
    let pad = SHADOW_PAD.min((max_w.min(max_h) as f32 / scale) * 0.1);
    let width = (((POPUP_WIDTH_DIP + 2.0 * pad) * scale).ceil() as i32).clamp(1, max_w);
    let height = (((content + 2.0 * pad) * scale).ceil() as i32).clamp(1, max_h);
    let pad_px = (pad * scale).round() as i32;
    let gap = (6.0 * scale).round() as i32;
    let above = anchor.top - gap - height + pad_px;
    let below = anchor.bottom + gap - pad_px;
    let y = if above >= work.top + margin {
        above
    } else {
        below
    };
    Frame {
        origin: POINT {
            x: (anchor.left + (anchor.right - anchor.left) / 2 - width / 2)
                .clamp(work.left + margin, work.right - margin - width),
            y: y.clamp(work.top + margin, work.bottom - margin - height),
        },
        width,
        height,
        pad,
        shell_width: width as f32 / scale - 2.0 * pad,
        shell_height: height as f32 / scale - 2.0 * pad,
    }
}

pub(super) fn intersects(a: D2D_RECT_F, b: D2D_RECT_F) -> Option<D2D_RECT_F> {
    let r = D2D_RECT_F {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    (r.left < r.right && r.top < r.bottom).then_some(r)
}

pub(super) fn contains(r: D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

pub(super) fn scroll_into_view(
    rect: D2D_RECT_F,
    viewport: D2D_RECT_F,
    scroll: f32,
    max: f32,
) -> f32 {
    let delta =
        if rect.top < viewport.top || rect.bottom - rect.top > viewport.bottom - viewport.top {
            rect.top - viewport.top
        } else if rect.bottom > viewport.bottom {
            rect.bottom - viewport.bottom
        } else {
            0.0
        };
    (scroll + delta).clamp(0.0, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_includes_shadow_inside_offset_work_areas_at_all_dpis() {
        let work = RECT {
            left: -1366,
            right: 0,
            top: 0,
            bottom: 728,
        };
        let anchor = RECT {
            left: -22,
            right: -4,
            top: 730,
            bottom: 768,
        };
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let frame = fit(anchor, work, scale, 920.0);
            assert!(frame.origin.x >= work.left && frame.origin.y >= work.top);
            assert!(frame.origin.x + frame.width <= work.right);
            assert!(frame.origin.y + frame.height <= work.bottom);
            assert!(frame.shell_height < 920.0);
            assert!(frame.shell_width >= POPUP_WIDTH_DIP);
        }
    }

    #[test]
    fn both_axes_are_constrained_before_position_and_scroll_keeps_controls_visible() {
        let work = RECT {
            left: 100,
            top: -300,
            right: 650,
            bottom: 400,
        };
        let anchor = RECT {
            left: 80,
            top: -300,
            right: 120,
            bottom: -260,
        };
        let frame = fit(anchor, work, 2.0, 450.0);
        assert!(frame.shell_width < POPUP_WIDTH_DIP);
        assert!(frame.origin.x >= work.left && frame.origin.y >= work.top);
        let viewport = D2D_RECT_F {
            left: 0.0,
            top: 46.0,
            right: 250.0,
            bottom: 214.0,
        };
        let r = D2D_RECT_F {
            left: 0.0,
            top: 250.0,
            right: 100.0,
            bottom: 280.0,
        };
        assert!(intersects(r, viewport).is_none());
        assert_eq!(scroll_into_view(r, viewport, 0.0, 74.0), 66.0);
        let clipped = intersects(D2D_RECT_F { top: 199.0, ..r }, viewport).unwrap();
        assert!(contains(clipped, 20.0, 213.0));
        assert!(!contains(clipped, 20.0, 214.0));
    }
}
