use std::f32::consts::PI;

use crate::{
    director::{Direction, HEART},
    particles::{Anchor, Glyph, HEAD_MARK_LIFE_S, Particle},
    pose::{Arm, Eyes},
    rig::Intent,
};

const LANDING_DURATION_S: f32 = 0.6;

enum Phase {
    Held,
    Falling,
    Landing { elapsed_s: f32 },
}

pub(super) struct Carry {
    x: f32,
    elapsed_s: f32,
    movement: (f32, f32),
    phase: Phase,
}

impl Carry {
    pub(super) fn place_x(&mut self, x: f32) {
        self.x = x;
    }

    pub(super) fn new(x: f32) -> Self {
        Self {
            x,
            elapsed_s: 0.0,
            movement: (0.0, 0.0),
            phase: Phase::Held,
        }
    }

    pub(super) fn move_by(&mut self, movement: (f32, f32)) {
        self.movement.0 += movement.0;
        self.movement.1 += movement.1;
    }

    pub(super) fn release(&mut self) {
        if matches!(self.phase, Phase::Held | Phase::Falling) {
            self.phase = Phase::Landing { elapsed_s: 0.0 };
        }
    }

    pub(super) fn fall(&mut self) {
        self.phase = Phase::Falling;
    }

    pub(super) fn advance(&mut self, delta_s: f32) -> Option<Direction> {
        self.elapsed_s += delta_s;
        let mut intent = Intent::standing(self.x);
        intent.walk_speed = 0.0;
        intent.stride = 0.0;
        intent.eyes = Eyes::Happy;
        let mut head_mark = None;
        match &mut self.phase {
            Phase::Held => {
                let wiggle = (self.elapsed_s * 12.0).sin();
                intent.lift = 2.6 + (self.elapsed_s * 5.0).sin() * 0.2;
                intent.squash = -0.12 + (self.movement.1 * 0.012).clamp(-0.06, 0.06);
                intent.lean = (self.movement.0 * 0.12).clamp(-1.8, 1.8) + wiggle * 0.25;
                intent.gaze = ((self.movement.0 * 0.05).clamp(-0.6, 0.6), 0.4);
                intent.blush = 0.85;
                intent.arms = [
                    Arm {
                        raise: 0.65 + wiggle * 0.18,
                        reach: 0.4,
                        inward: 0.0,
                    },
                    Arm {
                        raise: 0.65 - wiggle * 0.18,
                        reach: 0.4,
                        inward: 0.0,
                    },
                ];
                intent.leg_taps = [
                    0.45 + wiggle * 0.45,
                    0.45 - wiggle * 0.45,
                    0.45 + wiggle * 0.45,
                    0.45 - wiggle * 0.45,
                ];
                if self.elapsed_s < 0.2 {
                    intent.eyes = Eyes::Wide;
                }
                let mut heart = Particle::new(
                    Glyph::Heart,
                    HEART,
                    Anchor::Head,
                    (0.0, 2.2 + (self.elapsed_s * 5.0).sin() * 0.25),
                    HEAD_MARK_LIFE_S,
                );
                heart.age_s = self.elapsed_s;
                head_mark = Some(heart);
                self.movement = (0.0, 0.0);
            }
            Phase::Falling => {
                let flutter = (self.elapsed_s * 18.0).sin();
                intent.eyes = Eyes::Wide;
                intent.squash = -0.16;
                intent.gaze = (0.0, -0.7);
                intent.blush = 0.4;
                intent.arms = [
                    Arm {
                        raise: 1.1 + flutter * 0.12,
                        reach: 0.5,
                        inward: 0.0,
                    },
                    Arm {
                        raise: 1.1 - flutter * 0.12,
                        reach: 0.5,
                        inward: 0.0,
                    },
                ];
                intent.leg_taps = [
                    0.3 + flutter * 0.3,
                    0.3 - flutter * 0.3,
                    0.3 + flutter * 0.3,
                    0.3 - flutter * 0.3,
                ];
            }
            Phase::Landing { elapsed_s } => {
                *elapsed_s += delta_s;
                if *elapsed_s >= LANDING_DURATION_S {
                    return None;
                }
                intent.blush = 0.85 * (1.0 - *elapsed_s / LANDING_DURATION_S);
                intent.squash = 0.18 * (PI * (*elapsed_s / 0.35).min(1.0)).sin();
            }
        }
        Some(Direction {
            intent,
            prop: None,
            head_mark,
        })
    }
}
