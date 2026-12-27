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
