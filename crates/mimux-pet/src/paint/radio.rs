//! The radio look: Clawd drawn as a solid box that turns toward where he looks, after the Claude
//! Radio sticker. Turning foreshortens his face and shows the sides he turns away from in shade.
//! His boxes follow the shared skeleton, so he squashes, leans and holds props like the classic
//! look.

use super::{ARM_REST_FRACTION, ARM_SIZE, BLUSH, LEG_LEFTS, Painter, WHITE, arm_index};
use crate::{
    canvas::Rgba,
    pose::{Arm, BODY_WIDTH, Body, Eyes, Pose, Prop, Side},
    sprites,
};

pub(super) const BODY: Rgba = Rgba::rgb(0xcc, 0x6e, 0x50);
const SIDE: Rgba = Rgba::rgb(0xb4, 0x5f, 0x45);
const EYE: Rgba = Rgba::rgb(0x14, 0x14, 0x13);

/// The body's depth as a fraction of its width, and how far he turns at most, in radians.
const DEPTH_FRACTION: f32 = 0.31;
const TURN_ANGLE_MAX: f32 = 0.98;
const LEG_WIDTH: f32 = 1.0;
/// How far an arm brought fully in front stands toward the viewer, past the face.
const ARM_INWARD_DEPTH: f32 = 1.0;
const EYE_WIDTH: f32 = 1.5;
const EYE_HEIGHT: f32 = 2.0;
const EYE_SPREAD: f32 = 3.5;
const EYE_FRACTION: f32 = 0.68;
/// How far his eyes slide across his face toward a glance, and the least room they keep from its
/// edge.
const GLANCE: f32 = 1.2;
const GLANCE_MARGIN: f32 = 0.5;

/// The skeleton's body seen at its current turn, measured in offsets from its middle line.
struct View {
    cos: f32,
    sin: f32,
    half_width: f32,
    half_depth: f32,
    scale: f32,
}

impl View {
    fn from_pose(pose: &Pose, body: &Body) -> Self {
        let angle = pose.turn.clamp(-1.0, 1.0) * TURN_ANGLE_MAX;
        Self {
            cos: angle.cos(),
            sin: angle.sin(),
            half_width: body.width / 2.0,
            half_depth: body.width * DEPTH_FRACTION / 2.0,
            scale: body.width / BODY_WIDTH,
        }
    }

    /// Where a point lands that lies `x` across from the body's middle and `depth` toward the
    /// viewer from it.
    fn project(&self, x: f32, depth: f32) -> f32 {
        x * self.cos + depth * self.sin
    }

    fn on_face(&self, x: f32) -> f32 {
        self.project(x, self.half_depth)
    }
}

/// A box across from the body's middle and toward the viewer from it.
#[derive(Clone, Copy)]
struct Block {
    across: (f32, f32),
    depth: (f32, f32),
}

impl Block {
    /// The span it covers once turned, and the span of its front within that.
    fn seen(self, view: &View) -> ((f32, f32), (f32, f32)) {
        let corners = [
            view.project(self.across.0, self.depth.0),
            view.project(self.across.0, self.depth.1),
            view.project(self.across.1, self.depth.0),
            view.project(self.across.1, self.depth.1),
        ];
        let outline = (
            corners.iter().copied().fold(f32::MAX, f32::min),
            corners.iter().copied().fold(f32::MIN, f32::max),
        );
        let front = (corners[1].min(corners[3]), corners[1].max(corners[3]));
        (outline, front)
    }
}

/// An arm's box, as the classic look places the arm, and the height of its middle.
struct ArmBox {
    block: Block,
    center_y: f32,
}

impl ArmBox {
    fn new(view: &View, body: &Body, side: Side, arm: Arm) -> Self {
        let sign = side.sign();
        let inward = arm.inward.clamp(0.0, 1.0);
        let length = ARM_SIZE + arm.reach.max(0.0);
        let inner = view.half_width - 3.5 * inward;
        let outer = inner + length + (ARM_SIZE - length) * inward;
        let depth = (view.half_depth + ARM_INWARD_DEPTH) * inward;
        Self {
            block: Block {
                across: (sign * inner, sign * outer),
                depth: (depth - ARM_SIZE / 2.0, depth + ARM_SIZE / 2.0),
            },
            center_y: body.y_at(ARM_REST_FRACTION + arm.raise.min(1.0) * 0.5),
        }
    }
}

impl Painter<'_> {
    pub(super) fn radio_clawd(&mut self, pose: &Pose, body: &Body, prop: Option<Prop>) {
        let view = View::from_pose(pose, body);
        self.radio_legs(pose, body, &view);
        let sides = [Side::Left, Side::Right];
        for (side, arm) in sides.into_iter().zip(pose.arms) {
            if arm.inward < 0.5 {
                self.radio_arm(&view, body, side, arm, BODY);
            }
        }
        let trunk = Block {
            across: (-view.half_width, view.half_width),
            depth: (-view.half_depth, view.half_depth),
        };
        let (outline, front) = trunk.seen(&view);
        self.body_band(body, outline, SIDE);
        self.body_band(body, front, BODY);
        self.radio_eyes(pose, body, &view);
        if matches!(prop, Some(Prop::Book { .. })) {
            self.prop_held(body, prop);
        }
        for (side, arm) in sides.into_iter().zip(pose.arms) {
            if arm.inward >= 0.5 {
                self.radio_arm(&view, body, side, arm, SIDE);
            }
        }
    }

    /// Fills the body between two offsets from its middle line, sheared with its lean.
    fn body_band(&mut self, body: &Body, (left, right): (f32, f32), color: Rgba) {
        let (bottom, top) = (body.bottom, body.top());
        if body.lean.abs() < 0.05 {
            self.rect(
                body.center_x + left,
                bottom,
                right - left,
                top - bottom,
                color,
            );
            return;
        }
        let (bottom_middle, top_middle) = (body.center_at(bottom), body.center_at(top));
        self.polygon(
            &[
                (bottom_middle + left, bottom),
                (bottom_middle + right, bottom),
                (top_middle + right, top),
                (top_middle + left, top),
            ],
            color,
        );
    }

    /// Paints a limb's block from `origin_x`: its turned-away sides, then its front.
    fn limb_block(
        &mut self,
        view: &View,
        block: Block,
        (origin_x, bottom): (f32, f32),
        height: f32,
        front_color: Rgba,
    ) {
        let (outline, front) = block.seen(view);
        self.rect(
            origin_x + outline.0,
            bottom,
            outline.1 - outline.0,
            height,
            SIDE,
        );
        self.rect(
            origin_x + front.0,
            bottom,
            front.1 - front.0,
            height,
            front_color,
        );
    }

    fn radio_legs(&mut self, pose: &Pose, body: &Body, view: &View) {
        let leg_height = body.bottom - pose.lift;
        let half_leg = LEG_WIDTH / 2.0;
        for (left, lift) in LEG_LEFTS.iter().zip(pose.leg_lifts) {
            let lifted = lift.clamp(0.0, leg_height);
            let across = (left + half_leg) * view.scale;
            let block = Block {
                across: (across - half_leg, across + half_leg),
                depth: (-half_leg, half_leg),
            };
            self.limb_block(
                view,
                block,
                (body.center_x, pose.lift + lifted),
                leg_height - lifted,
                BODY,
            );
        }
    }

    fn radio_arm(&mut self, view: &View, body: &Body, side: Side, arm: Arm, front_color: Rgba) {
        let ArmBox { block, center_y } = ArmBox::new(view, body, side, arm);
        let origin_x = body.center_at(center_y);
        self.limb_block(
            view,
            block,
            (origin_x, center_y - ARM_SIZE / 2.0),
            ARM_SIZE,
            front_color,
        );
        let overhead = (arm.raise - 1.0).max(0.0);
        if overhead > 0.0 && arm.inward < 0.5 {
            self.limb_block(
                view,
                block,
                (
                    origin_x + side.sign() * overhead * 1.5,
                    center_y + ARM_SIZE / 2.0 + overhead * 0.5 - 0.25,
                ),
                ARM_SIZE * overhead.min(1.0) + 0.25,
                front_color,
            );
        }
    }

    fn radio_eyes(&mut self, pose: &Pose, body: &Body, view: &View) {
        let center_y = body.y_at(EYE_FRACTION) + pose.gaze.1 * 0.6;
        let middle = body.center_at(center_y);
        let spread = EYE_SPREAD * view.scale;
        let glance_max = (view.half_width - spread - EYE_WIDTH / 2.0 - GLANCE_MARGIN).max(0.0);
        let glance = (pose.gaze.0 * GLANCE).clamp(-glance_max, glance_max);
        let width_seen = EYE_WIDTH * view.cos;
        for side in [Side::Left, Side::Right] {
            let sign = side.sign();
            let face_x = sign * spread + glance;
            let center = (middle + view.on_face(face_x), center_y);
            self.radio_eye(pose, center, width_seen);
            if pose.blush > 0.01 {
                let blush_x = middle + view.on_face(face_x + sign * 1.6 * view.scale);
                self.rect(
                    blush_x - 0.75 * view.cos,
                    center_y - 1.75,
                    1.5 * view.cos,
                    0.75,
                    BLUSH.faded(pose.blush),
                );
            }
        }
    }

    fn radio_eye(&mut self, pose: &Pose, (x, y): (f32, f32), width: f32) {
        let ink = |character| (character == '#').then_some(EYE);
        let half = EYE_HEIGHT / 2.0;
        match pose.eyes {
            Eyes::Open if pose.eye_openness >= 0.25 => {
                let height = EYE_HEIGHT * pose.eye_openness.min(1.0);
                self.rect(x - width / 2.0, y - half, width, height, EYE);
            }
            Eyes::Open | Eyes::Closed => {
                self.rect(x - width / 2.0, y - half, width, 0.5, EYE);
            }
            Eyes::Wide => {
                self.rect(x - width * 0.7, y - 1.25, width * 1.4, 2.5, EYE);
                self.rect(x - width * 0.5, y + 0.5, 0.5, 0.5, WHITE);
            }
            Eyes::Happy => self.sprite_centered(sprites::HAPPY_EYE, (x, y - 0.25), 0.6, &ink),
            Eyes::Dizzy => self.sprite_centered(sprites::DIZZY_EYE, (x, y), 0.6, &ink),
        }
    }
}

/// Where the hand of an outstretched arm ends, for whatever it holds.
pub(super) fn hand(pose: &Pose, body: &Body, side: Side) -> (f32, f32) {
    let view = View::from_pose(pose, body);
    let ArmBox { block, center_y } = ArmBox::new(&view, body, side, pose.arms[arm_index(side)]);
    let outer_x = view.project(block.across.1, block.depth.1) - side.sign() * 0.5;
    (body.center_at(center_y) + outer_x, center_y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        canvas::{Canvas, to_f32},
        paint::{Layout, Look, Scene, paint_into},
    };

    fn standing() -> Pose {
        Pose {
            x: 20.0,
            lift: 0.0,
            squash: 0.0,
            lean: 0.0,
            gaze: (0.0, 0.0),
            turn: 0.0,
            eyes: Eyes::Open,
            eye_openness: 1.0,
            blush: 0.0,
            arms: [Arm::REST; 2],
            leg_lifts: [0.0; 4],
            tuck: 0.0,
        }
    }

    fn turned(turn: f32) -> Pose {
        Pose {
            gaze: (turn, 0.0),
            turn,
            ..standing()
        }
    }

    fn paint(look: Look, pose: Pose) -> Canvas {
        let layout = Layout::new(288, 80);
        let mut canvas = Canvas::new(layout.width_px, layout.height_px);
        paint_into(
            layout,
            &Scene {
                look,
                pose,
                prop: None,
                particles: &[],
                done_badge: None,
                is_unplugged: false,
            },
            &mut canvas,
        );
        canvas
    }

    fn pixels_of(canvas: &Canvas, colors: &[Rgba]) -> Vec<(usize, usize)> {
        (0..canvas.height_px())
            .flat_map(|y| (0..canvas.width_px()).map(move |x| (x, y)))
            .filter(|&(x, y)| colors.contains(&canvas.pixel(x, y)))
            .collect()
    }

    #[test]
    fn facing_front_he_stands_as_tall_as_the_classic_clawd_with_no_side_showing() {
        let classic = paint(Look::Classic, standing());
        let radio = paint(Look::Radio, standing());

        let classic_top = pixels_of(&classic, &[crate::paint::BODY])
            .first()
            .map(|p| p.1);
        assert_eq!(pixels_of(&radio, &[BODY]).first().map(|p| p.1), classic_top);
        assert_eq!(pixels_of(&radio, &[SIDE]), []);
    }

    #[test]
    fn turning_shows_the_side_he_turns_away_from_in_shade() {
        for (turn, shown_is_left) in [(1.0, true), (-1.0, false)] {
            let canvas = paint(Look::Radio, turned(turn));
            let body = pixels_of(&canvas, &[BODY, SIDE]);
            let leftmost = body.iter().min_by_key(|p| p.0).copied();
            let rightmost = body.iter().max_by_key(|p| p.0).copied();
            let (shown, hidden) = if shown_is_left {
                (leftmost, rightmost)
            } else {
                (rightmost, leftmost)
            };

            assert_eq!(shown.map(|(x, y)| canvas.pixel(x, y)), Some(SIDE));
            assert_eq!(hidden.map(|(x, y)| canvas.pixel(x, y)), Some(BODY));
        }
    }

    #[test]
    fn a_squash_keeps_radio_clawds_area() {
        let upright = pixels_of(&paint(Look::Radio, standing()), &[BODY, SIDE]).len();
        let squashed = Pose {
            squash: 0.25,
            ..standing()
        };
        let flattened = pixels_of(&paint(Look::Radio, squashed), &[BODY, SIDE]).len();

        let ratio = to_f32(flattened) / to_f32(upright);
        assert!((0.9..1.1).contains(&ratio), "area ratio {ratio}");
    }

    #[test]
    fn a_full_turn_keeps_both_eyes_on_the_face() {
        for turn in [-1.0, 1.0] {
            let canvas = paint(Look::Radio, turned(turn));
            let eyes = pixels_of(&canvas, &[EYE]);
            let left = eyes.iter().map(|p| p.0).min().unwrap();
            let right = eyes.iter().map(|p| p.0).max().unwrap();

            for &(_, y) in &eyes {
                assert_eq!(canvas.pixel(left - 1, y), BODY, "turn {turn}");
                assert_eq!(canvas.pixel(right + 1, y), BODY, "turn {turn}");
            }
        }
    }
}
