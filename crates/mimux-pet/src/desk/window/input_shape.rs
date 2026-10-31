//! The window's input region: rectangles over the canvas's opaque pixels, so clicks on
//! transparent ones fall through to the window beneath.

use std::ops::Range;

use x11rb::protocol::xproto::Rectangle;

use crate::canvas::Canvas;

const INPUT_SHAPE_RECTS_MAX: usize = 512;

/// The input region as rectangles covering every opaque pixel, with vertically continued runs
/// merged. Falls back to the bounding box when the runs exceed the rectangle cap, and to `None`
/// when nothing is opaque.
pub(super) fn input_shape_rects(canvas: &Canvas) -> Option<Vec<Rectangle>> {
    let mut rects: Vec<Rectangle> = Vec::new();
    // Indices into `rects` for the runs that ended on the previous row, ordered by x.
    let mut previous_row: Vec<usize> = Vec::new();
    let mut current_row = Vec::new();
    for y_px in 0..canvas.height_px() {
        current_row.clear();
        let mut previous_cursor = 0;
        for run in opaque_runs(canvas, y_px) {
            let start_x = i16::try_from(run.start).ok()?;
            let run_width = u16::try_from(run.end - run.start).ok()?;
            while previous_cursor < previous_row.len()
                && rects[previous_row[previous_cursor]].x < start_x
            {
                previous_cursor += 1;
            }
            let continued = previous_row.get(previous_cursor).copied().filter(|&index| {
                rects[index].x == start_x
                    && rects[index].width == run_width
                    && rects[index].height < u16::MAX
            });
            let index = match continued {
                Some(index) => {
                    rects[index].height += 1;
                    index
                }
                None if rects.len() < INPUT_SHAPE_RECTS_MAX => {
                    rects.push(Rectangle {
                        x: start_x,
                        y: i16::try_from(y_px).ok()?,
                        width: run_width,
                        height: 1,
                    });
                    rects.len() - 1
                }
                None => return opaque_bounds(canvas).map(|bounds| vec![bounds]),
            };
            current_row.push(index);
        }
        std::mem::swap(&mut previous_row, &mut current_row);
    }
    (!rects.is_empty()).then_some(rects)
}

pub(super) fn same_rects(left: &[Rectangle], right: &[Rectangle]) -> bool {
    let key = |rect: &Rectangle| (rect.x, rect.y, rect.width, rect.height);
    left.iter().map(key).eq(right.iter().map(key))
}

fn is_opaque(canvas: &Canvas, x_px: usize, y_px: usize) -> bool {
    canvas.pixel(x_px, y_px).alpha != 0
}

fn opaque_runs(canvas: &Canvas, y_px: usize) -> impl Iterator<Item = Range<usize>> + '_ {
    let width_px = canvas.width_px();
    let mut x_px = 0;
    std::iter::from_fn(move || {
        while x_px < width_px && !is_opaque(canvas, x_px, y_px) {
            x_px += 1;
        }
        let start = x_px;
        while x_px < width_px && is_opaque(canvas, x_px, y_px) {
            x_px += 1;
        }
        (start < x_px).then_some(start..x_px)
    })
}

fn opaque_bounds(canvas: &Canvas) -> Option<Rectangle> {
    let mut bounds: Option<(usize, usize, usize, usize)> = None;
    for y_px in 0..canvas.height_px() {
        for x_px in 0..canvas.width_px() {
            if !is_opaque(canvas, x_px, y_px) {
                continue;
            }
            bounds = Some(match bounds {
                None => (x_px, y_px, x_px, y_px),
                Some((left, top, right, bottom)) => (
                    left.min(x_px),
                    top.min(y_px),
                    right.max(x_px),
                    bottom.max(y_px),
                ),
            });
        }
    }
    let (left, top, right, bottom) = bounds?;
    Some(Rectangle {
        x: i16::try_from(left).ok()?,
        y: i16::try_from(top).ok()?,
        width: u16::try_from(right - left + 1).ok()?,
        height: u16::try_from(bottom - top + 1).ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        super::test_canvas::{canvas_with_opaque, covers},
        *,
    };

    #[test]
    fn the_bounding_box_covers_only_the_opaque_pixels() {
        let canvas = canvas_with_opaque(10, 10, |x_px, y_px| {
            (2..=4).contains(&x_px) && (3..=6).contains(&y_px)
        });

        let bounds = opaque_bounds(&canvas).unwrap();
        assert_eq!(
            (bounds.x, bounds.y, bounds.width, bounds.height),
            (2, 3, 3, 4)
        );
    }

    #[test]
    fn a_fully_transparent_canvas_has_no_input_shape() {
        assert!(input_shape_rects(&Canvas::new(4, 4)).is_none());
    }

    #[test]
    fn a_transparent_hole_stays_click_through() {
        let canvas = canvas_with_opaque(5, 3, |x_px, _| x_px != 2);

        let rects = input_shape_rects(&canvas).unwrap();
        assert_eq!(rects.len(), 2);
        assert!(!covers(&rects, 2, 0));
        assert!(covers(&rects, 4, 2));
    }

    #[test]
    fn the_input_shape_covers_exactly_the_opaque_pixels() {
        let is_drawn =
            |x_px: usize, y_px: usize| !y_px.is_multiple_of(4) && (x_px * 7 + y_px * 3) % 11 < 6;
        let canvas = canvas_with_opaque(13, 19, is_drawn);

        let rects = input_shape_rects(&canvas).unwrap();
        for y_px in 0..19 {
            for x_px in 0..13 {
                assert_eq!(
                    covers(&rects, x_px, y_px),
                    is_drawn(x_px, y_px),
                    "{x_px}, {y_px}"
                );
            }
        }
    }

    #[test]
    fn too_many_runs_fall_back_to_the_bounding_box() {
        let canvas = canvas_with_opaque(80, 14, |x_px, y_px| x_px % 2 == y_px % 2);

        let rects = input_shape_rects(&canvas).unwrap();
        assert_eq!(rects.len(), 1);
        assert_eq!(
            (rects[0].x, rects[0].y, rects[0].width, rects[0].height),
            (0, 0, 80, 14)
        );
    }
}
