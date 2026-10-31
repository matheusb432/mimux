use x11rb::protocol::xproto::Rectangle;

use crate::canvas::{Canvas, Rgba, to_f32};

const OPAQUE: Rgba = Rgba::rgb(0xd7, 0x77, 0x57);

pub(super) fn canvas_with_opaque(
    width_px: usize,
    height_px: usize,
    is_drawn: impl Fn(usize, usize) -> bool,
) -> Canvas {
    let mut canvas = Canvas::new(width_px, height_px);
    let drawn_pixels = (0..height_px)
        .flat_map(|y_px| (0..width_px).map(move |x_px| (x_px, y_px)))
        .filter(|&(x_px, y_px)| is_drawn(x_px, y_px));
    for (x_px, y_px) in drawn_pixels {
        let (left, top) = (to_f32(x_px), to_f32(y_px));
        canvas.fill_rect(left, top, left + 1.0, top + 1.0, OPAQUE);
    }
    canvas
}

pub(super) fn covers(rects: &[Rectangle], x_px: usize, y_px: usize) -> bool {
    rects.iter().any(|rect| {
        let in_columns = usize::try_from(rect.x)
            .is_ok_and(|left| (left..left + usize::from(rect.width)).contains(&x_px));
        let in_rows = usize::try_from(rect.y)
            .is_ok_and(|top| (top..top + usize::from(rect.height)).contains(&y_px));
        in_columns && in_rows
    })
}
