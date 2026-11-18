use std::{fs::File, io::BufReader, path::PathBuf};

use super::*;
use crate::metrics::FaceMetrics;

const ON: u8 = u8::MAX;
const OFF: u8 = 0;

fn face_metrics(cell_width: f64, ascent: f64, descent: f64, thickness: Option<f64>) -> FaceMetrics {
    FaceMetrics {
        px_per_em: 16.0,
        cell_width,
        ascent,
        descent: -descent,
        line_gap: 0.0,
        underline_position: None,
        underline_thickness: thickness,
        strikethrough_position: None,
        strikethrough_thickness: thickness,
        cap_height: None,
        ex_height: None,
        ascii_height: None,
        ic_width: None,
    }
}

fn metrics() -> CellMetrics {
    let mut metrics = CellMetrics::from_face_metrics(&face_metrics(10.0, 15.0, 5.0, None));
    metrics.cell_width = 10;
    metrics.cell_height = 20;
    metrics.underline_position = 17;
    metrics.underline_thickness = 2;
    metrics.strikethrough_position = 10;
    metrics.strikethrough_thickness = 1;
    metrics.overline_position = 0;
    metrics.overline_thickness = 1;
    metrics.cursor_thickness = 1;
    metrics
}

fn rows(sprite: &RasterizedSprite) -> Vec<Vec<u8>> {
    sprite
        .bitmap
        .pixels()
        .chunks(sprite.bitmap.width() as usize)
        .map(<[u8]>::to_vec)
        .collect()
}

#[test]
fn underline_sits_at_the_underline_position() {
    let sprite = rasterize_sprite(Sprite::Underline, &metrics(), CellSpan::One);
    assert_eq!((sprite.bitmap.width(), sprite.bitmap.height()), (10, 2));
    assert!(sprite.bitmap.pixels().iter().all(|pixel| *pixel == ON));
    // The cell is 20 pixels tall and the line starts 17 pixels down.
    assert_eq!((sprite.offset_x, sprite.offset_y), (0, 3));
}

#[test]
fn underline_never_leaves_the_canvas_padding() {
    let mut metrics = metrics();
    metrics.underline_position = 30;
    let sprite = rasterize_sprite(Sprite::Underline, &metrics, CellSpan::One);
    // The lowest line ends at the bottom of the five-pixel padding below the cell.
    assert_eq!(sprite.offset_y, -3);
    assert_eq!(sprite.bitmap.height(), 2);
}

#[test]
fn double_underline_leaves_a_gap_of_one_thickness() {
    let sprite = rasterize_sprite(Sprite::UnderlineDouble, &metrics(), CellSpan::One);
    let filled: Vec<bool> = rows(&sprite).iter().map(|row| row[0] == ON).collect();
    assert_eq!(filled, [true, true, false, false, true, true]);
    assert_eq!(sprite.offset_y, 20 - 15);
}

#[test]
fn dashed_underline_alternates_dashes_and_gaps() {
    let sprite = rasterize_sprite(Sprite::UnderlineDashed, &metrics(), CellSpan::One);
    // Four-pixel dashes start at 0 and 8; the second reaches into the right padding.
    let expected: Vec<u8> = (0..12)
        .map(|x| if (4..8).contains(&x) { OFF } else { ON })
        .collect();
    assert_eq!(rows(&sprite)[0], expected);
}

#[test]
fn hollow_cursor_outlines_both_cells_of_a_wide_character() {
    let sprite = rasterize_sprite(Sprite::CursorHollowRect, &metrics(), CellSpan::Two);
    assert_eq!((sprite.bitmap.width(), sprite.bitmap.height()), (20, 20));
    assert_eq!((sprite.offset_x, sprite.offset_y), (0, 20));
    let rows = rows(&sprite);
    assert!(rows[0].iter().all(|pixel| *pixel == ON));
    assert_eq!(rows[10][..2], [ON, OFF]);
    assert_eq!(rows[10][19], ON);
}

#[test]
fn bar_cursor_straddles_the_left_edge() {
    let sprite = rasterize_sprite(Sprite::CursorBar, &metrics(), CellSpan::One);
    assert_eq!((sprite.bitmap.width(), sprite.bitmap.height()), (1, 20));
    assert_eq!((sprite.offset_x, sprite.offset_y), (-1, 20));
}

// Expected sizes and offsets come from Ghostty 1.4.0's Face.zig test "full height cursor
// sprites respect cursor height metric", whose 8x16 cell this matches.
#[test]
fn full_height_cursors_take_the_cursor_height_centered_in_the_cell() {
    let mut metrics = CellMetrics::from_face_metrics(&face_metrics(8.0, 12.0, 4.0, None));
    assert_eq!(metrics.cell_height, 16);
    for (cursor_height, offset_y) in [(12, 14), (16, 16), (20, 18)] {
        metrics.cursor_height = cursor_height;
        for sprite in [
            Sprite::CursorBar,
            Sprite::CursorRect,
            Sprite::CursorHollowRect,
        ] {
            let drawn = rasterize_sprite(sprite, &metrics, CellSpan::One);
            assert_eq!(
                (drawn.bitmap.height(), drawn.offset_y),
                (cursor_height, offset_y),
                "{sprite:?} at {cursor_height} pixels"
            );
        }
    }
}

#[test]
fn underline_cursor_ignores_the_cursor_height() {
    let mut metrics = metrics();
    let full = rasterize_sprite(Sprite::CursorUnderline, &metrics, CellSpan::One);
    metrics.cursor_height = 8;
    assert_eq!(
        rasterize_sprite(Sprite::CursorUnderline, &metrics, CellSpan::One),
        full
    );
}

#[test]
fn overline_above_the_cell_stops_at_the_canvas_edge() {
    let mut metrics = metrics();
    metrics.overline_position = -9;
    let sprite = rasterize_sprite(Sprite::Overline, &metrics, CellSpan::One);
    // The canvas reaches five pixels above the 20-pixel cell.
    assert_eq!(sprite.offset_y, 25);
}

#[test]
fn sprite_characters_are_the_codepoints_ghostty_draws() {
    assert!(SpriteCodepoint::new(0x2500).is_some());
    assert!(SpriteCodepoint::new(0x28FF).is_some());
    assert!(SpriteCodepoint::new(0xE0B0).is_some());
    assert!(SpriteCodepoint::new(u32::from('A')).is_none());
    // Powerline's branch and line-number symbols, and its stylized extras, come from fonts.
    assert!(SpriteCodepoint::new(0xE0A0).is_none());
    assert!(SpriteCodepoint::new(0xE0C0).is_none());
    assert!(SpriteCodepoint::new(0xE0D3).is_none());
}

/// The cell sizes Ghostty 1.4.0 draws its reference images at: width, ascent, descent, and line
/// thickness.
const REFERENCE_SIZES: [(u32, u32, u32, u32); 4] = [
    (18, 30, 6, 4),
    (12, 20, 4, 3),
    (11, 19, 2, 2),
    (9, 15, 2, 1),
];

/// The first codepoints of the 256-codepoint pages Ghostty's reference images cover.
const REFERENCE_PAGES: [u32; 9] = [
    0x2500, 0x2800, 0xE000, 0xF500, 0xF600, 0x1CC00, 0x1CD00, 0x1CE00, 0x1FB00,
];

/// Sprites with anti-aliased curves or diagonals, which `tiny-skia` rasterizes instead of z2d.
const PATH_SPRITES: [RangeInclusive<u32>; 18] = [
    0x256D..=0x2573,
    0x25E2..=0x25E5,
    0x25F8..=0x25FA,
    0x25FF..=0x25FF,
    0xE0B0..=0xE0BF,
    0xE0D2..=0xE0D2,
    0xE0D4..=0xE0D4,
    0xF5D6..=0xF60D,
    0x1CC30..=0x1CC3F,
    0x1CE00..=0x1CE01,
    0x1CE0B..=0x1CE0C,
    0x1FB3C..=0x1FB6F,
    0x1FB98..=0x1FB9F,
    0x1FBA0..=0x1FBAE,
    0x1FBBD..=0x1FBBF,
    0x1FBD0..=0x1FBDF,
    0x1FBE0..=0x1FBE3,
    0x1FBE8..=0x1FBEF,
];

/// The largest difference from Ghostty a path sprite's pixel may show: four of z2d's 16
/// samples, as measured.
const PATH_PIXEL_DELTA_MAX: u8 = 64;

/// A path sprite pixel off by more than one sample counts against the edge budget below.
const PATH_EDGE_DELTA: u8 = 16;

/// The share of a path sprite's canvas that may be off by more than [`PATH_EDGE_DELTA`];
/// measured at 0.0172, for the outlined circle halves U+1CE00 and U+1CE01 in an 11 by 21 cell.
const PATH_EDGE_FRACTION_MAX: f64 = 0.02;

struct Reference {
    width: usize,
    pixels: Vec<u8>,
}

impl Reference {
    fn load(page: u32, (cell_width, ascent, descent, thickness): (u32, u32, u32, u32)) -> Self {
        let name = format!(
            "U+{page:X}...U+{:X}-{cell_width}x{}+{thickness}.png",
            page + 0xFF,
            ascent + descent
        );
        let path: PathBuf = [
            env!("CARGO_MANIFEST_DIR"),
            "testdata",
            "ghostty-sprites",
            &name,
        ]
        .iter()
        .collect();
        let decoder = png::Decoder::new(BufReader::new(File::open(&path).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!(info.color_type, png::ColorType::Grayscale, "{name}");
        pixels.truncate(info.buffer_size());
        Self {
            width: info.width as usize,
            pixels,
        }
    }

    /// The canvas a codepoint occupies in its page's 16 by 16 grid.
    fn canvas(
        &self,
        page: u32,
        codepoint: u32,
        canvas_width: usize,
        canvas_height: usize,
    ) -> Vec<u8> {
        let index = (codepoint - page) as usize;
        let (left, top) = ((index % 16) * canvas_width, (index / 16) * canvas_height);
        (0..canvas_height)
            .flat_map(|row| {
                let start = (top + row) * self.width + left;
                self.pixels[start..start + canvas_width].iter().copied()
            })
            .collect()
    }
}

/// A sprite drawn back onto its untrimmed canvas, as Ghostty's reference images hold it; blank
/// for codepoints fonts draw.
fn padded_sprite(codepoint: u32, metrics: &CellMetrics) -> Vec<u8> {
    let (width, height) = (metrics.cell_width as usize, metrics.cell_height as usize);
    let (padding_x, padding_y) = (width / 4, height / 4);
    let canvas_width = width + 2 * padding_x;
    let mut canvas = vec![OFF; canvas_width * (height + 2 * padding_y)];
    let Some(codepoint) = SpriteCodepoint::new(codepoint) else {
        return canvas;
    };
    let sprite = rasterize_sprite(Sprite::Codepoint(codepoint), metrics, CellSpan::One);
    if sprite.bitmap.width() == 0 {
        return canvas;
    }
    let left = usize::try_from(sprite.offset_x + i32::try_from(padding_x).unwrap()).unwrap();
    let top =
        usize::try_from(i32::try_from(height + padding_y).unwrap() - sprite.offset_y).unwrap();
    for (row, pixels) in rows(&sprite).iter().enumerate() {
        let start = (top + row) * canvas_width + left;
        canvas[start..start + pixels.len()].copy_from_slice(pixels);
    }
    canvas
}

/// Why a sprite's canvas differs from Ghostty's beyond what its kind of sprite allows.
fn mismatch(codepoint: u32, ours: &[u8], theirs: &[u8]) -> Option<String> {
    let deltas: Vec<u8> = ours
        .iter()
        .zip(theirs)
        .map(|(a, b)| a.abs_diff(*b))
        .collect();
    let largest = deltas.iter().copied().max().unwrap_or(0);
    let off_edges = deltas
        .iter()
        .filter(|delta| **delta > PATH_EDGE_DELTA)
        .count();
    #[allow(
        clippy::cast_precision_loss,
        reason = "canvases hold a few thousand pixels"
    )]
    let off_edge_fraction = off_edges as f64 / deltas.len() as f64;
    let path = PATH_SPRITES.iter().any(|range| range.contains(&codepoint));
    let fails = if path {
        largest > PATH_PIXEL_DELTA_MAX || off_edge_fraction > PATH_EDGE_FRACTION_MAX
    } else {
        largest > 0
    };
    fails.then(|| {
        format!(
            "U+{codepoint:X}: off by up to {largest}, {off_edges} pixels by more than {PATH_EDGE_DELTA}"
        )
    })
}

#[test]
fn sprites_match_ghostty_reference_images() {
    let mut failures = Vec::new();
    for size in REFERENCE_SIZES {
        let (cell_width, ascent, descent, thickness) = size;
        let metrics = CellMetrics::from_face_metrics(&face_metrics(
            f64::from(cell_width),
            f64::from(ascent),
            f64::from(descent),
            Some(f64::from(thickness)),
        ));
        let canvas_width = (cell_width + 2 * (cell_width / 4)) as usize;
        let canvas_height = (metrics.cell_height + 2 * (metrics.cell_height / 4)) as usize;
        for page in REFERENCE_PAGES {
            let reference = Reference::load(page, size);
            failures.extend((page..=page + 0xFF).filter_map(|codepoint| {
                let theirs = reference.canvas(page, codepoint, canvas_width, canvas_height);
                mismatch(codepoint, &padded_sprite(codepoint, &metrics), &theirs)
                    .map(|failure| format!("{failure} at {size:?}"))
            }));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
