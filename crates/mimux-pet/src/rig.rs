//! Springs between what the director asks for and what is drawn: every channel eases toward its
//! target with its own speed and bounce, and walking, squash and lean follow from the motion.

use std::f32::consts::TAU;

use crate::pose::{Arm, Eyes, Pose, Side};

/// The longest step a spring integrates at once. The stiffest spring, the eyelid, diverges past
/// steps of about 1/167 s; this keeps a margin and splits a 60 fps frame into the eight steps the
/// springs were tuned at.
const SUBSTEP_S_MAX: f32 = 1.0 / 480.0;
/// Bounds a frame's work: a longer frame integrates only this many substeps.
const SUBSTEP_COUNT_MAX: u8 = 48;
const STRIDE_LENGTH: f32 = 2.6;
const WALK_SPEED_FULL: f32 = 6.0;
const ARRIVE_GAIN: f32 = 3.0;
const ACCELERATION_MAX: f32 = 45.0;
const LANDING_SPEED_MIN: f32 = 4.0;
const AIRBORNE_LIFT_MIN: f32 = 0.3;

/// What the director wants this frame. The rig springs toward it; `shake` and `leg_taps` add on
/// top unsmoothed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Intent {
    pub x: f32,
    pub walk_speed: f32,
    /// 0 keeps the legs still while Clawd glides, as on a surfboard.
    pub stride: f32,
    pub lift: f32,
    pub squash: f32,
    pub lean: f32,
    pub gaze: (f32, f32),
    pub eyes: Eyes,
    pub eye_openness: f32,
    pub blush: f32,
    pub arms: [Arm; 2],
    pub leg_taps: [f32; 4],
    pub tuck: f32,
    pub shake: f32,
}

impl Intent {
    pub fn standing(x: f32) -> Self {
        Self {
            x,
            walk_speed: 8.0,
            stride: 1.0,
            lift: 0.0,
            squash: 0.0,
            lean: 0.0,
            gaze: (0.0, 0.0),
            eyes: Eyes::Open,
            eye_openness: 1.0,
            blush: 0.0,
            arms: [Arm::REST; 2],
            leg_taps: [0.0; 4],
            tuck: 0.0,
            shake: 0.0,
        }
    }

    pub fn arm_mut(&mut self, side: Side) -> &mut Arm {
        &mut self.arms[usize::from(side == Side::Right)]
    }
}

#[derive(Clone, Copy, Debug)]
struct Tuning {
    frequency_hz: f32,
    damping_ratio: f32,
}

const LIFT: Tuning = Tuning {
    frequency_hz: 12.0,
    damping_ratio: 0.8,
};
const SQUASH: Tuning = Tuning {
    frequency_hz: 4.5,
    damping_ratio: 0.32,
};
const LEAN: Tuning = Tuning {
    frequency_hz: 3.5,
    damping_ratio: 0.5,
};
const GAZE: Tuning = Tuning {
    frequency_hz: 11.0,
    damping_ratio: 0.85,
};
const TURN: Tuning = Tuning {
    frequency_hz: 3.5,
    damping_ratio: 0.7,
};
const EYELID: Tuning = Tuning {
    frequency_hz: 22.0,
    damping_ratio: 1.0,
};
const ARM: Tuning = Tuning {
    frequency_hz: 7.5,
    damping_ratio: 0.45,
};
const TUCK: Tuning = Tuning {
    frequency_hz: 2.2,
    damping_ratio: 1.0,
};
const BLUSH: Tuning = Tuning {
    frequency_hz: 2.5,
    damping_ratio: 1.0,
};
const LEG_TAP: Tuning = Tuning {
    frequency_hz: 12.0,
    damping_ratio: 0.6,
};

/// A frame split into steps short enough for every spring to stay stable.
#[derive(Clone, Copy, Debug)]
struct Substeps {
    count: u8,
    duration_s: f32,
}

impl Substeps {
    fn from_frame(delta_s: f32) -> Self {
        let count = (1..=SUBSTEP_COUNT_MAX)
            .find(|count| delta_s <= SUBSTEP_S_MAX * f32::from(*count))
            .unwrap_or(SUBSTEP_COUNT_MAX);
        Self {
            count,
            duration_s: (delta_s / f32::from(count)).min(SUBSTEP_S_MAX),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Spring {
    value: f32,
    velocity: f32,
}

impl Spring {
    fn at(value: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
        }
    }

    fn step(&mut self, target: f32, tuning: Tuning, substeps: Substeps) {
        let angular = TAU * tuning.frequency_hz;
        for _ in 0..substeps.count {
            let acceleration = angular * angular * (target - self.value)
                - 2.0 * tuning.damping_ratio * angular * self.velocity;
            self.velocity += acceleration * substeps.duration_s;
            self.value += self.velocity * substeps.duration_s;
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct ArmSprings {
    raise: Spring,
    reach: Spring,
    inward: Spring,
}

impl ArmSprings {
    fn step(&mut self, target: Arm, substeps: Substeps) -> Arm {
        self.raise.step(target.raise, ARM, substeps);
        self.reach.step(target.reach, ARM, substeps);
        self.inward.step(target.inward, ARM, substeps);
        Arm {
            raise: self.raise.value,
            reach: self.reach.value,
            inward: self.inward.value,
        }
    }
}

pub struct Rig {
    x: f32,
    x_velocity: f32,
    lift: Spring,
    /// The fastest drop since leaving the ground, which sets how hard the landing squashes.
    fall_speed_max: f32,
    squash: Spring,
    lean: Spring,
    gaze: (Spring, Spring),
    turn: Spring,
    eye_openness: Spring,
    blush: Spring,
    arms: [ArmSprings; 2],
    leg_taps: [Spring; 4],
    tuck: Spring,
    walk_phase: f32,
    pose: Pose,
}

impl Rig {
    pub fn new(x: f32) -> Self {
        let pose = Pose {
            x,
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
        };
        Self {
            x,
            x_velocity: 0.0,
            lift: Spring::default(),
            fall_speed_max: 0.0,
            squash: Spring::default(),
            lean: Spring::default(),
            gaze: (Spring::default(), Spring::default()),
            turn: Spring::default(),
            eye_openness: Spring::at(1.0),
            blush: Spring::default(),
            arms: [ArmSprings::default(); 2],
            leg_taps: [Spring::default(); 4],
            tuck: Spring::default(),
            walk_phase: 0.0,
            pose,
        }
    }

    pub fn pose(&self) -> &Pose {
        &self.pose
    }

    pub(crate) fn place_x(&mut self, x: f32) {
        self.x = x;
        self.pose.x = x;
        self.x_velocity = 0.0;
    }

    pub fn advance(&mut self, intent: &Intent, delta_s: f32) -> Pose {
        self.walk_toward(intent.x, intent.walk_speed, delta_s);
        let substeps = Substeps::from_frame(delta_s);
        self.lift.step(intent.lift, LIFT, substeps);
        if self.lift.value > AIRBORNE_LIFT_MIN {
            self.fall_speed_max = self.fall_speed_max.max(-self.lift.velocity);
        } else {
            if self.fall_speed_max > LANDING_SPEED_MIN {
                self.squash.velocity += self.fall_speed_max * 0.2;
            }
            self.fall_speed_max = 0.0;
        }
        let stretch_from_speed = -(self.lift.velocity.abs() * 0.01).min(0.18);
        self.squash
            .step(intent.squash + stretch_from_speed, SQUASH, substeps);
        let drag_lean = (self.x_velocity * 0.07).clamp(-1.6, 1.6) * intent.stride;
        self.lean.step(intent.lean + drag_lean, LEAN, substeps);
        self.gaze.0.step(intent.gaze.0, GAZE, substeps);
        self.gaze.1.step(intent.gaze.1, GAZE, substeps);
        self.turn
            .step(intent.gaze.0.clamp(-1.0, 1.0), TURN, substeps);
        self.eye_openness
            .step(intent.eye_openness, EYELID, substeps);
        self.blush.step(intent.blush, BLUSH, substeps);
        self.tuck.step(intent.tuck, TUCK, substeps);
        let arms = [
            self.arms[0].step(intent.arms[0], substeps),
            self.arms[1].step(intent.arms[1], substeps),
        ];
        for (spring, tap) in self.leg_taps.iter_mut().zip(intent.leg_taps) {
            spring.step(tap, LEG_TAP, substeps);
        }

        let walk_amount = (self.x_velocity.abs() / WALK_SPEED_FULL).min(1.0) * intent.stride;
        self.walk_phase = (self.walk_phase
            + self.x_velocity.abs() * intent.stride * delta_s / STRIDE_LENGTH * TAU)
            .rem_euclid(TAU);
        let step = self.walk_phase.sin();
        let step_lifts = [
            step.max(0.0),
            (-step).max(0.0),
            step.max(0.0),
            (-step).max(0.0),
        ];
        let mut leg_lifts = [0.0; 4];
        for ((lift, step_lift), tap) in leg_lifts.iter_mut().zip(step_lifts).zip(&self.leg_taps) {
            *lift = (step_lift * walk_amount + tap.value).max(0.0);
        }
        let bob = step.abs() * 0.4 * walk_amount;

        self.pose = Pose {
            x: self.x + intent.shake,
            lift: self.lift.value.max(0.0) + bob,
            squash: self.squash.value,
            lean: self.lean.value,
            gaze: (self.gaze.0.value, self.gaze.1.value),
            turn: self.turn.value.clamp(-1.0, 1.0),
            eyes: intent.eyes,
            eye_openness: self.eye_openness.value.clamp(0.0, 1.0),
            blush: self.blush.value.clamp(0.0, 1.0),
            arms,
            leg_lifts,
            tuck: self.tuck.value.clamp(0.0, 1.0),
        };
        self.pose
    }

    /// Accelerates toward the target at a capped speed and slows to arrive, so a walk eases in and
    /// out instead of springing.
    fn walk_toward(&mut self, target: f32, speed_max: f32, delta_s: f32) {
        let desired = ((target - self.x) * ARRIVE_GAIN).clamp(-speed_max, speed_max);
        let change_max = ACCELERATION_MAX * delta_s;
        self.x_velocity += (desired - self.x_velocity).clamp(-change_max, change_max);
        self.x += self.x_velocity * delta_s;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME_S: f32 = 1.0 / 30.0;

    #[test]
    fn a_walk_arrives_without_overshooting_and_moves_the_legs() {
        let mut rig = Rig::new(10.0);
        let intent = Intent::standing(30.0);
        let mut poses = Vec::new();
        for _ in 0..120 {
            poses.push(rig.advance(&intent, FRAME_S));
        }

        let last = poses.last().map_or(0.0, |pose| pose.x);
        assert!((last - 30.0).abs() < 0.05, "ended at {last}");
        assert!(poses.iter().all(|pose| pose.x <= 30.05));
        assert!(
            poses
                .iter()
                .any(|pose| pose.leg_lifts.iter().any(|lift| *lift > 0.5))
        );
    }

    #[test]
    fn the_body_turns_toward_a_glance_after_the_eyes() {
        let mut rig = Rig::new(10.0);
        let mut glancing = Intent::standing(10.0);
        glancing.gaze = (1.0, 0.0);
        let early = (0..2).map(|_| rig.advance(&glancing, FRAME_S)).last();
        for _ in 0..60 {
            rig.advance(&glancing, FRAME_S);
        }

        assert!(early.is_some_and(|pose| pose.turn < pose.gaze.0 - 0.3));
        assert!((rig.pose().turn - 1.0).abs() < 0.05);
    }

    #[test]
    fn landing_from_a_jump_squashes_the_body() {
        let mut rig = Rig::new(10.0);
        let mut airborne = Intent::standing(10.0);
        airborne.lift = 4.0;
        for _ in 0..15 {
            rig.advance(&airborne, FRAME_S);
        }
        let grounded = Intent::standing(10.0);
        let squash_max = (0..15)
            .map(|_| rig.advance(&grounded, FRAME_S).squash)
            .fold(f32::MIN, f32::max);

        assert!(squash_max > 0.1, "squash peaked at {squash_max}");
    }

    fn is_finite(pose: &Pose) -> bool {
        let Pose {
            x,
            lift,
            squash,
            lean,
            gaze,
            turn,
            eyes: _,
            eye_openness,
            blush,
            arms,
            leg_lifts,
            tuck,
        } = *pose;
        let arm_values = arms
            .into_iter()
            .flat_map(|arm| [arm.raise, arm.reach, arm.inward]);
        [
            x,
            lift,
            squash,
            lean,
            gaze.0,
            gaze.1,
            turn,
            eye_openness,
            blush,
            tuck,
        ]
        .into_iter()
        .chain(arm_values)
        .chain(leg_lifts)
        .all(f32::is_finite)
    }

    /// Walks while blinking every sixth frame and hopping in ten-frame spells.
    fn blinking_hops(frame: u32) -> Intent {
        let mut intent = Intent::standing(30.0);
        intent.eye_openness = if frame.is_multiple_of(6) { 0.0 } else { 1.0 };
        intent.lift = if frame % 20 < 10 { 3.0 } else { 0.0 };
        intent
    }

    #[test]
    fn long_frames_through_blinks_keep_the_pose_finite_and_the_lids_in_range() {
        for delta_s in [0.06, 0.1] {
            let mut rig = Rig::new(10.0);
            for frame in 0..60 {
                let pose = rig.advance(&blinking_hops(frame), delta_s);

                assert!(
                    is_finite(&pose),
                    "{pose:?} after {frame} frames of {delta_s} s"
                );
                assert!((0.0..=1.0).contains(&pose.eye_openness));
            }
        }
    }

    #[test]
    fn the_eyes_reopen_promptly_after_a_long_frame_mid_blink() {
        let mut rig = Rig::new(10.0);
        let mut blinking = Intent::standing(10.0);
        blinking.eye_openness = 0.0;
        rig.advance(&blinking, 1.0 / 60.0);
        rig.advance(&blinking, 0.1);
        let open = Intent::standing(10.0);

        let openness = (0..4)
            .map(|_| rig.advance(&open, 1.0 / 60.0).eye_openness)
            .last();

        assert!(
            openness.is_some_and(|openness| openness > 0.9),
            "{openness:?}"
        );
    }
}
