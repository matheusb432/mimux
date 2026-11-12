//! Clawd in the user's hands: held, he kicks and flaps, happy under a heart; dropped, he falls
//! wide-eyed with his arms flung up; put down, he lands with a squash.

use crate::{
    director::{Direction, HEART},
    marks::{Glyph, Mark},
    pose::{Arm, Body, Eyes, GazeX, GazeY, Legs, Pose},
};

/// How high in his window he hangs while held or falling.
const CARRIED_LIFT: u8 = 3;
const LANDING_TICKS: u32 = 6;

enum Phase {
    Held,
    Falling,
    Landing { into: u32 },
}

pub(super) struct Carry {
    x: i32,
    ticks: u32,
    /// How far the pointer moved him across since the last tick, in art pixels.
    movement_x: f32,
    phase: Phase,
}

impl Carry {
    pub(super) fn new(x: i32) -> Self {
        Self {
            x,
            ticks: 0,
            movement_x: 0.0,
            phase: Phase::Held,
        }
    }

    pub(super) fn place_x(&mut self, x: i32) {
        self.x = x;
    }

    pub(super) fn move_by(&mut self, movement_x: f32) {
        self.movement_x += movement_x;
    }

    pub(super) fn release(&mut self) {
        if matches!(self.phase, Phase::Held | Phase::Falling) {
            self.phase = Phase::Landing { into: 0 };
        }
    }

    pub(super) fn fall(&mut self) {
        self.phase = Phase::Falling;
    }

    /// His pose for the next tick, or `None` once he has landed.
    pub(super) fn advance(&mut self) -> Option<Direction> {
        let tick = self.ticks;
        self.ticks += 1;
        let carried = Pose {
            lift: CARRIED_LIFT,
            blush: true,
            ..Pose::standing(self.x)
        };
        match &mut self.phase {
            Phase::Held => {
                let toward = if self.movement_x > 0.5 {
                    GazeX::Right
                } else if self.movement_x < -0.5 {
                    GazeX::Left
                } else {
                    GazeX::Middle
                };
                self.movement_x = 0.0;
                Some(held(carried, tick, toward))
            }
            Phase::Falling => Some(Direction::bare(falling(carried, tick))),
            Phase::Landing { into } => {
                let landing = *into;
                *into += 1;
                (landing < LANDING_TICKS).then(|| Direction::bare(landed(carried, landing)))
            }
        }
    }
}

/// Held, he flaps his arms and kicks in turn, happy and blushing under a bobbing heart, looking
/// the way he is carried; the first ticks he is startled.
fn held(mut pose: Pose, tick: u32, toward: GazeX) -> Direction {
    let flap = (tick / 2).is_multiple_of(2);
    if tick < 2 {
        pose.body = Body::Stretch;
        pose.arms = [Arm::Up; 2];
        pose.legs = Legs::Kick;
        pose.eyes = Eyes::Wide;
    } else {
        pose.arms = if flap {
            [Arm::Up, Arm::Raise]
        } else {
            [Arm::Raise, Arm::Up]
        };
        pose.legs = if flap { Legs::StepA } else { Legs::StepB };
        pose.eyes = Eyes::Happy;
    }
    pose.gaze = (toward, GazeY::Up);
    let bob = i32::from(!(tick / 5).is_multiple_of(2));
    Direction {
        pose,
        prop: None,
        head_mark: Some(Mark::over_head(Glyph::Heart, HEART, 2 + bob)),
    }
}

fn falling(mut pose: Pose, tick: u32) -> Pose {
    let flutter = tick.is_multiple_of(2);
    pose.body = Body::Stretch;
    pose.eyes = Eyes::Wide;
    pose.gaze = (GazeX::Middle, GazeY::Down);
    pose.arms = [if flutter { Arm::Upright } else { Arm::Up }; 2];
    pose.legs = if flutter { Legs::StepA } else { Legs::StepB };
    pose
}

/// Put down, he lands wide, squashes, springs up, and settles, his blush fading.
fn landed(mut pose: Pose, landing: u32) -> Pose {
    pose.lift = 0;
    pose.blush = landing < 4;
    match landing {
        0 => {
            pose.body = Body::Wide;
            pose.arms = [Arm::Low; 2];
        }
        1 => {
            pose.body = Body::Squash;
            pose.arms = [Arm::Low; 2];
        }
        2 => pose.body = Body::Stretch,
        _ => {}
    }
    pose
}
