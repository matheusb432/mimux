//! Clawd on his own: he stands, glances about, now and then hops somewhere or fidgets, and after
//! ten idle minutes sits down and sleeps. A cooling cache keeps him up, pointing at it.

use super::{
    COOLING, DREAM, Direction, Moment, NOTE, SLEEP_AFTER_TICKS, Tick, Walk, clamp_to_stage,
    random_between, side_toward_middle,
};
use crate::{
    marks::{Anchor, Drift, Glyph, HOURGLASS_STEP_LAST, Mark},
    pose::{Arm, Body, Eyes, Facing, GazeX, GazeY, Legs, Pose, Side},
};

/// The first wander comes this soon after he goes idle, then one every so often between these.
const FIRST_WANDER_TICKS: u32 = 20;
const WANDER_TICKS: (u32, u32) = (120, 240);
const FIRST_GLANCE_TICKS: u32 = 10;
const GLANCE_TICKS: (u32, u32) = (20, 50);
/// He fidgets once idle this long, then one every so often between these.
const FIDGET_IDLE_TICKS_MIN: u32 = 30;
const FIRST_FIDGET_TICKS: u32 = 100;
const FIDGET_TICKS: (u32, u32) = (150, 300);
/// Asleep, his breath and his dream marks change together on these beats.
const SLEEP_BEAT_TICKS: u32 = 20;
/// Dozing off takes a yawn and a plop onto the ground.
const DOZING_TICKS: u32 = 6;
/// The hourglass's sand runs down a step every `SAND_STEP_TICKS`, then it turns over.
const SAND_STEP_TICKS: u32 = 6;
const HOURGLASS_TURN_TICKS: u32 = 2;
/// While a cache cools, he points at the hourglass for part of every cycle.
const POINT_CYCLE_TICKS: u32 = 40;
const POINT_TICKS: (u32, u32) = (6, 26);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fidget {
    Stretch,
    Hop,
    Wave,
    LookAround,
    Hum,
}

impl Fidget {
    pub const ALL: [Self; 5] = [
        Self::Stretch,
        Self::Hop,
        Self::Wave,
        Self::LookAround,
        Self::Hum,
    ];

    fn duration_ticks(self) -> u32 {
        match self {
            Self::Stretch => 15,
            Self::Hop => 8,
            Self::Wave => 16,
            Self::LookAround => 22,
            Self::Hum => 24,
        }
    }
}

pub(super) struct Idle {
    since: Tick,
    walk: Option<Walk>,
    next_wander: Tick,
    next_glance: Tick,
    gaze: (GazeX, GazeY),
    fidget: Option<(Fidget, Tick)>,
    next_fidget: Tick,
}

impl Idle {
    pub(super) fn new(now: Tick) -> Self {
        Self {
            since: now,
            walk: None,
            next_wander: now.after(FIRST_WANDER_TICKS),
            next_glance: now.after(FIRST_GLANCE_TICKS),
            gaze: (GazeX::Middle, GazeY::Level),
            fidget: None,
            next_fidget: now.after(FIRST_FIDGET_TICKS),
        }
    }

    pub(super) fn is_asleep(&self, now: Tick) -> bool {
        now.since(self.since) > SLEEP_AFTER_TICKS
    }

    pub(super) fn ticks_until_asleep(&self, now: Tick) -> u32 {
        (SLEEP_AFTER_TICKS + 1).saturating_sub(now.since(self.since))
    }

    pub(super) fn start_fidget(&mut self, fidget: Fidget, now: Tick) {
        self.walk = None;
        self.fidget = Some((fidget, now));
    }
}

pub(super) fn direct(idle: &mut Idle, x: &mut i32, moment: &mut Moment) -> Direction {
    let now = moment.now;
    let idle_ticks = now.since(idle.since);
    if idle_ticks > SLEEP_AFTER_TICKS {
        return direct_sleep(idle_ticks - SLEEP_AFTER_TICKS - 1, *x);
    }
    if idle.walk.is_none() && idle.fidget.is_none() && now >= idle.next_wander {
        idle.next_wander = now.after(moment.random.count_between(WANDER_TICKS.0, WANDER_TICKS.1));
        let destination = pick_destination(*x, moment);
        if destination != *x {
            idle.walk = Some(Walk::new(*x, destination, now));
        }
    }
    if let Some(walk) = &mut idle.walk {
        let pose = walk.step(x, now);
        if walk.is_done(now) {
            idle.walk = None;
            idle.gaze = (GazeX::Middle, GazeY::Level);
            idle.next_glance = now.after(FIRST_GLANCE_TICKS);
        }
        return Direction::bare(pose);
    }
    if now >= idle.next_glance {
        idle.gaze = pick_gaze(moment);
        idle.next_glance = now.after(moment.random.count_between(GLANCE_TICKS.0, GLANCE_TICKS.1));
    }
    if idle.fidget.is_none() && idle_ticks > FIDGET_IDLE_TICKS_MIN && now >= idle.next_fidget {
        idle.fidget = Some((pick_fidget(moment), now));
        idle.next_fidget = now.after(moment.random.count_between(FIDGET_TICKS.0, FIDGET_TICKS.1));
    }
    let mut pose = Pose::standing(*x);
    pose.gaze = idle.gaze;
    if let Some((fidget, started)) = idle.fidget {
        let into = now.since(started);
        if into < fidget.duration_ticks() {
            return direct_fidget(fidget, into, pose, moment);
        }
        idle.fidget = None;
    }
    Direction::bare(pose)
}

fn pick_destination(x: i32, moment: &mut Moment) -> i32 {
    let distance = random_between(moment.random, 6, 18);
    let toward = if moment.random.chance(0.5) { 1 } else { -1 };
    let candidate = clamp_to_stage(x + toward * distance, moment.stage_width, 0, Side::Right);
    if (candidate - x).abs() < 4 {
        clamp_to_stage(x - toward * distance, moment.stage_width, 0, Side::Right)
    } else {
        candidate
    }
}

fn pick_gaze(moment: &mut Moment) -> (GazeX, GazeY) {
    let across = [GazeX::Left, GazeX::Middle, GazeX::Right];
    let tilt = if moment.random.chance(0.6) {
        GazeY::Level
    } else if moment.random.chance(0.5) {
        GazeY::Up
    } else {
        GazeY::Down
    };
    let index = usize::try_from(moment.random.count_between(0, 2)).unwrap_or(1);
    (across[index], tilt)
}

fn pick_fidget(moment: &mut Moment) -> Fidget {
    let index = usize::try_from(moment.random.count_between(0, 4)).unwrap_or(0);
    Fidget::ALL[index]
}

fn direct_fidget(fidget: Fidget, into: u32, mut pose: Pose, moment: &mut Moment) -> Direction {
    pose.gaze = (GazeX::Middle, GazeY::Level);
    match fidget {
        Fidget::Stretch => match into {
            0..=1 => pose.arms = [Arm::Up; 2],
            2..=8 => {
                pose.arms = [Arm::Upright; 2];
                pose.body = Body::Stretch;
                pose.eyes = Eyes::Closed;
            }
            9..=10 => {
                pose.arms = [Arm::Low; 2];
                pose.body = Body::Squash;
                pose.eyes = Eyes::Closed;
            }
            11..=12 => pose.eyes = Eyes::Half,
            _ => {}
        },
        Fidget::Hop => {
            let (lift, body, legs, arm) = match into {
                0 => (0, Body::Squash, Legs::Stand, Arm::Low),
                1 | 4 => (1, Body::Stretch, Legs::Stand, Arm::Up),
                2..=3 => (3, Body::Normal, Legs::Kick, Arm::Upright),
                5 => (0, Body::Wide, Legs::Stand, Arm::Low),
                6 => (0, Body::Stretch, Legs::Stand, Arm::Rest),
                _ => (0, Body::Normal, Legs::Stand, Arm::Rest),
            };
            pose.lift = lift;
            pose.body = body;
            pose.legs = legs;
            pose.arms = [arm; 2];
        }
        Fidget::Wave => {
            let side = side_toward_middle(pose.x, moment.stage_width);
            *pose.arm_mut(side) = match into {
                0..=11 if (into / 2).is_multiple_of(2) => Arm::Upright,
                0..=11 => Arm::Up,
                12..=13 => Arm::Raise,
                _ => Arm::Rest,
            };
            if into < 12 {
                pose.eyes = Eyes::Happy;
            }
        }
        Fidget::LookAround => match into {
            0..=5 => pose.facing = Facing::Left,
            8..=13 => pose.facing = Facing::Right,
            16..=19 => pose.gaze = (GazeX::Middle, GazeY::Up),
            _ => {}
        },
        Fidget::Hum => {
            pose.eyes = Eyes::Happy;
            pose.x += match into / 6 {
                0 => -1,
                2 => 1,
                _ => 0,
            };
            if into.is_multiple_of(8) {
                let side = side_toward_middle(pose.x, moment.stage_width);
                moment.marks.spawn(
                    Mark::new(Glyph::Note, NOTE, Anchor::Head, (side.sign() * 8 - 1, 0))
                        .drifting(Drift::every(2, (side.sign(), 1)))
                        .living(12),
                );
            }
        }
    }
    Direction::bare(pose)
}

/// Asleep he sits, his eyes shut, and breathes and dreams on slow beats: a small Z, then a big
/// one higher, then none.
fn direct_sleep(asleep_ticks: u32, x: i32) -> Direction {
    let mut pose = Pose::standing(x);
    if asleep_ticks < DOZING_TICKS {
        match asleep_ticks {
            0..=2 => {
                pose.body = Body::Stretch;
                pose.arms = [Arm::Upright; 2];
                pose.eyes = Eyes::Closed;
            }
            3 => {
                pose.legs = Legs::Tucked;
                pose.body = Body::Squash;
                pose.arms = [Arm::Low; 2];
                pose.eyes = Eyes::Half;
            }
            _ => {
                pose.legs = Legs::Tucked;
                pose.arms = [Arm::Low; 2];
                pose.eyes = Eyes::Half;
            }
        }
        return Direction::bare(pose);
    }
    pose.legs = Legs::Tucked;
    pose.arms = [Arm::Low; 2];
    pose.eyes = Eyes::Closed;
    let beat = (asleep_ticks - DOZING_TICKS) / SLEEP_BEAT_TICKS;
    if beat % 2 == 1 {
        pose.body = Body::Dip;
    }
    let dream_side = if x - 16 >= 0 { -1 } else { 1 };
    let dream = match beat % 3 {
        0 => Some(Mark::new(
            Glyph::SmallZ,
            DREAM,
            Anchor::Head,
            (if dream_side < 0 { -11 } else { 8 }, 1),
        )),
        1 => Some(Mark::new(
            Glyph::BigZ,
            DREAM,
            Anchor::Head,
            (if dream_side < 0 { -14 } else { 10 }, 4),
        )),
        _ => None,
    };
    Direction {
        pose,
        prop: None,
        head_mark: dream,
    }
}

/// Clawd stays put, glances up at the hourglass over his head and points at it, tapping a foot
/// as its sand runs down.
pub(super) fn direct_cache_warning(x: i32, warning_ticks: u32, moment: &Moment) -> Direction {
    let side = side_toward_middle(x, moment.stage_width);
    let mut pose = Pose::standing(x);
    let cycle = warning_ticks % POINT_CYCLE_TICKS;
    if (POINT_TICKS.0..POINT_TICKS.1).contains(&cycle) {
        *pose.arm_mut(side) = Arm::Point;
        pose.gaze = (GazeX::Middle, GazeY::Up);
    }
    if (warning_ticks / 3) % 2 == 1 {
        pose.legs = if side == Side::Right {
            Legs::StepA
        } else {
            Legs::StepB
        };
    }
    Direction {
        pose,
        prop: None,
        head_mark: Some(hourglass(warning_ticks)),
    }
}

/// The hourglass over his head: its sand runs down in steps, then it turns over.
pub(super) fn hourglass(warning_ticks: u32) -> Mark {
    let cycle_ticks = SAND_STEP_TICKS * (u32::from(HOURGLASS_STEP_LAST) + 1) + HOURGLASS_TURN_TICKS;
    let into = warning_ticks % cycle_ticks;
    let glyph = u8::try_from(into / SAND_STEP_TICKS)
        .ok()
        .filter(|step| *step <= HOURGLASS_STEP_LAST)
        .map_or(Glyph::HourglassTurning, |sand_step| Glyph::Hourglass {
            sand_step,
        });
    Mark::over_head(glyph, COOLING, 2)
}
