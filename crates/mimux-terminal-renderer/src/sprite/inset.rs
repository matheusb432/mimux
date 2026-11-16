//! Moves a flattened path's lines toward its inside, which Ghostty 1.4.0's inner strokes stroke
//! instead of the path itself.
//!
//! Follows the behavior of z2d's path offset, which Ghostty 1.4.0's `src/font/sprite/canvas.zig`
//! calls: each segment shifts along its normal, neighbouring segments meet where their shifted
//! lines cross, and an open path's ends shift straight out from their segments.

use tiny_skia::{Path, PathBuilder, PathSegment};

use super::canvas::narrow;

/// `path`'s contours moved `distance` toward their inside: a closed contour toward the side it
/// turns to at its leftmost vertex, an open one toward the side of its first turn, or its right
/// when it never turns. `path` holds lines only, as flattening leaves it.
pub(super) fn inset_path(path: &Path, distance: f64) -> Option<Path> {
    let mut builder = PathBuilder::new();
    for contour in contours(path) {
        contour.inset(distance, &mut builder);
    }
    builder.finish()
}

#[derive(Clone, Copy, Debug)]
struct Vector {
    x: f64,
    y: f64,
}

impl Vector {
    fn from_point(point: tiny_skia::Point) -> Self {
        Self {
            x: f64::from(point.x),
            y: f64::from(point.y),
        }
    }

    fn offset(self, by: Self, scale: f64) -> Self {
        Self {
            x: self.x + by.x * scale,
            y: self.y + by.y * scale,
        }
    }
}

/// Which way a contour bends, as seen on the canvas, whose y axis points down.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Turn {
    Clockwise,
    Counterclockwise,
}

/// A segment's unit direction; axis-aligned ones are exact.
#[derive(Clone, Copy, Debug)]
struct Direction(Vector);

impl Direction {
    /// The direction from `from` to `to`, or `None` when they are the same point.
    fn between(from: Vector, to: Vector) -> Option<Self> {
        let (dx, dy) = (to.x - from.x, to.y - from.y);
        let unit = match (dx == 0.0, dy == 0.0) {
            (true, true) => return None,
            (true, false) => Vector {
                x: 0.0,
                y: dy.signum(),
            },
            (false, true) => Vector {
                x: dx.signum(),
                y: 0.0,
            },
            (false, false) => {
                let length = dx.hypot(dy);
                Vector {
                    x: dx / length,
                    y: dy / length,
                }
            }
        };
        Some(Self(unit))
    }

    /// The turn from this direction to `next`, or `None` when they lie on one line. Components
    /// within a rounding error of this direction's count as equal to them.
    fn turn_to(self, next: Self) -> Option<Turn> {
        let snap = |own: f64, other: f64| {
            if (other - own).abs() > f64::EPSILON {
                other
            } else {
                own
            }
        };
        let (Self(own), Self(other)) = (self, next);
        let cross = own.y * snap(own.x, other.x) - snap(own.y, other.y) * own.x;
        if cross < 0.0 {
            Some(Turn::Clockwise)
        } else if cross > 0.0 {
            Some(Turn::Counterclockwise)
        } else {
            None
        }
    }

    /// The unit normal pointing to the inside of a contour that bends `turn`.
    fn inward_normal(self, turn: Turn) -> Vector {
        let Self(Vector { x, y }) = self;
        match turn {
            Turn::Clockwise => Vector { x: -y, y: x },
            Turn::Counterclockwise => Vector { x: y, y: -x },
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Segment {
    start: Vector,
    end: Vector,
    /// The direction of the first of the collinear pieces merged into this segment.
    direction: Direction,
}

impl Segment {
    /// The point `distance` inward of `point`, along this segment's normal.
    fn shift(self, point: Vector, distance: f64, turn: Turn) -> Vector {
        point.offset(self.direction.inward_normal(turn), distance)
    }

    /// Where this segment's shifted line crosses the shifted line of `next`, the segment after
    /// it.
    fn join(self, next: Self, distance: f64, turn: Turn) -> Vector {
        let end = self.shift(self.end, distance, turn);
        let start = next.shift(next.start, distance, turn);
        let (Direction(incoming), Direction(outgoing)) = (self.direction, next.direction);
        let divisor = incoming.x * outgoing.y - incoming.y * outgoing.x;
        if divisor == 0.0 {
            return end;
        }
        let along = ((start.x - end.x) * outgoing.y - (start.y - end.y) * outgoing.x) / divisor;
        end.offset(incoming, along)
    }
}

/// A contour without zero-length segments, each run of collinear segments merged into one.
struct Contour {
    segments: Vec<Segment>,
    closed: bool,
}

impl Contour {
    fn inset(&self, distance: f64, builder: &mut PathBuilder) {
        let points = if self.closed {
            self.closed_points(distance)
        } else {
            self.open_points(distance)
        };
        let mut points = points.into_iter();
        let Some(first) = points.next() else {
            return;
        };
        builder.move_to(narrow(first.x), narrow(first.y));
        for point in points {
            builder.line_to(narrow(point.x), narrow(point.y));
        }
        if self.closed {
            builder.close();
        }
    }

    /// One corner per vertex, starting at the leftmost, whose turn tells the inside.
    fn closed_points(&self, distance: f64) -> Vec<Vector> {
        let count = self.segments.len();
        let leftmost = self
            .segments
            .iter()
            .enumerate()
            .fold(0, |leftmost, (index, segment)| {
                if segment.start.x < self.segments[leftmost].start.x {
                    index
                } else {
                    leftmost
                }
            });
        let previous = |index: usize| self.segments[(index + count - 1) % count];
        let Some(turn) = previous(leftmost)
            .direction
            .turn_to(self.segments[leftmost].direction)
        else {
            return Vec::new();
        };
        (0..count)
            .map(|step| {
                let index = (leftmost + step) % count;
                previous(index).join(self.segments[index], distance, turn)
            })
            .collect()
    }

    fn open_points(&self, distance: f64) -> Vec<Vector> {
        let (Some(first), Some(last)) = (self.segments.first(), self.segments.last()) else {
            return Vec::new();
        };
        let turn = self
            .segments
            .windows(2)
            .find_map(|pair| pair[0].direction.turn_to(pair[1].direction))
            .unwrap_or(Turn::Clockwise);
        let corners = self
            .segments
            .windows(2)
            .map(|pair| pair[0].join(pair[1], distance, turn));
        std::iter::once(first.shift(first.start, distance, turn))
            .chain(corners)
            .chain(std::iter::once(last.shift(last.end, distance, turn)))
            .collect()
    }
}

/// Collects a contour's points as z2d's offset reads them.
struct ContourBuilder {
    start: Vector,
    segments: Vec<Segment>,
}

impl ContourBuilder {
    fn new(start: Vector) -> Self {
        Self {
            start,
            segments: Vec::new(),
        }
    }

    fn line_to(&mut self, point: Vector) {
        let last = self
            .segments
            .last()
            .map_or(self.start, |segment| segment.end);
        let Some(direction) = Direction::between(last, point) else {
            return;
        };
        if let Some(previous) = self.segments.last_mut()
            && previous.direction.turn_to(direction).is_none()
        {
            previous.end = point;
            return;
        }
        self.segments.push(Segment {
            start: last,
            end: point,
            direction,
        });
    }

    fn finish_open(self) -> Option<Contour> {
        (!self.segments.is_empty()).then_some(Contour {
            segments: self.segments,
            closed: false,
        })
    }

    /// The contour closed back to its start, or `None` when it encloses nothing.
    fn finish_closed(mut self) -> Option<Contour> {
        self.line_to(self.start);
        // A start on a straight run is no vertex.
        while self.segments.len() > 1 {
            let (first, last) = (self.segments[0], self.segments[self.segments.len() - 1]);
            if last.direction.turn_to(first.direction).is_some() {
                break;
            }
            self.segments.remove(0);
            if let Some(last) = self.segments.last_mut() {
                last.end = first.end;
            }
        }
        (self.segments.len() >= 3).then_some(Contour {
            segments: self.segments,
            closed: true,
        })
    }
}

/// The path's contours; a curve counts as a line to its end, as flattening leaves none.
fn contours(path: &Path) -> Vec<Contour> {
    let mut contours = Vec::new();
    let mut current: Option<ContourBuilder> = None;
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(point) => {
                contours.extend(current.take().and_then(ContourBuilder::finish_open));
                current = Some(ContourBuilder::new(Vector::from_point(point)));
            }
            PathSegment::LineTo(point)
            | PathSegment::QuadTo(_, point)
            | PathSegment::CubicTo(_, _, point) => {
                let point = Vector::from_point(point);
                current
                    .get_or_insert_with(|| ContourBuilder::new(point))
                    .line_to(point);
            }
            PathSegment::Close => {
                contours.extend(current.take().and_then(ContourBuilder::finish_closed));
            }
        }
    }
    contours.extend(current.and_then(ContourBuilder::finish_open));
    contours
}

#[cfg(test)]
mod tests {
    use tiny_skia::{Path, PathBuilder};

    use super::inset_path;

    fn path(points: &[(f32, f32)], closed: bool) -> Path {
        let mut builder = PathBuilder::new();
        builder.move_to(points[0].0, points[0].1);
        for (x, y) in &points[1..] {
            builder.line_to(*x, *y);
        }
        if closed {
            builder.close();
        }
        builder.finish().unwrap()
    }

    fn points(path: &Path) -> Vec<(f32, f32)> {
        path.points()
            .iter()
            .map(|point| (point.x, point.y))
            .collect()
    }

    #[test]
    fn closed_contours_shrink_whichever_way_they_wind() {
        let clockwise = path(&[(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)], true);
        let counterclockwise = path(&[(0.0, 4.0), (4.0, 4.0), (4.0, 0.0), (0.0, 0.0)], true);
        assert_eq!(
            points(&inset_path(&clockwise, 1.0).unwrap()),
            [(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)]
        );
        assert_eq!(
            points(&inset_path(&counterclockwise, 1.0).unwrap()),
            [(1.0, 3.0), (3.0, 3.0), (3.0, 1.0), (1.0, 1.0)]
        );
    }

    #[test]
    fn open_contours_move_toward_their_first_turn_with_square_ends() {
        let bend = path(&[(0.0, 0.0), (2.0, 0.0), (4.0, 0.0), (4.0, 4.0)], false);
        assert_eq!(
            points(&inset_path(&bend, 1.0).unwrap()),
            [(0.0, 1.0), (3.0, 1.0), (3.0, 4.0)]
        );
    }
}
