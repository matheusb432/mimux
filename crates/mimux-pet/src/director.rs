//! Decides what Clawd does from the sessions' report and the time: a reaction when a prompt
//! arrives or a turn ends, otherwise the act for the session's activity, with breaths and blinks
//! on top. Every act is a script of poses counted in ticks of a tenth of a second.

mod idle;
mod reactions;
#[cfg(test)]
mod tests;
mod work;

pub use idle::Fidget;
use idle::Idle;
use reactions::Reaction;
use work::Scene;

use crate::{
    canvas::Rgba,
    marks::{Mark, Marks},
    pose::{Arm, Body, Eyes, Facing, HALF_SPAN, Legs, Pose, Prop, Side},
    random::Random,
    report::{Activity, CrowdReport, TurnEnding, WorkKind},
};

pub const TICK_S: f32 = 0.1;
const MARK: Rgba = Rgba::rgb(0xf2, 0xc6, 0x6d);
const SPARKLE: Rgba = Rgba::rgb(0xff, 0xe9, 0xa8);
const DREAM: Rgba = Rgba::rgb(0xa9, 0xa9, 0xb8);
const NOTE: Rgba = Rgba::rgb(0xc5, 0xa3, 0xff);
const SWEAT: Rgba = Rgba::rgb(0x7c, 0xc4, 0xf2);
pub const HEART: Rgba = Rgba::rgb(0xf2, 0x7b, 0x8f);
const WORD: Rgba = Rgba::rgb(0xe6, 0xe1, 0xd8);
const RUNE: Rgba = Rgba::rgb(0xb8, 0x8c, 0xff);
const FOAM: Rgba = Rgba::rgb(0xd8, 0xf0, 0xfb);
const COOLING: Rgba = Rgba::rgb(0xfa, 0xb3, 0x87);
const CODE_INKS: [Rgba; 3] = [WORD, Rgba::rgb(0xa4, 0xe0, 0x9c), NOTE];

const STAGE_MARGIN: i32 = 1;
/// How far inside either edge of the stage Clawd's middle stays.
pub const STAGE_INSET: u8 = HALF_SPAN + 1;
/// Idle this long, he falls asleep.
pub const SLEEP_AFTER_TICKS: u32 = 10 * 60 * 10;

/// A moment on the stage's clock, counted in ticks from its start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tick(u64);

impl Tick {
    pub const START: Self = Self(0);

    fn next(self) -> Self {
        Self(self.0 + 1)
    }

    fn after(self, ticks: u32) -> Self {
        Self(self.0 + u64::from(ticks))
    }

    /// Ticks from `earlier` to this one, or zero before it.
    fn since(self, earlier: Self) -> u32 {
        u32::try_from(self.0.saturating_sub(earlier.0)).unwrap_or(u32::MAX)
    }

    /// Where this tick falls in a cycle of `period` ticks that repeats from the start.
    fn phase(self, period: u32) -> u32 {
        u32::try_from(self.0 % u64::from(period.max(1))).unwrap_or(0)
    }

    fn seed(self) -> u32 {
        u32::try_from(self.0 & u64::from(u32::MAX)).unwrap_or(0)
    }
}

/// A tick's direction: Clawd's pose, the prop he works with, and a mark that rides over his head
/// for as long as the act lasts.
pub struct Direction {
    pub pose: Pose,
    pub prop: Option<Prop>,
    pub head_mark: Option<Mark>,
}

impl Direction {
    pub(crate) fn bare(pose: Pose) -> Self {
        Self {
            pose,
            prop: None,
            head_mark: None,
        }
    }
}

/// Whether Clawd warns that a session's prompt cache is about to go cold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CacheAlert {
    #[default]
    Quiet,
    Cooling,
}

const TYPING: Activity = Activity::Working {
    work: WorkKind::Typing,
};
const ASKING: Activity = Activity::Working {
    work: WorkKind::Asking,
};
const DELEGATING: Activity = Activity::Working {
    work: WorkKind::Delegating,
};

/// What every act reads and spawns into this tick.
struct Moment<'tick> {
    now: Tick,
    stage_width: i32,
    random: &'tick mut Random,
    marks: &'tick mut Marks,
}

pub struct Director {
    random: Random,
    now: Tick,
    stage_width: i32,
    /// His middle line, which every act starts from and walks moves.
    x: i32,
    has_report: bool,
    prompt_serial: u64,
    ended_turn_serial: u64,
    reaction: Option<(Reaction, Tick)>,
    activity: Activity,
    cache_alert: CacheAlert,
    cache_alert_since: Tick,
    /// The act for the current activity; it starts over when he lands or the activity changes.
    scene: Option<Scene>,
    idle: Idle,
    blink: Blink,
}

impl Director {
    pub fn new(seed: u64, stage_width: i32) -> Self {
        let x = stage_width / 2;
        Self {
            random: Random::new(seed),
            now: Tick::START,
            stage_width,
            x,
            has_report: false,
            prompt_serial: 0,
            ended_turn_serial: 0,
            reaction: None,
            activity: Activity::Idle,
            cache_alert: CacheAlert::Quiet,
            cache_alert_since: Tick::START,
            scene: None,
            idle: Idle::new(Tick::START),
            blink: Blink {
                next: Tick::START.after(15),
                started: None,
            },
        }
    }

    pub fn x(&self) -> i32 {
        self.x
    }

    pub(crate) fn relocate(&mut self, stage_width: i32, x: i32) {
        self.stage_width = stage_width;
        self.x = x;
        self.scene = None;
        self.idle = Idle::new(self.now);
    }

    /// Plays a fidget now, for offscreen clips that show each one.
    pub(crate) fn start_fidget(&mut self, fidget: Fidget) {
        self.idle.start_fidget(fidget, self.now);
    }

    /// How many more idle ticks until he falls asleep, at most `SLEEP_AFTER_TICKS + 1`.
    pub(crate) fn ticks_until_asleep(&self) -> u32 {
        self.idle.ticks_until_asleep(self.now)
    }

    /// Advances one tick. Asking outranks a cache alert: the question mark stays the only mark
    /// while a session asks.
    pub fn direct(
        &mut self,
        report: &CrowdReport,
        cache_alert: CacheAlert,
        marks: &mut Marks,
    ) -> Direction {
        self.now = self.now.next();
        self.take_cues(report, marks);
        if cache_alert != self.cache_alert {
            self.cache_alert = cache_alert;
            self.cache_alert_since = self.now;
            self.idle = Idle::new(self.now);
        }
        if report.activity != self.activity {
            self.activity = report.activity;
            if !self
                .scene
                .as_ref()
                .is_some_and(|scene| scene.carries_into(report.activity))
            {
                self.scene = None;
            }
            if self.activity == Activity::Idle {
                self.idle = Idle::new(self.now);
            }
        }
        self.reaction = self
            .reaction
            .filter(|(reaction, started)| self.now.since(*started) < reaction.duration_ticks());
        let mut direction = match self.reaction {
            Some((reaction, started)) => {
                let mut moment = Moment {
                    now: self.now,
                    stage_width: self.stage_width,
                    random: &mut self.random,
                    marks,
                };
                reactions::direct(reaction, self.now.since(started), self.x, &mut moment)
            }
            None => self.direct_activity(report, marks),
        };
        if direction.pose.eyes == Eyes::Open {
            direction.pose.eyes = self.blink.eyes(self.now, &mut self.random);
        }
        direction
    }

    fn take_cues(&mut self, report: &CrowdReport, marks: &mut Marks) {
        let ended_turn_serial = report.ended_turn.map_or(0, |ended| ended.serial);
        let is_new_prompt = report.prompt_serial != self.prompt_serial;
        let is_new_ending = ended_turn_serial != self.ended_turn_serial;
        self.prompt_serial = report.prompt_serial;
        self.ended_turn_serial = ended_turn_serial;
        if !self.has_report {
            self.has_report = true;
            return;
        }
        // One report can carry both cues: a session idle again ended its turn after the prompt,
        // while a busy one took the prompt after its turn ended.
        let is_ending_last = is_new_ending && (!is_new_prompt || report.activity == Activity::Idle);
        let reaction = if is_ending_last {
            match report.ended_turn.map(|ended| ended.ending) {
                Some(TurnEnding::Answer) => Reaction::Celebrate,
                Some(TurnEnding::Error) => Reaction::Oops,
                Some(TurnEnding::Aborted) | None => Reaction::Shrug,
            }
        } else if is_new_prompt {
            let was_asleep = self.activity == Activity::Idle && self.idle.is_asleep(self.now);
            Reaction::Notice { was_asleep }
        } else {
            return;
        };
        marks.clear_head_marks();
        self.reaction = Some((reaction, self.now));
        self.idle = Idle::new(self.now);
    }

    fn is_warning(&self) -> bool {
        self.cache_alert == CacheAlert::Cooling && self.activity != ASKING
    }

    fn direct_activity(&mut self, report: &CrowdReport, marks: &mut Marks) -> Direction {
        let is_warning = self.is_warning();
        let warning_ticks = self.now.since(self.cache_alert_since);
        let mut moment = Moment {
            now: self.now,
            stage_width: self.stage_width,
            random: &mut self.random,
            marks,
        };
        if self.activity == Activity::Idle {
            return if is_warning {
                idle::direct_cache_warning(self.x, warning_ticks, &moment)
            } else {
                idle::direct(&mut self.idle, &mut self.x, &mut moment)
            };
        }
        let scene = self.scene.get_or_insert_with(|| {
            Scene::open(self.activity, (self.x, self.stage_width), self.now)
        });
        let is_typing = matches!(report.activity, TYPING | DELEGATING);
        let mut direction = scene.direct(is_typing, &mut self.x, &mut moment);
        if self.activity == DELEGATING && self.now.phase(work::NOTE_BEAT_TICKS) == 0 {
            work::hum_note(&direction.pose, &mut moment);
        }
        // The warning outranks the act's own mark, such as the thinking ellipsis.
        if is_warning {
            direction.head_mark = Some(idle::hourglass(warning_ticks));
        }
        direction
    }
}

struct Blink {
    next: Tick,
    started: Option<Tick>,
}

impl Blink {
    /// Open eyes half close, shut for a tick, and open again; now and then a second blink
    /// follows.
    fn eyes(&mut self, now: Tick, random: &mut Random) -> Eyes {
        if self.started.is_none() && now >= self.next {
            self.started = Some(now);
            let gap_ticks = if random.chance(0.2) {
                4
            } else {
                random.count_between(30, 70)
            };
            self.next = now.after(gap_ticks);
        }
        let Some(started) = self.started else {
            return Eyes::Open;
        };
        match now.since(started) {
            0 => Eyes::Half,
            1 => Eyes::Closed,
            _ => {
                self.started = None;
                Eyes::Open
            }
        }
    }
}

/// A standing pose turned toward `facing`.
fn facing(x: i32, facing: Facing) -> Pose {
    Pose {
        facing,
        ..Pose::standing(x)
    }
}

/// The hop he walks with, a tick a frame: up off a stretch, a kick at the top, and a squash as
/// he lands, a pixel along each tick.
const HOP: [(u8, Body, Legs, Arm); 4] = [
    (1, Body::Stretch, Legs::Stand, Arm::Rest),
    (2, Body::Normal, Legs::Kick, Arm::Raise),
    (1, Body::Normal, Legs::Stand, Arm::Rest),
    (0, Body::Squash, Legs::Stand, Arm::Low),
];

/// A walk to `destination`: a crouch facing it, hops a pixel a tick, a landing squash and a
/// stretch, then a moment still before he turns back.
#[derive(Clone, Copy, Debug)]
struct Walk {
    destination: i32,
    side: Side,
    started: Tick,
    arrived: Option<Tick>,
}

const WALK_CROUCH_TICKS: u32 = 2;
/// From arriving: a squash, a stretch, and four ticks facing on, then done.
const WALK_SETTLE_TICKS: u32 = 6;

impl Walk {
    fn new(from_x: i32, destination: i32, now: Tick) -> Self {
        Self {
            destination,
            side: Side::from_distance(destination - from_x),
            started: now,
            arrived: None,
        }
    }

    fn is_done(&self, now: Tick) -> bool {
        self.arrived
            .is_some_and(|arrived| now.since(arrived) >= WALK_SETTLE_TICKS)
    }

    /// His pose for this tick of the walk, moving `x` along.
    fn step(&mut self, x: &mut i32, now: Tick) -> Pose {
        let side = self.side;
        let turned = facing(*x, Facing::toward(side));
        let into = now.since(self.started);
        if into < WALK_CROUCH_TICKS {
            return Pose {
                body: Body::Squash,
                arms: [Arm::Low; 2],
                ..turned
            };
        }
        if let Some(arrived) = self.arrived {
            let after = now.since(arrived);
            let mut settled = Pose {
                facing: turned.facing,
                ..Pose::standing(*x)
            };
            settled.body = match after {
                1 => Body::Squash,
                2 => Body::Stretch,
                _ => Body::Normal,
            };
            if after == 1 {
                settled.arms = [Arm::Low; 2];
            }
            return settled;
        }
        let hop_index = usize::try_from((into - WALK_CROUCH_TICKS) % 4).unwrap_or(0);
        let (lift, body, legs, arm) = HOP[hop_index];
        if *x != self.destination {
            *x += side.sign();
        }
        let is_landing = hop_index == HOP.len() - 1;
        if *x == self.destination && is_landing {
            self.arrived = Some(now);
        }
        Pose {
            lift,
            body,
            legs,
            arms: [arm; 2],
            ..facing(*x, turned.facing)
        }
    }
}

fn side_toward_middle(x: i32, stage_width: i32) -> Side {
    if x <= stage_width / 2 {
        Side::Right
    } else {
        Side::Left
    }
}

/// Keeps Clawd on stage, with `reach` clear on `side` for a prop beside him.
fn clamp_to_stage(x: i32, stage_width: i32, reach: i32, side: Side) -> i32 {
    let half_span = i32::from(HALF_SPAN);
    let inset = i32::from(STAGE_INSET);
    let (low, high) = match side {
        Side::Right => (inset, stage_width - STAGE_MARGIN - reach.max(half_span)),
        Side::Left => (STAGE_MARGIN + reach.max(half_span), stage_width - inset),
    };
    if low > high {
        stage_width / 2
    } else {
        x.clamp(low, high)
    }
}

/// A count drawn uniformly from `low..=high`, as an `i32`.
fn random_between(random: &mut Random, low: i32, high: i32) -> i32 {
    let span = u32::try_from(high - low).unwrap_or(0);
    low + i32::try_from(random.count_between(0, span)).unwrap_or(0)
}
