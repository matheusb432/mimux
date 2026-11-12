//! Draws a frame of Clawd, his props, and his marks on one grid of art pixels, as 8-bit sprites
//! are: he, each prop, each mark, and his badge get a dark outline one art pixel wide over his
//! shadow or the surf's water, then the grid fills whole screen pixels per art pixel.

mod clawd;
mod props;

use std::{collections::HashSet, num::NonZeroUsize};

pub use props::board_top;

use crate::{
    canvas::{Canvas, Rgba, to_f32},
    marks::Mark,
    pose::{Pose, Prop, STAGE_HEIGHT, Side},
    sprites::{self, Sprite},
};

pub const BODY: Rgba = Rgba::rgb(0xd7, 0x77, 0x57);
const BODY_SHADE: Rgba = Rgba::rgb(0xb4, 0x5c, 0x40);
const BODY_LIGHT: Rgba = Rgba::rgb(0xec, 0x9c, 0x7e);
const OUTLINE: Rgba = Rgba::rgb(0x2e, 0x18, 0x10);
const EYE: Rgba = Rgba::rgb(0x1a, 0x12, 0x10);
const WHITE: Rgba = Rgba::rgb(0xff, 0xff, 0xff);
const BLUSH: Rgba = Rgba::rgb(0xf2, 0x8f, 0x8f);
pub const SAND: Rgba = Rgba::rgb(0xf5, 0xe0, 0xdc);
const SHADOW: Rgba = Rgba {
    red: 0,
    green: 0,
    blue: 0,
    alpha: 72,
};
pub const DONE_BADGE: Rgba = Rgba::rgb(0xa6, 0xe3, 0xa1);
const DONE_BADGE_INK: Rgba = Rgba::rgb(0x11, 0x11, 0x1b);

/// An art pixel: its column, its row up from the ground, and its color.
type Cell = (i32, i32, Rgba);

/// How a box of pixels maps to art pixels: whole screen pixels per art pixel, sized so the stage
/// stands twenty art pixels tall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub width_px: usize,
    pub height_px: usize,
    pub scale_px: f32,
    pub screen_scale: f32,
    pub ground_px: f32,
}

impl Layout {
    pub fn new(width_px: usize, height_px: usize) -> Self {
        let stage_height = f32::from(i16::try_from(STAGE_HEIGHT).unwrap_or(i16::MAX));
        let scale_px = (to_f32(height_px) / stage_height).floor().max(1.0);
        Self {
            width_px,
            height_px,
            scale_px,
            screen_scale: 1.0,
            ground_px: to_f32(height_px) - scale_px,
        }
    }

    pub fn width_art(&self) -> f32 {
        to_f32(self.width_px) / self.scale_px
    }
}

pub struct Scene<'marks> {
    pub pose: Pose,
    pub prop: Option<Prop>,
    pub marks: &'marks [Mark],
    pub done_badge: Option<DoneBadge>,
    /// Mimux's server is lost: a cord trails from his back to a plug on the floor.
    pub is_unplugged: bool,
}

/// How many sessions finished a turn the user has not acknowledged, counted on a badge at Clawd's
/// top right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DoneBadge {
    session_count: NonZeroUsize,
}

impl DoneBadge {
    pub fn new(session_count: usize) -> Option<Self> {
        NonZeroUsize::new(session_count).map(|session_count| Self { session_count })
    }

    fn count_sprite(self) -> Sprite {
        sprites::BADGE_COUNTS[self.session_count.get().min(sprites::BADGE_COUNTS.len()) - 1]
    }
}

/// Where the hand on `side` ends, for whatever it holds.
pub(crate) fn hand(pose: &Pose, side: Side) -> (i32, i32) {
    clawd::hand(pose, side)
}

pub(crate) fn paint_into(layout: Layout, scene: &Scene, canvas: &mut Canvas) {
    let mut grid = Grid::for_layout(layout);
    let pose = &scene.pose;
    if let Some(Prop::Surf { wave_phase }) = scene.prop {
        grid.put(props::water(pose, wave_phase));
    } else {
        grid.put(shadow(pose));
    }
    if scene.is_unplugged {
        grid.put_outlined(&props::loose_cord(pose));
    }
    if let Some(prop) = scene.prop {
        for layer in props::behind(pose, prop) {
            grid.put_outlined(&layer);
        }
    }
    grid.put_outlined(&clawd::cells(pose));
    if let Some(prop) = scene.prop {
        for layer in props::in_front(pose, prop) {
            grid.put_outlined(&layer);
        }
    }
    if let Some(done_badge) = scene.done_badge {
        grid.put_outlined(&props::done_badge(pose, done_badge.count_sprite()));
    }
    for mark in scene.marks {
        grid.put_outlined(&props::mark(pose, mark));
    }
    grid.fill(layout, canvas);
}

/// A translucent row on the ground under him, narrower as he rises.
fn shadow(pose: &Pose) -> Vec<Cell> {
    let half = (pose.body.size().0 / 2 - 1 - i32::from(pose.lift) / 2).max(3);
    (pose.x - half..pose.x + half)
        .map(|x| (x, 0, SHADOW))
        .collect()
}

/// The frame in art pixels: its columns from the stage's left and its rows from the lowest row
/// the canvas shows, which may lie under the ground.
struct Grid {
    width: i32,
    row_min: i32,
    row_count: i32,
    cells: Vec<Option<Rgba>>,
}

impl Grid {
    fn for_layout(layout: Layout) -> Self {
        let rows_above = (layout.ground_px / layout.scale_px).ceil();
        let rows_below = ((to_f32(layout.height_px) - layout.ground_px) / layout.scale_px).ceil();
        let width = whole(layout.width_art().ceil());
        let row_min = -whole(rows_below);
        let row_count = whole(rows_above) - row_min;
        let cell_count = usize::try_from(width.max(0) * row_count.max(0)).unwrap_or(0);
        Self {
            width,
            row_min,
            row_count,
            cells: vec![None; cell_count],
        }
    }

    fn index(&self, (x, y): (i32, i32)) -> Option<usize> {
        let row = y - self.row_min;
        let is_inside = (0..self.width).contains(&x) && (0..self.row_count).contains(&row);
        is_inside
            .then(|| usize::try_from(row * self.width + x).ok())
            .flatten()
    }

    fn put(&mut self, cells: impl IntoIterator<Item = Cell>) {
        for (x, y, color) in cells {
            if let Some(index) = self.index((x, y)) {
                self.cells[index] = Some(color);
            }
        }
    }

    /// Paints a layer over a ring of outline, one art pixel wide, around it.
    fn put_outlined(&mut self, layer: &[Cell]) {
        let painted: HashSet<(i32, i32)> = layer.iter().map(|&(x, y, _)| (x, y)).collect();
        let ring: HashSet<(i32, i32)> = painted
            .iter()
            .flat_map(|&(x, y)| [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)])
            .filter(|neighbor| !painted.contains(neighbor))
            .collect();
        self.put(ring.into_iter().map(|(x, y)| (x, y, OUTLINE)));
        self.put(layer.iter().copied());
    }

    /// Fills the canvas with the grid, a rectangle per run of one color along each row.
    fn fill(&self, layout: Layout, canvas: &mut Canvas) {
        let scale = layout.scale_px;
        for row in 0..self.row_count {
            let y = self.row_min + row;
            let top = layout.ground_px - to_f32_art(y + 1) * scale;
            let bottom = layout.ground_px - to_f32_art(y) * scale;
            for (run, color) in self.runs(y) {
                let left = to_f32_art(run.start) * scale;
                canvas.fill_rect(left, top, to_f32_art(run.end) * scale, bottom, color);
            }
        }
    }

    /// The painted runs of one color along row `y`.
    fn runs(&self, y: i32) -> Vec<(std::ops::Range<i32>, Rgba)> {
        let color_at = |column: i32| self.index((column, y)).and_then(|index| self.cells[index]);
        let mut runs = Vec::new();
        let mut column = 0;
        while column < self.width {
            let color = color_at(column);
            let start = column;
            column += 1;
            while column < self.width && color_at(column) == color {
                column += 1;
            }
            if let Some(color) = color {
                runs.push((start..column, color));
            }
        }
        runs
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "grid sizes are whole numbers of art pixels far inside i32"
)]
fn whole(value: f32) -> i32 {
    value as i32
}

fn to_f32_art(value: i32) -> f32 {
    f32::from(i16::try_from(value).unwrap_or(if value < 0 { i16::MIN } else { i16::MAX }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        marks::{Anchor, Glyph},
        pose::{Arm, Eyes, Facing, Legs, Side},
    };

    fn paint(layout: Layout, scene: &Scene) -> Canvas {
        let mut canvas = Canvas::new(layout.width_px, layout.height_px);
        paint_into(layout, scene, &mut canvas);
        canvas
    }

    fn scene(pose: Pose) -> Scene<'static> {
        Scene {
            pose,
            prop: None,
            marks: &[],
            done_badge: None,
            is_unplugged: false,
        }
    }

    fn pixels_of(canvas: &Canvas, color: Rgba) -> Vec<(usize, usize)> {
        (0..canvas.height_px())
            .flat_map(|y| (0..canvas.width_px()).map(move |x| (x, y)))
            .filter(|&(x, y)| canvas.pixel(x, y) == color)
            .collect()
    }

    #[test]
    fn a_frame_maps_twenty_art_pixels_to_its_height() {
        let layout = Layout::new(288, 80);

        assert!((layout.scale_px - 4.0).abs() < f32::EPSILON);
        assert!((layout.width_art() - 72.0).abs() < f32::EPSILON);
    }

    #[test]
    fn clawd_stands_as_the_logo_lit_on_top_shaded_below_and_outlined() {
        let layout = Layout::new(288, 80);
        let canvas = paint(layout, &scene(Pose::standing(20)));
        let scale = 4;
        let ground = 76;
        let body_left = (20 - 6) * scale;
        let body_bottom = ground - 2 * scale;
        let body_top = body_bottom - 8 * scale;

        assert_eq!(canvas.pixel(body_left + 1, body_top + 1), BODY_LIGHT);
        assert_eq!(canvas.pixel(body_left + 1, body_bottom - 1), BODY_SHADE);
        assert_eq!(canvas.pixel(body_left + 1, body_top + 2 * scale), BODY);
        assert_eq!(canvas.pixel(body_left + 1, body_top - 1), OUTLINE);
        let eye_column = body_left + 2 * scale;
        assert_eq!(canvas.pixel(eye_column + 1, body_top + 2 * scale + 1), EYE);
    }

    #[test]
    fn every_pixel_he_paints_belongs_to_a_whole_art_pixel() {
        let layout = Layout::new(288, 80);
        let mut pose = Pose::standing(30);
        pose.facing = Facing::Right;
        pose.arms = [Arm::Upright, Arm::Press];
        pose.eyes = Eyes::Wide;
        pose.lift = 3;
        let marks = [Mark::over_head(Glyph::Question, BODY, 2)];
        let canvas = paint(
            layout,
            &Scene {
                marks: &marks,
                done_badge: DoneBadge::new(4),
                is_unplugged: true,
                ..scene(pose)
            },
        );
        for y in 0..canvas.height_px() {
            for x in 0..canvas.width_px() {
                let cell_origin = (x - x % 4, y - y % 4);
                assert_eq!(
                    canvas.pixel(x, y),
                    canvas.pixel(cell_origin.0, cell_origin.1)
                );
            }
        }
    }

    #[test]
    fn facing_a_side_moves_his_eyes_toward_it_and_tucks_his_far_arm_behind() {
        let layout = Layout::new(288, 80);
        let eye_columns = |facing| {
            let mut pose = Pose::standing(20);
            pose.facing = facing;
            let mut columns: Vec<usize> = pixels_of(&paint(layout, &scene(pose)), EYE)
                .into_iter()
                .map(|(x, _)| x)
                .collect();
            columns.dedup();
            columns
        };
        let front = eye_columns(Facing::Front);
        let right = eye_columns(Facing::Right);
        let left = eye_columns(Facing::Left);

        assert!(right.iter().min() > front.iter().min());
        assert!(left.iter().max() < front.iter().max());
        let mut turned = Pose::standing(20);
        turned.facing = Facing::Right;
        let cells = clawd::cells(&turned);
        assert!(cells.iter().all(|&(x, _, _)| x >= 20 - 7));
        assert!(cells.iter().any(|&(x, _, _)| x == 20 + 7));
    }

    #[test]
    fn a_lost_server_trails_a_cord_from_clawds_back_to_a_plug_on_the_floor() {
        let layout = Layout::new(288, 80);
        let mut facing_right = Pose::standing(30);
        facing_right.facing = Facing::Right;
        for (pose, is_behind) in [
            (
                Pose::standing(30),
                Box::new(|x: usize| x > 36 * 4) as Box<dyn Fn(usize) -> bool>,
            ),
            (facing_right, Box::new(|x: usize| x < 24 * 4)),
        ] {
            let canvas = paint(
                layout,
                &Scene {
                    is_unplugged: true,
                    ..scene(pose)
                },
            );
            let plug = pixels_of(&canvas, props_lid());
            assert_ne!(plug, [] as [(usize, usize); 0]);
            assert!(plug.iter().all(|&(x, _)| is_behind(x)));
        }
        assert_eq!(
            pixels_of(&paint(layout, &scene(Pose::standing(30))), props_lid()),
            [] as [(usize, usize); 0]
        );
    }

    fn props_lid() -> Rgba {
        Rgba::rgb(0xb9, 0xbd, 0xc7)
    }

    #[test]
    fn a_done_badge_sits_off_his_top_right_and_keeps_its_shape_as_he_squashes() {
        let layout = Layout::new(288, 80);
        let badge = |pose: Pose| {
            let canvas = paint(
                layout,
                &Scene {
                    done_badge: DoneBadge::new(3),
                    ..scene(pose)
                },
            );
            pixels_of(&canvas, DONE_BADGE)
        };
        let standing = badge(Pose::standing(20));
        let mut squashed = Pose::standing(20);
        squashed.body = crate::pose::Body::Squash;

        assert_ne!(standing, [] as [(usize, usize); 0]);
        assert!(standing.iter().all(|&(x, _)| x >= (20 + 6) * 4));
        assert_eq!(badge(squashed), standing);
        assert_eq!(
            DoneBadge::new(12).map(DoneBadge::count_sprite),
            DoneBadge::new(10).map(DoneBadge::count_sprite)
        );
        assert_eq!(DoneBadge::new(0), None);
    }

    #[test]
    fn a_sitting_clawd_folds_his_legs_away() {
        let mut sitting = Pose::standing(20);
        sitting.legs = Legs::Tucked;
        let cells = clawd::cells(&sitting);

        assert_eq!(cells.iter().map(|&(_, y, _)| y).min(), Some(0));
        assert!(
            cells
                .iter()
                .all(|&(_, _, color)| color != BODY || cells.len() > 90)
        );
    }

    #[test]
    fn a_held_hand_carries_its_prop_and_marks_ride_over_his_head() {
        let mut holding = Pose::standing(30);
        holding.facing = Facing::Left;
        holding.arms = [Arm::Hold, Arm::Rest];
        let hand = clawd::hand(&holding, Side::Left);
        let laptop = props::in_front(&holding, Prop::LaptopInHand { side: Side::Left });

        assert!(laptop[0].iter().all(|&(x, y, _)| x <= hand.0 && y > hand.1));
        let mark = Mark::new(Glyph::Dot, BODY, Anchor::Head, (0, 1));
        let jumped = Pose {
            lift: 4,
            ..Pose::standing(30)
        };
        assert_eq!(
            props::mark(&jumped, &mark)[0].1,
            props::mark(&Pose::standing(30), &mark)[0].1 + 4
        );
    }
}
