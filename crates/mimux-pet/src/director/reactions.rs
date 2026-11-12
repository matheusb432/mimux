//! What Clawd does once when a prompt arrives or a turn ends: each reaction crouches before it
//! moves, holds its strongest drawing, and squashes as it lands.

use super::{DREAM, Direction, HEART, MARK, Moment, SPARKLE, SWEAT, side_toward_middle};
use crate::{
    marks::{Anchor, Drift, Glyph, Mark},
    pose::{Arm, Body, Eyes, Facing, GazeX, GazeY, Legs, Pose},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reaction {
    Notice { was_asleep: bool },
    Celebrate,
    Oops,
    Shrug,
}

impl Reaction {
    pub(super) fn duration_ticks(self) -> u32 {
        match self {
            Self::Notice { was_asleep: false } => 10,
            Self::Notice { was_asleep: true } => 12,
            Self::Celebrate | Self::Oops => 20,
            Self::Shrug => 13,
        }
    }
}

pub(super) fn direct(reaction: Reaction, into: u32, x: i32, moment: &mut Moment) -> Direction {
    match reaction {
        Reaction::Notice { was_asleep: false } => notice(into, x),
        Reaction::Notice { was_asleep: true } => notice_from_sleep(into, x),
        Reaction::Celebrate => celebrate(into, x, moment),
        Reaction::Oops => oops(into, x, moment),
        Reaction::Shrug => shrug(into, x, moment),
    }
}

fn pose_with(x: i32, lift: u8, body: Body, arms: Arm, eyes: Eyes) -> Pose {
    Pose {
        lift,
        body,
        arms: [arms; 2],
        eyes,
        ..Pose::standing(x)
    }
}

/// A prompt: he crouches, leaps with his arms thrown up, holds there wide-eyed under an
/// exclamation mark, lands wide, and springs back up.
fn notice(into: u32, x: i32) -> Direction {
    let pose = match into {
        0..=1 => pose_with(x, 0, Body::Squash, Arm::Low, Eyes::Closed),
        2 | 6 => pose_with(x, 2, Body::Stretch, Arm::Up, Eyes::Wide),
        3..=5 => pose_with(x, 4, Body::Normal, Arm::Upright, Eyes::Wide),
        7 => pose_with(x, 0, Body::Wide, Arm::Low, Eyes::Wide),
        8 => pose_with(x, 0, Body::Stretch, Arm::Rest, Eyes::Wide),
        _ => Pose::standing(x),
    };
    let head_mark = match into {
        3 => Some(Mark::over_head(Glyph::ExclaimBig, MARK, 2)),
        4..=7 => Some(Mark::over_head(Glyph::Exclaim, MARK, 2)),
        _ => None,
    };
    Direction {
        pose,
        prop: None,
        head_mark,
    }
}

/// A prompt that wakes him: his eyes snap open where he sits, then he leaps higher than awake.
fn notice_from_sleep(into: u32, x: i32) -> Direction {
    let pose = match into {
        0 => Pose {
            legs: Legs::Tucked,
            ..pose_with(x, 0, Body::Normal, Arm::Low, Eyes::Wide)
        },
        1 => pose_with(x, 0, Body::Squash, Arm::Low, Eyes::Wide),
        2 => pose_with(x, 2, Body::Stretch, Arm::Up, Eyes::Wide),
        3 => pose_with(x, 4, Body::Normal, Arm::Upright, Eyes::Wide),
        4..=5 => pose_with(x, 5, Body::Normal, Arm::Upright, Eyes::Wide),
        6 => pose_with(x, 3, Body::Stretch, Arm::Up, Eyes::Wide),
        7 => pose_with(x, 0, Body::Wide, Arm::Low, Eyes::Wide),
        8 => pose_with(x, 0, Body::Stretch, Arm::Rest, Eyes::Wide),
        9 => pose_with(x, 0, Body::Normal, Arm::Rest, Eyes::Wide),
        _ => Pose::standing(x),
    };
    let head_mark = match into {
        0 => Some(Mark::over_head(Glyph::ExclaimBig, MARK, 2)),
        1..=8 => Some(Mark::over_head(Glyph::Exclaim, MARK, 2)),
        _ => None,
    };
    Direction {
        pose,
        prop: None,
        head_mark,
    }
}

/// An answer: a deep crouch, a spinning leap, a wide landing, and a held ta-da with hearts and
/// sparkles.
fn celebrate(into: u32, x: i32, moment: &mut Moment) -> Direction {
    let cheering = |lift: u8, body: Body, arms: Arm, facing: Facing| Pose {
        facing,
        blush: true,
        ..pose_with(x, lift, body, arms, Eyes::Happy)
    };
    let pose = match into {
        0..=1 => pose_with(x, 0, Body::Squash, Arm::Low, Eyes::Closed),
        2 => pose_with(x, 2, Body::Stretch, Arm::Up, Eyes::Happy),
        3 => cheering(4, Body::Normal, Arm::Upright, Facing::Right),
        4 => cheering(5, Body::Normal, Arm::Upright, Facing::Left),
        5 => cheering(5, Body::Normal, Arm::Upright, Facing::Right),
        6 => cheering(4, Body::Normal, Arm::Upright, Facing::Front),
        7 => cheering(2, Body::Stretch, Arm::Upright, Facing::Front),
        8 => cheering(0, Body::Wide, Arm::Low, Facing::Front),
        9 => cheering(0, Body::Squash, Arm::Low, Facing::Front),
        10..=17 => cheering(0, Body::Normal, Arm::Upright, Facing::Front),
        _ => cheering(0, Body::Normal, Arm::Rest, Facing::Front),
    };
    let head_top = Pose::standing(x).head_top();
    for (start, (offset, rise)) in [(10, (-14, 1)), (11, (-3, 4))] {
        if into == start {
            moment.marks.spawn(
                Mark::new(
                    Glyph::HeartSmall,
                    HEART,
                    Anchor::World,
                    (x + offset, head_top + rise),
                )
                .living(1),
            );
        }
        if into == start + 1 {
            // It rises a pixel every third tick of the heart's life, which began as a small one.
            moment.marks.spawn(Mark {
                age_ticks: 1,
                ..Mark::new(
                    Glyph::Heart,
                    HEART,
                    Anchor::World,
                    (x + offset, head_top + rise),
                )
                .drifting(Drift::every(3, (0, 1)))
                .living(9)
            });
        }
    }
    if into == 9 {
        for (start_x, step_x) in [(x - 11, -1), (x + 6, 1)] {
            moment.marks.spawn(
                Mark::new(
                    Glyph::Sparkle,
                    SPARKLE,
                    Anchor::World,
                    (start_x, head_top + 2),
                )
                .drifting(Drift::every(1, (step_x, 0)))
                .living(4),
            );
        }
    }
    Direction::bare(pose)
}

/// An error: he flinches, hops back away from the middle, shakes, dizzy, and slumps with his
/// eyes half shut as beads of sweat fly off.
fn oops(into: u32, x: i32, moment: &mut Moment) -> Direction {
    let away = side_toward_middle(x, moment.stage_width).opposite().sign();
    let dizzy = |offset: i32, body: Body, arms: Arm| Pose {
        x: x + offset,
        ..pose_with(x, 0, body, arms, Eyes::Dizzy)
    };
    let pose = match into {
        0 => pose_with(x, 0, Body::Squash, Arm::Raise, Eyes::Wide),
        1 => Pose {
            x: x + away,
            ..pose_with(x, 1, Body::Stretch, Arm::Up, Eyes::Wide)
        },
        2 => dizzy(away, Body::Squash, Arm::Up),
        3 | 5 => dizzy(2 * away, Body::Normal, Arm::Raise),
        4 | 6 => dizzy(away, Body::Normal, Arm::Raise),
        7..=8 => dizzy(0, Body::Normal, Arm::Rest),
        9..=17 => Pose {
            gaze: (GazeX::Middle, GazeY::Down),
            ..pose_with(x, 0, Body::Dip, Arm::Low, Eyes::Half)
        },
        _ => Pose::standing(x),
    };
    if into == 1 || into == 5 {
        let head_top = pose.head_top();
        moment.marks.spawn(
            Mark::new(
                Glyph::Sweat,
                SWEAT,
                Anchor::World,
                (x + away * 7, head_top - 2),
            )
            .drifting(Drift::thrown((away, 1), 1))
            .living(8),
        );
    }
    Direction::bare(pose)
}

/// An aborted turn: his arms open with the hands up and his eyes half shut, looking up, as three
/// dots trail off beside him.
fn shrug(into: u32, x: i32, moment: &mut Moment) -> Direction {
    let pose = match into {
        0 => pose_with(x, 0, Body::Normal, Arm::Low, Eyes::Open),
        1..=8 => Pose {
            gaze: (GazeX::Middle, GazeY::Up),
            ..pose_with(x, 0, Body::Stretch, Arm::Shrug, Eyes::Half)
        },
        _ => Pose::standing(x),
    };
    let side = side_toward_middle(x, moment.stage_width).sign();
    let head_top = Pose::standing(x).head_top();
    for (index, at) in [3_u32, 5, 7].into_iter().enumerate() {
        if into == at {
            let offset = 9 + 2 * i32::try_from(index).unwrap_or(0);
            moment.marks.spawn(
                Mark::new(
                    Glyph::Dot,
                    DREAM,
                    Anchor::World,
                    (x + side * offset, head_top - 1),
                )
                .living(u16::try_from(13 - at).unwrap_or(1)),
            );
        }
    }
    Direction::bare(pose)
}
