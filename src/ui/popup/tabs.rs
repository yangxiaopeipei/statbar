use super::*;

pub(super) const HEIGHT: f32 = button::HEIGHT;
pub(super) const ROW_H: f32 = HEIGHT + 4.0;

pub(super) fn draw_row(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    r: D2D_RECT_F,
    items: &[(String, bool, PopupAction)],
    hits: &mut Vec<PopupHit>,
) {
    if items.is_empty() || r.right <= r.left || r.bottom <= r.top {
        return;
    }
    let mut group = button::Segments::new(gfx, family, pal, r);
    let step = (r.right - r.left) / items.len() as f32;
    for (i, (label, selected, action)) in items.iter().enumerate() {
        let rect = group.item(r.left + (i + 1) as f32 * step, label, *selected);
        hits.push(PopupHit { rect, action: action.clone() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};

    #[test]
    fn adapter_segments_share_boundaries_and_accept_clicks_across_the_strip() {
        let mut popup = DetailPopup::new("AdapterSegments");
        popup.dpi = 192.0;
        let gfx = Graphics::new().unwrap();
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        let track = D2D_RECT_F { left: 10.0, top: 8.0, right: 310.0, bottom: 8.0 + HEIGHT };
        let items = [
            ("WLAN".into(), true, PopupAction::SelectAdapter(1)),
            ("FlClash".into(), false, PopupAction::SelectAdapter(2)),
            ("WSL".into(), false, PopupAction::SelectAdapter(3)),
        ];
        let result = gfx.paint_dc_buffered(dc, 640, 96, popup.dpi, |g, _, _| {
            draw_row(g, None, &palette_with_scheme(1, 0), track, &items, &mut popup.hits);
        });
        unsafe { let _ = DeleteDC(dc); }
        result.unwrap();
        popup.viewport = track;
        popup.body_hits = 0..popup.hits.len();
        assert!(!popup.clickable_at(19, 46));
        assert!(!popup.clickable_at(620, 46));
        for x in 20..620 {
            let i = ((x - 20) / 200) as usize;
            assert!(popup.clickable_at(x, 46));
            assert_eq!(popup.hit_index(x, 46), Some(i));
        }
        popup.pointer_down(420, 46);
        assert_eq!(popup.pointer_up(420, 46), PopupAction::SelectAdapter(3));
        popup.pointer_down(220, 46);
        assert_eq!(popup.pointer_up(419, 46), PopupAction::SelectAdapter(2));
    }
}
