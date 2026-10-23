//! The coverage canvas sprites draw on: the sprite's cells plus a quarter cell of padding on every
//! side, so sprites can reach slightly outside their cells.
//!
//! Ported from Ghostty 1.3.1's `src/font/sprite/canvas.zig` (see `LICENSE-GHOSTTY`). Pixels and
//! rectangles are written directly, as Ghostty writes them. Paths, which Ghostty rasterizes with
//! z2d, are anti-aliased by `tiny-skia` after flattening their curves, then requantized and
//! composited as z2d draws, which keeps their edges within a few samples of Ghostty's.

use std::ops::Range;

use tiny_skia::{
    FillRule, LineCap, LineJoin, Mask, Path, PathBuilder, PathSegment, Point, Stroke, Transform,
};

use super::{RasterizedSprite, geometry::whole};
use crate::atlas::{AtlasFormat, Bitmap};

/// Coverage values Ghostty's sprites draw with.
pub(super) struct Shade;

impl Shade {
    pub(super) const OFF: u8 = 0x00;
    pub(super) const LIGHT: u8 = 0x40;
    pub(super) const MEDIUM: u8 = 0x80;
    pub(super) const DARK: u8 = 0xC0;
    pub(super) const ON: u8 = 0xFF;
}

/// z2d's miter limit, which every Ghostty stroke uses.
const MITER_LIMIT: f32 = 10.0;

/// z2d keeps only butt caps and miter joins for strokes thinner than this.
const STROKE_STYLED_WIDTH_MIN: f64 = 2.0;

/// A path in cell coordinates, with z2d's path semantics where they differ from `tiny-skia`'s.
#[derive(Clone, Default)]
pub(super) struct SpritePath {
    builder: PathBuilder,
}

impl SpritePath {
    pub(super) fn move_to(&mut self, x: f64, y: f64) {
        self.builder.move_to(narrow(x), narrow(y));
    }

    /// Starts the path at the point when it has none yet, as z2d does.
    pub(super) fn line_to(&mut self, x: f64, y: f64) {
        if self.builder.is_empty() {
            self.move_to(x, y);
        } else {
            self.builder.line_to(narrow(x), narrow(y));
        }
    }

    pub(super) fn curve_to(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, x: f64, y: f64) {
        self.builder.cubic_to(
            narrow(x1),
            narrow(y1),
            narrow(x2),
            narrow(y2),
            narrow(x),
            narrow(y),
        );
    }

    /// Adds a closed circle; a radius that is not positive adds nothing.
    pub(super) fn circle(&mut self, x: f64, y: f64, radius: f64) {
        self.builder
            .push_circle(narrow(x), narrow(y), narrow(radius));
    }

    pub(super) fn close(&mut self) {
        self.builder.close();
    }

    /// The path with its curves flattened, as z2d rasterizes them.
    fn finish(self) -> Option<Path> {
        flatten(&self.builder.finish()?)
    }
}

/// How far the lines that replace a curve may stray from it: z2d's default tolerance. z2d
/// fills and strokes these lines, so stroked curves join their segments with miters, as here.
const CURVE_TOLERANCE: f32 = 0.1;

/// Halvings of a curve, at most, while flattening it.
const CURVE_SUBDIVISIONS_MAX: u8 = 16;

/// `path` with every curve replaced by lines within [`CURVE_TOLERANCE`] of it.
fn flatten(path: &Path) -> Option<Path> {
    let mut builder = PathBuilder::new();
    let mut last = Point::zero();
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(point) => {
                builder.move_to(point.x, point.y);
                last = point;
            }
            PathSegment::LineTo(point) => {
                builder.line_to(point.x, point.y);
                last = point;
            }
            PathSegment::QuadTo(control, point) => {
                // The cubic through the same points traces the same curve.
                let cubic = [
                    last,
                    lerp(last, control, 2.0 / 3.0),
                    lerp(point, control, 2.0 / 3.0),
                    point,
                ];
                flatten_cubic(&mut builder, cubic, 0);
                last = point;
            }
            PathSegment::CubicTo(first, second, point) => {
                flatten_cubic(&mut builder, [last, first, second, point], 0);
                last = point;
            }
            PathSegment::Close => builder.close(),
        }
    }
    builder.finish()
}

/// Halves the curve until both control points lie within the tolerance of its chord, then
/// draws the chord.
fn flatten_cubic(builder: &mut PathBuilder, [start, first, second, end]: [Point; 4], halvings: u8) {
    let flat = |control: Point| distance_to_segment(control, start, end) < CURVE_TOLERANCE;
    if halvings >= CURVE_SUBDIVISIONS_MAX || (flat(first) && flat(second)) {
        builder.line_to(end.x, end.y);
        return;
    }
    let middle = |from: Point, to: Point| lerp(from, to, 0.5);
    let start_first = middle(start, first);
    let first_second = middle(first, second);
    let second_end = middle(second, end);
    let left = middle(start_first, first_second);
    let right = middle(first_second, second_end);
    let split = middle(left, right);
    flatten_cubic(builder, [start, start_first, left, split], halvings + 1);
    flatten_cubic(builder, [split, right, second_end, end], halvings + 1);
}

fn lerp(from: Point, to: Point, t: f32) -> Point {
    Point::from_xy(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t)
}

fn distance_to_segment(point: Point, start: Point, end: Point) -> f32 {
    let segment = end - start;
    let length_squared = segment.dot(segment);
    let along = if length_squared > 0.0 {
        ((point - start).dot(segment) / length_squared).clamp(0.0, 1.0)
    } else {
        0.0
    };
    point.distance(lerp(start, end, along))
}

/// Converts a cell coordinate to `tiny-skia`'s precision.
#[allow(
    clippy::cast_possible_truncation,
    reason = "sprite coordinates fit an f32"
)]
fn narrow(value: f64) -> f32 {
    value as f32
}

/// Rows and columns at each canvas edge left out of the sprite.
#[derive(Clone, Copy, Default)]
struct Clip {
    top: u32,
    bottom: u32,
    left: u32,
    right: u32,
}

pub(super) struct Canvas {
    width: u32,
    height: u32,
    padding_x: u32,
    padding_y: u32,
    clip: Clip,
    mask: Mask,
}

impl Canvas {
    /// A blank canvas for a sprite `width` by `height` pixels, or `None` when either is zero.
    pub(super) fn new(width: u32, height: u32) -> Option<Self> {
        let padding_x = width / 4;
        let padding_y = height / 4;
        let mask = Mask::new(
            width.checked_add(padding_x.checked_mul(2)?)?,
            height.checked_add(padding_y.checked_mul(2)?)?,
        )?;
        Some(Self {
            width,
            height,
            padding_x,
            padding_y,
            clip: Clip::default(),
            mask,
        })
    }

    /// The sprite's width: its cells, without padding.
    pub(super) fn width(&self) -> u32 {
        self.width
    }

    /// The sprite's height: its cells, without padding.
    pub(super) fn height(&self) -> u32 {
        self.height
    }

    /// Padding above and below the sprite's cells.
    pub(super) fn padding_y(&self) -> u32 {
        self.padding_y
    }

    /// Sets one pixel given in cell coordinates; pixels off the canvas are ignored.
    pub(super) fn pixel(&mut self, x: i32, y: i32, alpha: u8) {
        let columns = self.columns(x, 1);
        let rows = self.rows(y, 1);
        if columns.is_empty() || rows.is_empty() {
            return;
        }
        let index = rows.start * self.stride() + columns.start;
        self.mask.data_mut()[index] = alpha;
    }

    /// Sets the pixels of a rectangle given in cell coordinates, clipped to the canvas.
    pub(super) fn fill_rect(&mut self, x: i32, y: i32, width: i32, height: i32, alpha: u8) {
        let columns = self.columns(x, width);
        let rows = self.rows(y, height);
        let stride = self.stride();
        let data = self.mask.data_mut();
        for row in rows {
            data[row * stride + columns.start..row * stride + columns.end].fill(alpha);
        }
    }

    /// Sets the pixels between two corners given in cell coordinates, in either order.
    pub(super) fn fill_box(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, alpha: u8) {
        self.fill_rect(
            x0.min(x1),
            y0.min(y1),
            x0.max(x1).saturating_sub(x0.min(x1)),
            y0.max(y1).saturating_sub(y0.min(y1)),
            alpha,
        );
    }

    /// Fills a closed path with anti-aliased edges.
    pub(super) fn fill_path(&mut self, path: SpritePath, alpha: u8) {
        if let Some(opacity) = path.finish().and_then(|path| self.opacity(&path)) {
            self.paint(&opacity, alpha);
        }
    }

    pub(super) fn triangle(&mut self, points: [(f64, f64); 3], alpha: u8) {
        let mut path = SpritePath::default();
        for (x, y) in points {
            path.line_to(x, y);
        }
        path.close();
        self.fill_path(path, alpha);
    }

    /// Strokes a path `width` pixels wide, centered on the path, with z2d's joins.
    pub(super) fn stroke_path(&mut self, path: SpritePath, width: f64, cap: LineCap) {
        let outline = path
            .finish()
            .and_then(|path| stroke_outline(&path, width, cap));
        if let Some(opacity) = outline.and_then(|outline| self.opacity(&outline)) {
            self.paint(&opacity, Shade::ON);
        }
    }

    /// Strokes a straight line with butt caps.
    pub(super) fn line(&mut self, from: (f64, f64), to: (f64, f64), thickness: f64) {
        let mut path = SpritePath::default();
        path.move_to(from.0, from.1);
        path.line_to(to.0, to.1);
        self.stroke_path(path, thickness, LineCap::Butt);
    }

    /// Strokes only the half of a `width`-wide stroke that falls inside the path closed on
    /// itself, as Ghostty's inner stroke does.
    pub(super) fn inner_stroke_path(&mut self, path: SpritePath, width: f64) {
        let mut closed = path.clone();
        closed.close();
        let (Some(closed), Some(open)) = (closed.finish(), path.finish()) else {
            return;
        };
        let Some(outline) = stroke_outline(&open, width * 2.0, LineCap::Butt) else {
            return;
        };
        let (Some(mut inside), Some(stroke)) = (self.opacity(&closed), self.opacity(&outline))
        else {
            return;
        };
        // Ghostty multiplies the two in floating point.
        for (inside, stroke) in inside.data_mut().iter_mut().zip(stroke.data()) {
            let full = f64::from(Shade::ON);
            let product = full * (f64::from(*stroke) / full) * (f64::from(*inside) / full);
            *inside = u8::try_from(whole(product.round())).unwrap_or(Shade::ON);
        }
        self.paint(&inside, Shade::ON);
    }

    /// Inverts every pixel, padding included.
    pub(super) fn invert(&mut self) {
        for pixel in self.mask.data_mut() {
            *pixel = Shade::ON - *pixel;
        }
    }

    /// Mirrors the canvas across its vertical center line.
    pub(super) fn flip_horizontal(&mut self) {
        let stride = self.stride();
        for row in self.mask.data_mut().chunks_exact_mut(stride) {
            row.reverse();
        }
        std::mem::swap(&mut self.clip.left, &mut self.clip.right);
    }

    /// Leaves the padding out of the sprite, so nothing drawn outside its cells shows.
    pub(super) fn clip_to_cells(&mut self) {
        self.clip = Clip {
            top: self.padding_y,
            bottom: self.padding_y,
            left: self.padding_x,
            right: self.padding_x,
        };
    }

    /// Trims empty rows and columns inside the clip from every edge and returns the remaining
    /// pixels with their position relative to the cell.
    pub(super) fn into_sprite(self) -> RasterizedSprite {
        let stride = self.stride();
        let height = self.mask.height() as usize;
        let pixels = self.mask.data();
        let mut rows = clip_range(self.clip.top, self.clip.bottom, height);
        let mut columns = clip_range(self.clip.left, self.clip.right, stride);
        let row_is_empty = |row: usize, columns: &Range<usize>| {
            pixels[row * stride + columns.start..row * stride + columns.end]
                .iter()
                .all(|pixel| *pixel == Shade::OFF)
        };
        while !rows.is_empty() && row_is_empty(rows.start, &columns) {
            rows.start += 1;
        }
        while !rows.is_empty() && row_is_empty(rows.end - 1, &columns) {
            rows.end -= 1;
        }
        let column_is_empty = |column: usize| {
            rows.clone()
                .all(|row| pixels[row * stride + column] == Shade::OFF)
        };
        while !columns.is_empty() && column_is_empty(columns.start) {
            columns.start += 1;
        }
        while !columns.is_empty() && column_is_empty(columns.end - 1) {
            columns.end -= 1;
        }

        let mut region = Vec::with_capacity(rows.len() * columns.len());
        for row in rows.clone() {
            region.extend_from_slice(
                &pixels[row * stride + columns.start..row * stride + columns.end],
            );
        }
        let region_width = u32::try_from(columns.len()).unwrap_or(0);
        let region_height = u32::try_from(rows.len()).unwrap_or(0);
        let bitmap = Bitmap::new(region_width, region_height, AtlasFormat::Grayscale, region)
            .unwrap_or_else(|_| Bitmap::empty(AtlasFormat::Grayscale));
        let clip_left = u32::try_from(columns.start).unwrap_or(0);
        let clip_bottom = self
            .mask
            .height()
            .saturating_sub(u32::try_from(rows.end).unwrap_or(0));
        RasterizedSprite {
            bitmap,
            offset_x: signed(clip_left) - signed(self.padding_x),
            offset_y: signed(region_height.saturating_add(clip_bottom)) - signed(self.padding_y),
        }
    }

    fn stride(&self) -> usize {
        self.mask.width() as usize
    }

    fn columns(&self, x: i32, width: i32) -> Range<usize> {
        canvas_range(x, width, self.padding_x, self.mask.width())
    }

    fn rows(&self, y: i32, height: i32) -> Range<usize> {
        canvas_range(y, height, self.padding_y, self.mask.height())
    }

    /// Cell coordinates to canvas coordinates.
    fn transform(&self) -> Transform {
        #[allow(
            clippy::cast_precision_loss,
            reason = "padding is a fraction of a cell"
        )]
        Transform::from_translate(self.padding_x as f32, self.padding_y as f32)
    }

    /// A filled path's opacity on a blank canvas-sized mask, on z2d's scale.
    ///
    /// Both rasterizers sample a pixel on four rows at quarter-pixel steps, but z2d draws `n` of
    /// the 16 samples at `16 * n - 1`, while `tiny-skia` lands within a few values of `16 * n`.
    fn opacity(&self, path: &Path) -> Option<Mask> {
        let mut mask = Mask::new(self.mask.width(), self.mask.height())?;
        mask.fill_path(path, FillRule::Winding, true, self.transform());
        for pixel in mask.data_mut() {
            let samples = (u16::from(*pixel) + 8) / 16;
            *pixel = match samples {
                0 => Shade::OFF,
                16.. => Shade::ON,
                partial => u8::try_from(partial * 16 - 1).unwrap_or(Shade::ON),
            };
        }
        Some(mask)
    }

    /// Draws `alpha` over the canvas through `opacity`, with z2d's integer source-over.
    fn paint(&mut self, opacity: &Mask, alpha: u8) {
        for (pixel, opacity) in self.mask.data_mut().iter_mut().zip(opacity.data()) {
            let source = match *opacity {
                Shade::OFF => continue,
                Shade::ON => alpha,
                partial => multiply(alpha, partial),
            };
            let over = u16::from(source) + u16::from(*pixel) - u16::from(multiply(source, *pixel));
            *pixel = u8::try_from(over).unwrap_or(Shade::ON);
        }
    }
}

/// The filled outline of a stroke. z2d strokes thinner than two pixels with butt caps whatever
/// cap was asked for, and joins with miters limited at ten.
fn stroke_outline(path: &Path, width: f64, cap: LineCap) -> Option<Path> {
    let stroke = Stroke {
        width: narrow(width),
        miter_limit: MITER_LIMIT,
        line_cap: if width >= STROKE_STYLED_WIDTH_MIN {
            cap
        } else {
            LineCap::Butt
        },
        line_join: LineJoin::Miter,
        dash: None,
    };
    path.stroke(&stroke, 1.0)
}

/// The product of two coverages, truncated as z2d's integer compositing truncates.
fn multiply(left: u8, right: u8) -> u8 {
    let product = u16::from(left) * u16::from(right) / 255;
    u8::try_from(product).unwrap_or(u8::MAX)
}

/// The canvas indices a span covers after shifting cell coordinates by the padding.
fn canvas_range(start: i32, length: i32, padding: u32, limit: u32) -> Range<usize> {
    let start = i64::from(start) + i64::from(padding);
    let end = start + i64::from(length.max(0));
    let clamp = |value: i64| usize::try_from(value.clamp(0, i64::from(limit))).unwrap_or(0);
    let (start, end) = (clamp(start), clamp(end));
    start..end.max(start)
}

/// The indices between `before` leading and `after` trailing clipped ones.
fn clip_range(before: u32, after: u32, length: usize) -> Range<usize> {
    let start = (before as usize).min(length);
    let end = length.saturating_sub(after as usize).max(start);
    start..end
}

pub(super) fn signed(value: u32) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}
