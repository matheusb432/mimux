//! Decides what Clawd does from the mod's report and the time: a reaction when a prompt arrives or
//! a turn ends, otherwise the act for the session's activity, with breathing and blinking on top.

use std::f32::consts::TAU;

use crate::{
    canvas::Rgba,
    paint::{
        HAMMER_REACH, Look, NAIL_HEIGHT_MAX, NAIL_OFFSET, SIDE_LAPTOP_HINGE_OFFSET,
        SIDE_LAPTOP_REACH, TERMINAL_REACH,
    },
    particles::{
        Anchor, ELLIPSIS_STEP_LAST, Glyph, HEAD_MARK_LIFE_S, HOURGLASS_STEP_LAST, Particle,
        Particles, ease_out_back,
    },
    pose::{Arm, Eyes, HALF_SPAN, LaptopHold, Pose, Prop, Side, wave_height},
    random::Random,
    report::{Activity, CrowdReport, TurnEnding, WorkKind},
    rig::Intent,
};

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

const STAGE_MARGIN: f32 = 1.0;
/// How far inside either edge of the stage Clawd's middle stays.
pub const STAGE_INSET: f32 = HALF_SPAN + STAGE_MARGIN;
const SLEEP_AFTER_S: f32 = 10.0 * 60.0;
const NOTICE_S: f32 = 0.85;
const CELEBRATE_S: f32 = 1.9;
const OOPS_S: f32 = 2.0;
const SHRUG_S: f32 = 1.3;
const HAMMER_CYCLE_S: f32 = 0.95;
/// Fractions of the hammer's cycle: it lifts off the nail until `HAMMER_RAISE_END`, waits overhead
/// until `HAMMER_SWING_START`, and strikes at `HAMMER_STRIKE`.
const HAMMER_RAISE_END: f32 = 0.45;
const HAMMER_SWING_START: f32 = 0.58;
const HAMMER_STRIKE: f32 = 0.66;
const NAIL_SINK_PER_STRIKE: f32 = 0.7;
const PAGE_TURN_S: f32 = 0.45;
/// How long the thinking ellipsis holds each step of its dots filling and emptying.
const THINKING_DOTS_STEP_S: f32 = 0.3;
/// How often a note rises from Clawd's head while agents work for him.
const NOTE_BEAT_S: f32 = 0.8;
/// The laptop setup's steps, in seconds, timed after the Claude Code animation it copies: the lid
/// opens in his raised hand, the laptop swings to the floor, he rests his arm on it, then throws
/// both arms up as he turns to it.
const LAPTOP_OPEN_S: f32 = 0.3;
const LAPTOP_SWING_S: f32 = 0.1;
const LAPTOP_SET_S: f32 = 0.25;
const LAPTOP_TURN_S: f32 = 0.2;
const KEY_DOWN_S: f32 = 0.06;
const KEYS_RESUME_S: f32 = 0.2;
/// The hourglass's sand runs down in steps over one cycle, then it turns over.
const HOURGLASS_CYCLE_S: f32 = 2.4;

/// A moment on the stage's clock. It counts in f64 because an f32 clock drops frame-sized steps
/// after days of uptime; spans between moments stay short enough for f32.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
struct StageInstant(f64);

impl StageInstant {
    const START: Self = Self(0.0);

    fn after(self, duration_s: f32) -> Self {
        Self(self.0 + f64::from(duration_s))
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "spans between the stage's moments stay far within f32's range"
    )]
    fn since(self, earlier: Self) -> f32 {
        (self.0 - earlier.0) as f32
    }

    /// How far this moment falls into a cycle of `period_s` that repeats from the start.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the remainder stays below `period_s`, an f32"
    )]
    fn phase_s(self, period_s: f32) -> f32 {
        self.0.rem_euclid(f64::from(period_s)) as f32
    }

    /// The angle, in radians, of an oscillation with `period_s` at this moment.
    fn angle(self, period_s: f32) -> f32 {
        self.phase_s(period_s) / period_s * TAU
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "a seed only needs to differ between moments"
    )]
    fn seed(self) -> u32 {
        (self.0 as f32).to_bits()
    }
}

/// A frame's worth of direction: where Clawd should be, the prop he works with, and a mark that
/// rides above his head for as long as the act lasts.
pub struct Direction {
    pub intent: Intent,
    pub prop: Option<Prop>,
    pub head_mark: Option<Particle>,
}

impl Direction {
    fn bare(intent: Intent) -> Self {
        Self {
            intent,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reaction {
    Notice { was_asleep: bool },
    Celebrate,
    Oops,
    Shrug,
}

impl Reaction {
    fn duration_s(self) -> f32 {
        match self {
            Self::Notice { .. } => NOTICE_S,
            Self::Celebrate => CELEBRATE_S,
            Self::Oops => OOPS_S,
            Self::Shrug => SHRUG_S,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fidget {
    Stretch,
    Hop,
    Wave(Side),
    LookAround,
    Hum,
}

impl Fidget {
    fn duration_s(self) -> f32 {
        match self {
            Self::Stretch => 1.7,
            Self::Hop => 0.75,
            Self::Wave(_) => 1.5,
            Self::LookAround => 2.0,
            Self::Hum => 2.4,
        }
    }
}

struct Idle {
    since: StageInstant,
    destination_x: f32,
    next_wander: StageInstant,
    next_glance: StageInstant,
    gaze: (f32, f32),
    fidget: Option<(Fidget, StageInstant)>,
    next_fidget: StageInstant,
    next_zee: StageInstant,
    next_hum_note: StageInstant,
}

impl Idle {
    fn new(now: StageInstant, x: f32) -> Self {
        Self {
            since: now,
            destination_x: x,
            next_wander: now.after(2.0),
            next_glance: now.after(1.0),
            gaze: (0.0, 0.0),
            fidget: None,
            next_fidget: now.after(6.0),
            next_zee: now,
            next_hum_note: now,
        }
    }

    fn is_asleep(&self, now: StageInstant) -> bool {
        now.since(self.since) > SLEEP_AFTER_S
    }
}

struct Blink {
    next: StageInstant,
    started: Option<StageInstant>,
}

impl Blink {
    /// How open the lids are: they snap shut, hold a beat, and ease open.
    fn openness(&mut self, now: StageInstant, random: &mut Random) -> f32 {
        if self.started.is_none() && now >= self.next {
            self.started = Some(now);
            let gap_s = if random.chance(0.2) {
                0.3
            } else {
                random.range(2.2, 5.5)
            };
            self.next = now.after(gap_s);
        }
        let Some(started) = self.started else {
            return 1.0;
        };
        match now.since(started) {
            elapsed if elapsed < 0.06 => 1.0 - elapsed / 0.06,
            elapsed if elapsed < 0.11 => 0.0,
            elapsed if elapsed < 0.2 => (elapsed - 0.11) / 0.09,
            _ => {
                self.started = None;
                1.0
            }
        }
    }
}

enum Scene {
    Think {
        side: Side,
        destination_x: f32,
        next_pace: StageInstant,
    },
    Write {
        home_x: f32,
        next_word: StageInstant,
    },
    Terminal {
        side: Side,
        home_x: f32,
        typed_lines: f32,
        pause_until: StageInstant,
        line_seed: u32,
    },
    Laptop(LaptopScene),
    Book(BookScene),
    Hammer {
        side: Side,
        home_x: f32,
        nail_height: f32,
        strike_count: u32,
        nail_shown: StageInstant,
    },
    Surf {
        wave_phase: f32,
        next_spray: StageInstant,
    },
    Ask {
        home_x: f32,
    },
}

impl Scene {
    /// Whether the act carries on through a change to `activity` instead of starting over: the
    /// laptop stays out while the session thinks between commands.
    fn carries_into(&self, activity: Activity) -> bool {
        matches!(self, Self::Laptop(_))
            && matches!(activity, Activity::Thinking | TYPING | DELEGATING)
    }
}

/// A scene and when it opened, which its timing counts from: a scene reopened after Clawd lands
/// starts over.
struct OpenScene {
    scene: Scene,
    opened: StageInstant,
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

pub struct Director {
    look: Look,
    random: Random,
    now: StageInstant,
    stage_width: f32,
    has_report: bool,
    prompt_serial: u64,
    ended_turn_serial: u64,
    reaction: Option<(Reaction, StageInstant)>,
    activity: Activity,
    cache_alert: CacheAlert,
    cache_alert_since: StageInstant,
    scene: Option<OpenScene>,
    idle: Idle,
    blink: Blink,
}

/// What every act reads and spawns into this frame.
struct Moment<'frame> {
    now: StageInstant,
    previous_frame: StageInstant,
    stage_width: f32,
    pose: &'frame Pose,
    random: &'frame mut Random,
    particles: &'frame mut Particles,
}

impl Moment<'_> {
    fn delta_s(&self) -> f32 {
        self.now.since(self.previous_frame)
    }

    /// Whether a beat of a clock ticking every `period_s` fell within this frame.
    fn is_beat(&self, period_s: f32) -> bool {
        self.now.phase_s(period_s) < self.previous_frame.phase_s(period_s)
    }

    fn span_since(&self, started: StageInstant) -> ActSpan {
        ActSpan {
            before_s: self.previous_frame.since(started),
            elapsed_s: self.now.since(started),
        }
    }
}

/// How long an act has run, as of the previous frame and as of this one.
#[derive(Clone, Copy, Debug)]
struct ActSpan {
    before_s: f32,
    elapsed_s: f32,
}

impl ActSpan {
    /// Whether the act reached `at_s` during this frame. Each frame's span starts where the
    /// previous one ended, so a moment comes due exactly once however uneven the frames.
    fn is_due(self, at_s: f32) -> bool {
        self.before_s < at_s && at_s <= self.elapsed_s
    }
}

impl Director {
    pub(crate) fn relocate(&mut self, stage_width: f32, x: f32) {
        self.stage_width = stage_width;
        self.scene = None;
        self.idle = Idle::new(self.now, x);
    }

    pub fn new(seed: u64, stage_width: f32, look: Look) -> Self {
        let x = stage_width / 2.0;
        Self {
            look,
            random: Random::new(seed),
            now: StageInstant::START,
            stage_width,
            has_report: false,
            prompt_serial: 0,
            ended_turn_serial: 0,
            reaction: None,
            activity: Activity::Idle,
            cache_alert: CacheAlert::Quiet,
            cache_alert_since: StageInstant::START,
            scene: None,
            idle: Idle::new(StageInstant::START, x),
            blink: Blink {
                next: StageInstant::START.after(1.5),
                started: None,
            },
        }
    }

    /// Asking outranks a cache alert: the question mark stays the only mark while a session asks.
    pub fn direct(
        &mut self,
        report: &CrowdReport,
        cache_alert: CacheAlert,
        pose: &Pose,
        delta_s: f32,
        particles: &mut Particles,
    ) -> Direction {
        let previous_frame = self.now;
        self.now = self.now.after(delta_s);
        self.take_cues(report, pose, particles);
        if cache_alert != self.cache_alert {
            self.cache_alert = cache_alert;
            self.cache_alert_since = self.now;
            self.idle = Idle::new(self.now, pose.x);
        }
        if report.activity != self.activity {
            self.activity = report.activity;
            if !self
                .scene
                .as_ref()
                .is_some_and(|open| open.scene.carries_into(report.activity))
            {
                self.scene = None;
            }
            if self.activity == Activity::Idle {
                self.idle = Idle::new(self.now, pose.x);
            }
        }
        let reaction = self
            .reaction
            .filter(|(reaction, started)| self.now.since(*started) < reaction.duration_s());
        self.reaction = reaction;

        let is_asleep = self.reaction.is_none()
            && self.activity == Activity::Idle
            && !self.is_warning()
            && self.idle.is_asleep(self.now);
        let mut direction = match self.reaction {
            Some((reaction, started)) => {
                let mut moment = Moment {
                    now: self.now,
                    previous_frame,
                    stage_width: self.stage_width,
                    pose,
                    random: &mut self.random,
                    particles,
                };
                let span = moment.span_since(started);
                direct_reaction(reaction, span, &mut moment)
            }
            None => self.direct_activity(report, pose, previous_frame, particles),
        };
        if !is_asleep {
            let breath = self.now.angle(3.2).sin() * 0.025;
            direction.intent.squash += breath;
        }
        if direction.intent.eyes == Eyes::Open {
            direction.intent.eye_openness *= self.blink.openness(self.now, &mut self.random);
        }
        direction
    }

    fn take_cues(&mut self, report: &CrowdReport, pose: &Pose, particles: &mut Particles) {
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
        self.start_reaction(reaction, pose, particles);
    }

    fn is_warning(&self) -> bool {
        self.cache_alert == CacheAlert::Cooling && self.activity != ASKING
    }

    fn start_reaction(&mut self, reaction: Reaction, pose: &Pose, particles: &mut Particles) {
        particles.clear_head_marks();
        self.reaction = Some((reaction, self.now));
        self.idle = Idle::new(self.now, pose.x);
    }

    fn direct_activity(
        &mut self,
        report: &CrowdReport,
        pose: &Pose,
        previous_frame: StageInstant,
        particles: &mut Particles,
    ) -> Direction {
        let is_warning = self.is_warning();
        let warning_s = self.now.since(self.cache_alert_since);
        let mut moment = Moment {
            now: self.now,
            previous_frame,
            stage_width: self.stage_width,
            pose,
            random: &mut self.random,
            particles,
        };
        if self.activity == Activity::Idle {
            return if is_warning {
                direct_cache_warning(self.idle.destination_x, warning_s, &moment)
            } else {
                direct_idle(&mut self.idle, &mut moment)
            };
        }
        let open = self.scene.get_or_insert_with(|| OpenScene {
            scene: open_scene(
                self.activity,
                (pose.x, self.stage_width),
                self.now,
                self.look,
            ),
            opened: self.now,
        });
        let mut direction = direct_scene(open, report, &mut moment);
        if self.activity == DELEGATING && moment.is_beat(NOTE_BEAT_S) {
            hum(&mut moment);
        }
        // The warning outranks the act's own mark, such as the thinking ellipsis.
        if is_warning {
            direction.head_mark = Some(hourglass(warning_s, 4.5));
        }
        direction
    }
}

fn open_scene(
    activity: Activity,
    (x, stage_width): (f32, f32),
    now: StageInstant,
    look: Look,
) -> Scene {
    let home_x = clamp_to_stage(x, stage_width, 0.0, Side::Right);
    let side = side_toward_middle(x, stage_width);
    let seed = now.seed();
    match activity {
        Activity::Idle | Activity::Thinking => Scene::Think {
            side,
            destination_x: home_x,
            next_pace: now.after(1.5),
        },
        Activity::Answering => Scene::Write {
            home_x,
            next_word: now.after(0.3),
        },
        Activity::Working { work } => match work {
            WorkKind::Typing | WorkKind::Delegating => match look {
                Look::Classic => Scene::Terminal {
                    side,
                    home_x: clamp_to_stage(x, stage_width, TERMINAL_REACH, side),
                    typed_lines: 0.0,
                    pause_until: now.after(0.3),
                    line_seed: seed,
                },
                Look::Radio => Scene::Laptop(LaptopScene::new(
                    side,
                    clamp_to_stage(x, stage_width, SIDE_LAPTOP_REACH, side),
                    now,
                )),
            },
            WorkKind::Reading | WorkKind::Studying => Scene::Book(BookScene {
                home_x,
                is_grimoire: work == WorkKind::Studying,
                line_seed: seed,
                next_turn: now.after(1.8),
                turn_started: None,
                next_rune: now.after(0.2),
            }),
            WorkKind::Hammering => Scene::Hammer {
                side,
                home_x: clamp_to_stage(x, stage_width, HAMMER_REACH, side),
                nail_height: NAIL_HEIGHT_MAX,
                strike_count: 0,
                nail_shown: now,
            },
            WorkKind::Surfing => Scene::Surf {
                wave_phase: 0.0,
                next_spray: now,
            },
            WorkKind::Asking => Scene::Ask { home_x },
        },
    }
}

fn direct_scene(open: &mut OpenScene, report: &CrowdReport, moment: &mut Moment) -> Direction {
    let elapsed_s = moment.now.since(open.opened);
    match &mut open.scene {
        Scene::Think {
            side,
            destination_x,
            next_pace,
        } => direct_think(*side, destination_x, next_pace, moment),
        Scene::Write { home_x, next_word } => direct_write(*home_x, next_word, moment),
        Scene::Terminal {
            side,
            home_x,
            typed_lines,
            pause_until,
            line_seed,
        } => direct_terminal(*side, *home_x, typed_lines, pause_until, *line_seed, moment),
        Scene::Book(book) => direct_book(book, elapsed_s, moment),
        Scene::Hammer {
            side,
            home_x,
            nail_height,
            strike_count,
            nail_shown,
        } => direct_hammer(
            *side,
            *home_x,
            nail_height,
            strike_count,
            nail_shown,
            elapsed_s,
            moment,
        ),
        Scene::Surf {
            wave_phase,
            next_spray,
        } => direct_surf(wave_phase, next_spray, elapsed_s, moment),
        Scene::Laptop(laptop) => {
            let is_typing = matches!(report.activity, TYPING | DELEGATING);
            direct_laptop(laptop, elapsed_s, is_typing, moment)
        }
        Scene::Ask { home_x } => direct_ask(*home_x, elapsed_s, moment),
    }
}

fn direct_reaction(reaction: Reaction, span: ActSpan, moment: &mut Moment) -> Direction {
    let elapsed_s = span.elapsed_s;
    let mut intent = Intent::standing(moment.pose.x);
    match reaction {
        Reaction::Notice { was_asleep } => {
            let peak = if was_asleep { 4.0 } else { 3.0 };
            if elapsed_s < 0.1 {
                intent.squash = 0.3;
                intent.arms = [arm(-0.3, 0.0, 0.0); 2];
            } else {
                intent.lift = jump(elapsed_s, 0.1, 0.42, peak);
                intent.arms = [arm(0.9, 0.6, 0.0); 2];
            }
            intent.eyes = if elapsed_s < 0.6 {
                Eyes::Wide
            } else {
                Eyes::Open
            };
            intent.gaze = (0.0, 0.8);
            if span.is_due(0.0) {
                moment.particles.spawn(
                    Particle::new(Glyph::Exclaim, MARK, Anchor::Head, (0.0, 4.0), NOTICE_S)
                        .popping(0.2),
                );
            }
        }
        Reaction::Celebrate => {
            if elapsed_s < 0.12 {
                intent.squash = 0.3;
                intent.arms = [arm(-0.2, 0.0, 0.0); 2];
            } else {
                intent.lift = jump(elapsed_s, 0.12, 0.5, 4.0) + jump(elapsed_s, 0.72, 0.4, 2.2);
                let wave = (elapsed_s * TAU * 3.0).sin() * 0.25;
                intent.arms = [arm(1.6 + wave, 0.3, 0.0), arm(1.6 - wave, 0.3, 0.0)];
                if elapsed_s > 1.3 {
                    intent.arms = [Arm::REST; 2];
                }
            }
            intent.eyes = if elapsed_s < 1.6 {
                Eyes::Happy
            } else {
                Eyes::Open
            };
            intent.blush = 1.0;
            if span.is_due(0.35) {
                burst_sparkles(moment);
            }
            for (offset_s, side) in [(0.8, Side::Left), (0.95, Side::Right)] {
                if span.is_due(offset_s) {
                    let (head_x, head_y) = head_of(moment.pose);
                    moment.particles.spawn(
                        Particle::new(
                            Glyph::Heart,
                            HEART,
                            Anchor::World,
                            (head_x + side.sign() * 8.0, head_y - 1.0),
                            1.0,
                        )
                        .moving((side.sign() * 0.6, 3.0))
                        .swaying(0.3),
                    );
                }
            }
        }
        Reaction::Oops => direct_oops(&mut intent, span, moment),
        Reaction::Shrug => {
            let shrug = smooth_window(elapsed_s, 0.0, 0.2, 0.9, 1.25);
            intent.arms = [arm(0.6 * shrug, 1.0 * shrug, 0.0); 2];
            intent.squash = -0.08 * shrug;
            intent.eye_openness = 1.0 - 0.45 * shrug;
            intent.gaze = (0.0, 0.2);
            for (index, offset_s) in [0.3, 0.45, 0.6].into_iter().enumerate() {
                if span.is_due(offset_s) {
                    let side = side_toward_middle(moment.pose.x, moment.stage_width).sign();
                    moment.particles.spawn(Particle::new(
                        Glyph::Dot,
                        DREAM,
                        Anchor::Head,
                        (side * (7.0 + f32_from_index(index) * 1.5), 1.0),
                        SHRUG_S - offset_s,
                    ));
                }
            }
        }
    }
    Direction::bare(intent)
}

fn direct_oops(intent: &mut Intent, span: ActSpan, moment: &mut Moment) {
    let elapsed_s = span.elapsed_s;
    let away = side_toward_middle(moment.pose.x, moment.stage_width)
        .opposite()
        .sign();
    if elapsed_s < 0.6 {
        intent.squash = if elapsed_s < 0.12 { 0.35 } else { 0.05 };
        intent.lean = away * 1.6;
        intent.lift = jump(elapsed_s, 0.0, 0.3, 1.0);
        intent.arms = [arm(0.9, 0.4, 0.0); 2];
        intent.eyes = if elapsed_s < 0.2 {
            Eyes::Wide
        } else {
            Eyes::Dizzy
        };
        let decay = 1.0 - (elapsed_s / 0.6);
        intent.shake = (elapsed_s * TAU * 14.0).sin() * 0.6 * decay;
    } else if elapsed_s < 1.7 {
        intent.arms = [arm(-0.5, 0.0, 0.0); 2];
        intent.squash = 0.1;
        intent.eye_openness = 0.55;
        intent.gaze = (0.0, -0.6);
    }
    for offset_s in [0.15, 0.5] {
        if span.is_due(offset_s) {
            let side = side_toward_middle(moment.pose.x, moment.stage_width).sign();
            moment.particles.spawn(
                Particle::new(
                    Glyph::Sweat,
                    SWEAT,
                    Anchor::World,
                    sweat_origin(moment.pose, side),
                    0.8,
                )
                .moving((side * 2.5, 3.0))
                .falling(18.0),
            );
        }
    }
}

fn direct_idle(idle: &mut Idle, moment: &mut Moment) -> Direction {
    let now = moment.now;
    let idle_s = now.since(idle.since);
    if idle_s > SLEEP_AFTER_S {
        return direct_sleep(idle, idle_s - SLEEP_AFTER_S, moment);
    }
    let x = moment.pose.x;
    let is_walking = (x - idle.destination_x).abs() > 0.5;
    if idle.fidget.is_none() && now >= idle.next_wander {
        idle.destination_x = pick_destination(x, moment);
        idle.next_wander = now.after(moment.random.range(5.0, 10.0));
    }
    if now >= idle.next_glance {
        idle.gaze = (
            moment.random.range(-1.0, 1.0),
            moment.random.range(-0.3, 0.5),
        );
        idle.next_glance = now.after(moment.random.range(1.2, 3.5));
    }
    if idle.fidget.is_none() && !is_walking && idle_s > 3.0 && now >= idle.next_fidget {
        idle.fidget = Some((pick_fidget(moment), now));
        idle.destination_x = x;
        idle.next_fidget = now.after(moment.random.range(7.0, 13.0));
    }
    let mut intent = Intent::standing(idle.destination_x);
    intent.gaze = if is_walking {
        ((idle.destination_x - x).signum() * 0.9, 0.0)
    } else {
        idle.gaze
    };
    if let Some((fidget, started)) = idle.fidget {
        let elapsed_s = now.since(started);
        if elapsed_s > fidget.duration_s() {
            idle.fidget = None;
        } else {
            apply_fidget(
                &mut intent,
                fidget,
                elapsed_s,
                &mut idle.next_hum_note,
                moment,
            );
        }
    }
    Direction::bare(intent)
}

fn apply_fidget(
    intent: &mut Intent,
    fidget: Fidget,
    elapsed_s: f32,
    next_note: &mut StageInstant,
    moment: &mut Moment,
) {
    match fidget {
        Fidget::Stretch => {
            let reach = smooth_window(elapsed_s, 0.0, 0.5, 1.1, 1.5);
            intent.arms = [arm(1.5 * reach, 0.0, 0.0); 2];
            intent.squash = if elapsed_s < 1.15 {
                -0.22 * reach
            } else {
                0.12 * (1.0 - (elapsed_s - 1.15) / 0.5).max(0.0)
            };
            if (0.35..1.15).contains(&elapsed_s) {
                intent.eyes = Eyes::Closed;
            }
        }
        Fidget::Hop => {
            if elapsed_s < 0.1 {
                intent.squash = 0.22;
            }
            intent.lift = jump(elapsed_s, 0.1, 0.38, 2.2);
        }
        Fidget::Wave(side) => {
            let wave = smooth_window(elapsed_s, 0.0, 0.2, 1.2, 1.45);
            let wiggle = (elapsed_s * TAU * 4.0).sin() * 0.6;
            let waving = arm(1.3 * wave, (0.3 + wiggle) * wave, 0.0);
            *intent.arm_mut(side) = waving;
            intent.eyes = Eyes::Happy;
            intent.gaze = (0.0, 0.0);
        }
        Fidget::LookAround => {
            let sweep = (elapsed_s / 2.0 * TAU).sin();
            intent.gaze = (sweep, 0.2);
            intent.lean = sweep * 0.5;
        }
        Fidget::Hum => {
            intent.lean = (elapsed_s * TAU).sin() * 0.6;
            intent.eyes = Eyes::Happy;
            if moment.now >= *next_note {
                *next_note = moment.now.after(0.55);
                let side = side_toward_middle(moment.pose.x, moment.stage_width).sign();
                let drift = moment.random.range(0.4, 1.2);
                moment.particles.spawn(
                    Particle::new(Glyph::Note, NOTE, Anchor::Head, (side * 6.0, 0.5), 1.4)
                        .moving((side * drift, 2.2))
                        .swaying(0.4),
                );
            }
        }
    }
}

fn direct_sleep(idle: &mut Idle, asleep_s: f32, moment: &mut Moment) -> Direction {
    let mut intent = Intent::standing(idle.destination_x);
    intent.tuck = 1.0;
    intent.squash = 0.06 + 0.05 * moment.now.angle(4.0).sin();
    intent.arms = [arm(-0.3, 0.0, 0.0); 2];
    intent.gaze = (0.0, -0.3);
    if asleep_s < 1.5 {
        intent.eye_openness = 1.0 - asleep_s / 1.5 * 0.6;
    } else {
        intent.eyes = Eyes::Closed;
        if moment.now >= idle.next_zee {
            idle.next_zee = moment.now.after(1.7);
            let side = side_toward_middle(moment.pose.x, moment.stage_width).sign();
            let glyph = if moment.random.chance(0.5) {
                Glyph::SmallZ
            } else {
                Glyph::BigZ
            };
            moment.particles.spawn(
                Particle::new(glyph, DREAM, Anchor::Head, (side * 6.0, 0.5), 2.6)
                    .moving((side * 1.0, 1.5))
                    .swaying(0.5),
            );
        }
    }
    Direction::bare(intent)
}

fn direct_think(
    side: Side,
    destination_x: &mut f32,
    next_pace: &mut StageInstant,
    moment: &mut Moment,
) -> Direction {
    let now = moment.now;
    if now >= *next_pace {
        *next_pace = now.after(moment.random.range(3.0, 5.0));
        let pace = moment.random.sign() * moment.random.range(3.0, 8.0);
        *destination_x = clamp_to_stage(moment.pose.x + pace, moment.stage_width, 0.0, side);
    }
    let mut intent = Intent::standing(*destination_x);
    intent.walk_speed = 4.0;
    let is_pacing = (moment.pose.x - *destination_x).abs() > 0.5;
    intent.gaze = if is_pacing {
        ((*destination_x - moment.pose.x).signum() * 0.6, 0.3)
    } else {
        (side.sign() * 0.6, 0.7)
    };
    let scratch = now.angle(1.0 / 3.0).sin() * 0.12;
    *intent.arm_mut(side) = arm(1.3 + scratch, 0.0, 0.0);
    intent.lean = now.angle(3.0).sin() * 0.3;
    Direction {
        intent,
        prop: None,
        head_mark: Some(thinking_dots(now)),
    }
}

/// The '...' over Clawd's head while he thinks: its dots fill from the left, then empty.
fn thinking_dots(now: StageInstant) -> Particle {
    let cycle_s = THINKING_DOTS_STEP_S * (f32::from(ELLIPSIS_STEP_LAST) + 1.0);
    let into_cycle_s = now.phase_s(cycle_s);
    let step = (0..=ELLIPSIS_STEP_LAST)
        .rev()
        .find(|step| into_cycle_s >= f32::from(*step) * THINKING_DOTS_STEP_S)
        .unwrap_or(0);
    Particle::new(
        Glyph::Ellipsis { step },
        DREAM,
        Anchor::Head,
        (0.0, 1.5),
        HEAD_MARK_LIFE_S,
    )
    .popping(0.0)
}

/// While agents work for him, a note rises from his head on the side away from his computer.
fn hum(moment: &mut Moment) {
    let away = side_toward_middle(moment.pose.x, moment.stage_width)
        .opposite()
        .sign();
    moment.particles.spawn(
        Particle::new(Glyph::Note, NOTE, Anchor::Head, (away * 3.0, 1.0), 1.2)
            .moving((away * 0.4, 2.0))
            .swaying(0.4),
    );
}

fn direct_write(home_x: f32, next_word: &mut StageInstant, moment: &mut Moment) -> Direction {
    let now = moment.now;
    let mut intent = Intent::standing(home_x);
    let typing = |phase: f32| arm(0.15 * (now.angle(0.2) + phase).sin().max(0.0), 0.0, 0.0);
    intent.arms = [typing(0.0), typing(std::f32::consts::PI)];
    let saccade = now.angle(TAU / 0.9).sin() * 0.4;
    intent.gaze = (saccade, -0.7);
    if now >= *next_word {
        *next_word = now.after(moment.random.range(0.25, 0.5));
        let glyph = if moment.random.chance(0.7) {
            Glyph::Dash
        } else {
            Glyph::Dot
        };
        let drift = moment.random.range(-1.5, 1.5);
        moment.particles.spawn(
            Particle::new(
                glyph,
                WORD.faded(0.85),
                Anchor::World,
                (moment.pose.x + drift, 6.5),
                1.2,
            )
            .moving((drift * 0.6, 3.2)),
        );
    }
    Direction {
        intent,
        prop: Some(Prop::Laptop),
        head_mark: None,
    }
}

fn direct_terminal(
    side: Side,
    home_x: f32,
    typed_lines: &mut f32,
    pause_until: &mut StageInstant,
    line_seed: u32,
    moment: &mut Moment,
) -> Direction {
    let now = moment.now;
    let is_typing = now >= *pause_until;
    if is_typing {
        let line_before = typed_lines.floor();
        *typed_lines += 1.4 * moment.delta_s();
        if typed_lines.floor() > line_before {
            *pause_until = now.after(moment.random.range(0.25, 0.7));
        }
    }
    let mut intent = Intent::standing(home_x);
    let typing = |phase: f32| {
        let tap = if is_typing {
            (now.angle(1.0 / 6.0) + phase).sin().max(0.0) * 0.18
        } else {
            0.0
        };
        arm(-0.05 + tap, 0.0, 1.0)
    };
    intent.arms = [typing(0.0), typing(std::f32::consts::PI)];
    intent.gaze = if is_typing {
        (side.sign() * 0.9, 0.1)
    } else {
        (side.sign() * 0.3, -0.5)
    };
    let is_cursor_shown = is_typing || now.phase_s(0.5) < 0.25;
    Direction {
        intent,
        prop: Some(Prop::Terminal {
            side,
            anchor_x: home_x,
            typed_lines: typed_lines.min(f32::from(u16::MAX)),
            is_cursor_shown,
            line_seed,
        }),
        head_mark: None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum LaptopStep {
    Opening(f32),
    Swinging(f32),
    Setting,
    Turning(f32),
    AtKeys,
}

/// Makes a step from its progress through it.
type LaptopStepAt = fn(f32) -> LaptopStep;

impl LaptopStep {
    /// Where the setup stands `elapsed_s` after the laptop came out; each step carries its
    /// progress.
    fn at(elapsed_s: f32) -> Self {
        let steps: [(f32, LaptopStepAt); 4] = [
            (LAPTOP_OPEN_S, Self::Opening),
            (LAPTOP_SWING_S, Self::Swinging),
            (LAPTOP_SET_S, |_| Self::Setting),
            (LAPTOP_TURN_S, Self::Turning),
        ];
        let mut into_s = elapsed_s.max(0.0);
        for (duration_s, step) in steps {
            if into_s < duration_s {
                return step(into_s / duration_s);
            }
            into_s -= duration_s;
        }
        Self::AtKeys
    }
}

struct LaptopScene {
    side: Side,
    home_x: f32,
    keystrokes: Keystrokes,
}

impl LaptopScene {
    fn new(side: Side, home_x: f32, now: StageInstant) -> Self {
        Self {
            side,
            home_x,
            keystrokes: Keystrokes::new(now),
        }
    }

    /// The outer leg away from the laptop, which taps along as he types.
    fn far_leg_index(&self) -> usize {
        match self.side {
            Side::Right => 0,
            Side::Left => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stroke {
    Key,
    Space,
    Enter,
}

/// His typing rhythm: keys come in words and words in lines, and each line ends with a press of
/// enter and a look at the screen.
struct Keystrokes {
    last: Stroke,
    /// How far his arm stretches for the key it presses.
    reach: f32,
    pressed: Option<StageInstant>,
    next_press: StageInstant,
    keys_left_in_word: u32,
    words_left_in_line: u32,
    reading_until: StageInstant,
    is_pleased: bool,
}

impl Keystrokes {
    fn new(now: StageInstant) -> Self {
        Self {
            last: Stroke::Space,
            reach: 1.5,
            pressed: None,
            next_press: now,
            keys_left_in_word: 4,
            words_left_in_line: 3,
            reading_until: now,
            is_pleased: false,
        }
    }

    /// Presses the key that falls due by `now`, if any.
    fn press_due(&mut self, now: StageInstant, random: &mut Random) -> Option<Stroke> {
        if now < self.next_press {
            return None;
        }
        let stroke = if self.keys_left_in_word > 0 {
            self.keys_left_in_word -= 1;
            self.next_press = now.after(random.range(0.09, 0.15));
            self.reach = random.range(0.8, 2.4);
            Stroke::Key
        } else if self.words_left_in_line > 0 {
            self.words_left_in_line -= 1;
            self.keys_left_in_word = random.count_between(2, 6);
            self.next_press = now.after(random.range(0.18, 0.32));
            self.reach = 0.8;
            Stroke::Space
        } else {
            self.reach = 2.8;
            self.words_left_in_line = random.count_between(1, 4);
            self.keys_left_in_word = random.count_between(2, 6);
            self.is_pleased = random.chance(0.2);
            let reading_s = if self.is_pleased {
                random.range(1.3, 2.0)
            } else {
                random.range(0.4, 0.9)
            };
            self.reading_until = now.after(reading_s);
            self.next_press = self.reading_until;
            Stroke::Enter
        };
        self.last = stroke;
        self.pressed = Some(now);
        Some(stroke)
    }

    fn is_pressed_within(&self, now: StageInstant, window_s: f32) -> bool {
        self.pressed
            .is_some_and(|pressed| now.since(pressed) < window_s)
    }

    /// Holds the next key back while he stops typing, so he picks up shortly after he resumes.
    fn hold(&mut self, now: StageInstant) {
        self.next_press = now.after(KEYS_RESUME_S);
        self.reading_until = now;
    }
}

/// Radio Clawd's typing: he opens a laptop, swings it to the floor beside him and turns to it,
/// then types for as long as the session works and ponders at it while the session thinks.
fn direct_laptop(
    laptop: &mut LaptopScene,
    elapsed_s: f32,
    is_typing: bool,
    moment: &mut Moment,
) -> Direction {
    let toward = laptop.side.sign();
    let mut intent = Intent::standing(laptop.home_x);
    let step = LaptopStep::at(elapsed_s);
    let is_pondering = step == LaptopStep::AtKeys && !is_typing;
    let hold = match step {
        LaptopStep::Opening(progress) => {
            *intent.arm_mut(laptop.side) = arm(1.2, 0.2, 0.0);
            let lid = if progress < 0.5 { 0.4 } else { 1.0 };
            Some(LaptopHold::InHand { lid })
        }
        LaptopStep::Swinging(progress) => {
            *intent.arm_mut(laptop.side) = arm(1.2 - 1.7 * progress, 0.3, 0.0);
            Some(LaptopHold::Landing { progress })
        }
        LaptopStep::Setting => {
            *intent.arm_mut(laptop.side) = arm(-0.5, 0.3, 0.0);
            intent.gaze = (toward * 0.2, -0.2);
            Some(LaptopHold::OnFloor { is_key_down: false })
        }
        LaptopStep::Turning(progress) => {
            intent.arms = [arm(1.6 * (progress * std::f32::consts::PI).sin(), 0.0, 0.0); 2];
            intent.gaze = (toward, -0.2);
            Some(LaptopHold::OnFloor { is_key_down: false })
        }
        LaptopStep::AtKeys if is_typing => Some(type_at_laptop(laptop, &mut intent, moment)),
        LaptopStep::AtKeys => Some(ponder_at_laptop(laptop, &mut intent, moment.now)),
    };
    Direction {
        intent,
        prop: hold.map(|hold| Prop::SideLaptop {
            side: laptop.side,
            anchor_x: laptop.home_x,
            hold,
        }),
        head_mark: is_pondering.then(|| thinking_dots(moment.now)),
    }
}

fn type_at_laptop(
    laptop: &mut LaptopScene,
    intent: &mut Intent,
    moment: &mut Moment,
) -> LaptopHold {
    let now = moment.now;
    let toward = laptop.side.sign();
    match laptop.keystrokes.press_due(now, moment.random) {
        Some(Stroke::Enter) => {
            let dash_count = moment.random.count_between(1, 3);
            spawn_code(laptop, moment, Glyph::Dash, dash_count);
        }
        Some(Stroke::Space) if moment.random.chance(0.6) => {
            spawn_code(laptop, moment, Glyph::Dot, 1);
        }
        Some(_) | None => {}
    }
    let keystrokes = &laptop.keystrokes;
    let is_key_down = keystrokes.is_pressed_within(now, KEY_DOWN_S);
    let is_reading = now < keystrokes.reading_until;
    let press_depth = if keystrokes.last == Stroke::Enter {
        0.55
    } else {
        0.4
    };
    // Turned away, the arm foreshortens: it reaches further to meet the keys.
    *intent.arm_mut(laptop.side) = if is_key_down {
        arm(-0.15 - press_depth, keystrokes.reach, 0.0)
    } else if is_reading {
        arm(0.2, 1.0, 0.0)
    } else {
        arm(-0.15, keystrokes.reach, 0.0)
    };
    *intent.arm_mut(laptop.side.opposite()) = arm(0.0, 0.0, 0.3);
    if is_reading {
        intent.gaze = (toward * 0.75, 0.3);
        intent.lean = toward * 0.1;
        intent.tuck = 0.4;
        if keystrokes.is_pleased && keystrokes.is_pressed_within(now, 0.7) {
            intent.eyes = Eyes::Happy;
            intent.squash = -0.06;
        }
    } else {
        let saccade = now.angle(1.0 / 0.7).sin() * 0.06;
        intent.gaze = (toward * (0.94 + saccade), -0.35);
        intent.lean = toward * 0.55;
        intent.tuck = 0.7;
        intent.squash = 0.05 + if is_key_down { 0.03 } else { 0.0 };
    }
    if keystrokes.last == Stroke::Space && keystrokes.is_pressed_within(now, 0.12) {
        intent.leg_taps[laptop.far_leg_index()] = 0.7;
        intent.squash = -0.05;
    }
    LaptopHold::OnFloor { is_key_down }
}

fn ponder_at_laptop(
    laptop: &mut LaptopScene,
    intent: &mut Intent,
    now: StageInstant,
) -> LaptopHold {
    let toward = laptop.side.sign();
    laptop.keystrokes.hold(now);
    *intent.arm_mut(laptop.side) = arm(-0.3, 1.2, 0.0);
    *intent.arm_mut(laptop.side.opposite()) = arm(0.0, 0.0, 0.3);
    intent.tuck = 0.5;
    intent.gaze = (toward * 0.8, 0.25 + now.angle(TAU / 1.3).sin() * 0.1);
    intent.lean = toward * (0.15 + now.angle(3.0).sin() * 0.15);
    LaptopHold::OnFloor { is_key_down: false }
}

/// Typed code floats up off the laptop's screen: a word as a dot, a finished line as dashes.
fn spawn_code(laptop: &LaptopScene, moment: &mut Moment, glyph: Glyph, glyph_count: u32) {
    let toward = laptop.side.sign();
    let start_x = laptop.home_x + toward * (SIDE_LAPTOP_HINGE_OFFSET + 1.0);
    let glyph_count = usize::try_from(glyph_count).unwrap_or(1);
    for (index, ink) in CODE_INKS.into_iter().enumerate().take(glyph_count) {
        moment.particles.spawn(
            Particle::new(
                glyph,
                ink,
                Anchor::World,
                (start_x - toward * f32_from_index(index) * 1.25, 5.5),
                1.1,
            )
            .moving((-toward * 0.4, 2.8))
            .popping(0.15),
        );
    }
}

struct BookScene {
    home_x: f32,
    is_grimoire: bool,
    line_seed: u32,
    next_turn: StageInstant,
    turn_started: Option<StageInstant>,
    next_rune: StageInstant,
}

fn direct_book(book: &mut BookScene, elapsed_s: f32, moment: &mut Moment) -> Direction {
    let now = moment.now;
    if book.turn_started.is_none() && now >= book.next_turn {
        book.turn_started = Some(now);
        book.next_turn = now.after(moment.random.range(2.2, 3.4));
    }
    let page_turn = book.turn_started.and_then(|started| {
        let progress = now.since(started) / PAGE_TURN_S;
        if progress >= 1.0 {
            book.line_seed = book.line_seed.wrapping_add(4);
            None
        } else {
            Some(progress)
        }
    });
    if page_turn.is_none() {
        book.turn_started = None;
    }
    let mut intent = Intent::standing(book.home_x);
    intent.arms = [arm(-0.15, 0.0, 1.0); 2];
    let line_s = 1.2;
    let scan = (elapsed_s % line_s) / line_s;
    intent.gaze = (-0.8 + 1.6 * scan, -0.5);
    if page_turn.is_some() {
        intent.squash = -0.06;
    }
    if book.is_grimoire {
        intent.lift = 0.6 + 0.4 * now.angle(2.0).sin();
        intent.stride = 0.0;
        if now >= book.next_rune {
            book.next_rune = now.after(0.3);
            let drift = moment.random.range(-4.0, 4.0);
            let glyph = if moment.random.chance(0.5) {
                Glyph::Twinkle
            } else {
                Glyph::Rune
            };
            let color = if moment.random.chance(0.6) {
                RUNE
            } else {
                SPARKLE
            };
            let (head_x, _) = head_of(moment.pose);
            moment.particles.spawn(
                Particle::new(glyph, color, Anchor::World, (head_x + drift, 5.0), 1.3)
                    .moving((drift * 0.2, 3.0))
                    .swaying(0.3),
            );
        }
    }
    Direction {
        intent,
        prop: Some(Prop::Book {
            is_grimoire: book.is_grimoire,
            page_turn,
            line_seed: book.line_seed,
        }),
        head_mark: None,
    }
}

fn direct_hammer(
    side: Side,
    home_x: f32,
    nail_height: &mut f32,
    strike_count: &mut u32,
    nail_shown: &mut StageInstant,
    elapsed_s: f32,
    moment: &mut Moment,
) -> Direction {
    let now = moment.now;
    let cycle = (elapsed_s % HAMMER_CYCLE_S) / HAMMER_CYCLE_S;
    let first_strike_s = HAMMER_STRIKE * HAMMER_CYCLE_S;
    let strikes_due = cycle_index(elapsed_s - first_strike_s, HAMMER_CYCLE_S)
        + u32::from(elapsed_s >= first_strike_s);
    let swing = match cycle {
        cycle if cycle < HAMMER_RAISE_END => 1.0 - ease_out_cubic(cycle / HAMMER_RAISE_END),
        cycle if cycle < HAMMER_SWING_START => 0.0,
        cycle if cycle < HAMMER_STRIKE => {
            ease_in_cubic((cycle - HAMMER_SWING_START) / (HAMMER_STRIKE - HAMMER_SWING_START))
        }
        _ => 1.0,
    };
    if strikes_due > *strike_count {
        *strike_count = strikes_due;
        *nail_height = (*nail_height - NAIL_SINK_PER_STRIKE).max(0.0);
        burst_sparks(side, home_x, *nail_height, moment);
        if *nail_height <= 0.05 {
            *nail_height = NAIL_HEIGHT_MAX;
            *nail_shown = now.after(0.35);
        }
    }
    let nail_pop = ease_out_back((now.since(*nail_shown) / 0.25).clamp(0.0, 1.0));
    let mut intent = Intent::standing(home_x);
    let hammer_arm = arm(1.1 * (1.0 - swing) - 0.1 * swing, 0.4, 0.0);
    *intent.arm_mut(side) = hammer_arm;
    *intent.arm_mut(side.opposite()) = arm(0.2, 0.0, 0.0);
    let since_strike = cycle - HAMMER_STRIKE;
    if (0.0..0.12).contains(&since_strike) {
        intent.squash = 0.22;
        intent.lean = side.sign() * 0.6;
        intent.eye_openness = 0.4;
    } else if (HAMMER_RAISE_END..HAMMER_SWING_START).contains(&cycle) {
        intent.squash = -0.1;
        intent.lean = -side.sign() * 0.6;
    }
    intent.gaze = (side.sign() * 0.8, -0.5);
    Direction {
        intent,
        prop: Some(Prop::Hammer {
            side,
            anchor_x: home_x,
            swing,
            nail_height: *nail_height * nail_pop,
        }),
        head_mark: None,
    }
}

fn direct_surf(
    wave_phase: &mut f32,
    next_spray: &mut StageInstant,
    elapsed_s: f32,
    moment: &mut Moment,
) -> Direction {
    let now = moment.now;
    *wave_phase += 1.6 * moment.delta_s();
    let lane = moment.stage_width * (0.5 + 0.22 * (elapsed_s * TAU / 9.0).sin());
    let x = moment.pose.x;
    let surface = wave_height(x, *wave_phase);
    let slope = (wave_height(x + 1.0, *wave_phase) - wave_height(x - 1.0, *wave_phase)) / 2.0;
    let mut intent = Intent::standing(clamp_to_stage(lane, moment.stage_width, 0.0, Side::Right));
    intent.walk_speed = 5.0;
    intent.stride = 0.0;
    intent.lift = surface + 1.0;
    intent.lean = slope * 2.0;
    intent.squash = 0.08;
    let balance = now.angle(TAU / 3.0).sin() * 0.25;
    intent.arms = [arm(0.3 + balance, 1.0, 0.0), arm(0.3 - balance, 1.0, 0.0)];
    let heading = (intent.x - x).signum();
    intent.gaze = (heading * 0.7, 0.1);
    if now >= *next_spray {
        *next_spray = now.after(0.12);
        let tail = -heading;
        let spray = moment.random.range(3.0, 6.0);
        moment.particles.spawn(
            Particle::new(
                Glyph::Dot,
                FOAM,
                Anchor::World,
                (x + tail * 7.5, surface + 0.8),
                0.5,
            )
            .moving((tail * spray, moment.random.range(2.0, 5.0)))
            .falling(20.0)
            .popping(0.0),
        );
    }
    Direction {
        intent,
        prop: Some(Prop::Surf {
            wave_phase: *wave_phase,
        }),
        head_mark: None,
    }
}

fn direct_ask(home_x: f32, elapsed_s: f32, moment: &Moment) -> Direction {
    let now = moment.now;
    let mut intent = Intent::standing(home_x);
    let sway = now.angle(2.4).sin();
    intent.arms = [
        arm(0.35 + sway * 0.1, 0.7, 0.0),
        arm(0.35 - sway * 0.1, 0.7, 0.0),
    ];
    intent.lean = sway * 0.7;
    intent.leg_taps[3] = now.angle(1.0 / 2.5).sin().max(0.0) * 0.8;
    intent.gaze = if now.phase_s(4.0) < 3.0 {
        (0.0, -0.2)
    } else {
        (0.0, 0.7)
    };
    let mut question = Particle::new(
        Glyph::Question,
        MARK,
        Anchor::Head,
        (0.0, 4.0 + now.angle(1.2).sin() * 0.6),
        HEAD_MARK_LIFE_S,
    )
    .popping(0.3);
    question.age_s = elapsed_s;
    Direction {
        intent,
        prop: None,
        head_mark: Some(question),
    }
}

/// Clawd stays put and keeps glancing up at the hourglass over his head, pointing at it and
/// tapping a foot, as the sand runs down.
fn direct_cache_warning(home_x: f32, warning_s: f32, moment: &Moment) -> Direction {
    let now = moment.now;
    let mut intent = Intent::standing(home_x);
    let point = smooth_window(now.phase_s(4.0), 0.4, 0.8, 2.4, 2.8);
    intent.arms = [
        arm(0.15, 0.6, 0.0),
        arm(0.15 + point * 1.45, 0.6 - point * 0.4, 0.0),
    ];
    intent.leg_taps[0] = now.angle(1.0 / 3.0).sin().max(0.0) * 0.9;
    intent.lean = -point * 0.3;
    intent.gaze = (0.2 * point, 0.3 + 0.5 * point);
    Direction {
        intent,
        prop: None,
        head_mark: Some(hourglass(warning_s, 5.0)),
    }
}

/// Pops in when the warning starts and again each time it turns over.
fn hourglass(warning_s: f32, height: f32) -> Particle {
    let cycle_s = warning_s.rem_euclid(HOURGLASS_CYCLE_S);
    let step_s = HOURGLASS_CYCLE_S / (f32::from(HOURGLASS_STEP_LAST) + 1.0);
    let sand_step = (0..=HOURGLASS_STEP_LAST)
        .rev()
        .find(|step| cycle_s >= f32::from(*step) * step_s)
        .unwrap_or(0);
    let mut mark = Particle::new(
        Glyph::Hourglass { sand_step },
        COOLING,
        Anchor::Head,
        (0.0, height),
        HEAD_MARK_LIFE_S,
    )
    .popping(0.3);
    mark.age_s = cycle_s;
    mark
}

fn burst_sparkles(moment: &mut Moment) {
    let (head_x, head_y) = head_of(moment.pose);
    for index in 0..7_u8 {
        let angle = f32::from(index) / 7.0 * TAU + 0.3;
        let speed = moment.random.range(6.0, 10.0);
        let glyph = if index % 2 == 0 {
            Glyph::Sparkle
        } else {
            Glyph::Twinkle
        };
        let color = if index % 3 == 0 { MARK } else { SPARKLE };
        moment.particles.spawn(
            Particle::new(glyph, color, Anchor::World, (head_x, head_y + 1.0), 0.95)
                .moving((angle.cos() * speed, angle.sin() * speed * 0.7 + 3.0))
                .falling(8.0),
        );
    }
}

fn burst_sparks(side: Side, home_x: f32, nail_height: f32, moment: &mut Moment) {
    let nail_x = home_x + side.sign() * NAIL_OFFSET;
    for index in 0..4_u8 {
        let spread = (f32::from(index) - 1.5) * 2.2;
        moment.particles.spawn(
            Particle::new(
                if index % 2 == 0 {
                    Glyph::Twinkle
                } else {
                    Glyph::Dot
                },
                if index % 2 == 0 { SPARKLE } else { MARK },
                Anchor::World,
                (nail_x, 1.5 + nail_height),
                0.4,
            )
            .moving((spread, moment.random.range(5.0, 8.0)))
            .falling(30.0)
            .popping(0.0),
        );
    }
}

fn arm(raise: f32, reach: f32, inward: f32) -> Arm {
    Arm {
        raise,
        reach,
        inward,
    }
}

fn head_of(pose: &Pose) -> (f32, f32) {
    crate::pose::Body::from_pose(pose).head()
}

fn sweat_origin(pose: &Pose, side: f32) -> (f32, f32) {
    let (head_x, head_y) = head_of(pose);
    (head_x + side * 5.5, head_y - 0.5)
}

/// A parabolic hop from `start_s` lasting `duration_s`, `peak` high at its middle.
fn jump(elapsed_s: f32, start_s: f32, duration_s: f32, peak: f32) -> f32 {
    let progress = (elapsed_s - start_s) / duration_s;
    if (0.0..=1.0).contains(&progress) {
        4.0 * peak * progress * (1.0 - progress)
    } else {
        0.0
    }
}

/// Rises from 0 to 1 between the first two times and falls back between the last two.
fn smooth_window(
    elapsed_s: f32,
    rise_start_s: f32,
    rise_end_s: f32,
    fall_start_s: f32,
    fall_end_s: f32,
) -> f32 {
    let rise = smoothstep((elapsed_s - rise_start_s) / (rise_end_s - rise_start_s));
    let fall = 1.0 - smoothstep((elapsed_s - fall_start_s) / (fall_end_s - fall_start_s));
    rise.min(fall)
}

fn smoothstep(progress: f32) -> f32 {
    let clamped = progress.clamp(0.0, 1.0);
    clamped * clamped * (3.0 - 2.0 * clamped)
}

fn ease_out_cubic(progress: f32) -> f32 {
    1.0 - (1.0 - progress.clamp(0.0, 1.0)).powi(3)
}

fn ease_in_cubic(progress: f32) -> f32 {
    progress.clamp(0.0, 1.0).powi(3)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a session's cycles stay far below u32::MAX, and negative times count as cycle 0"
)]
fn cycle_index(elapsed_s: f32, cycle_s: f32) -> u32 {
    (elapsed_s / cycle_s).floor().max(0.0) as u32
}

fn f32_from_index(index: usize) -> f32 {
    f32::from(u8::try_from(index).unwrap_or(u8::MAX))
}

fn side_toward_middle(x: f32, stage_width: f32) -> Side {
    if x <= stage_width / 2.0 {
        Side::Right
    } else {
        Side::Left
    }
}

/// Keeps Clawd on stage, with `reach` clear on `side` for a prop beside him.
fn clamp_to_stage(x: f32, stage_width: f32, reach: f32, side: Side) -> f32 {
    let (low, high) = match side {
        Side::Right => (
            STAGE_INSET,
            stage_width - STAGE_MARGIN - reach.max(HALF_SPAN),
        ),
        Side::Left => (
            STAGE_MARGIN + reach.max(HALF_SPAN),
            stage_width - STAGE_INSET,
        ),
    };
    if low > high {
        stage_width / 2.0
    } else {
        x.clamp(low, high)
    }
}

fn pick_destination(x: f32, moment: &mut Moment) -> f32 {
    let distance = moment.random.range(6.0, 22.0);
    let toward = if moment.random.chance(0.5) { 1.0 } else { -1.0 };
    let candidate = clamp_to_stage(x + toward * distance, moment.stage_width, 0.0, Side::Right);
    if (candidate - x).abs() < 4.0 {
        clamp_to_stage(x - toward * distance, moment.stage_width, 0.0, Side::Right)
    } else {
        candidate
    }
}

fn pick_fidget(moment: &mut Moment) -> Fidget {
    let roll = moment.random.unit();
    match roll {
        roll if roll < 0.22 => Fidget::Stretch,
        roll if roll < 0.42 => Fidget::Hop,
        roll if roll < 0.6 => Fidget::Wave(side_toward_middle(moment.pose.x, moment.stage_width)),
        roll if roll < 0.8 => Fidget::LookAround,
        _ => Fidget::Hum,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::EndedTurn;

    fn quiet() -> CrowdReport {
        CrowdReport::IDLE
    }

    #[test]
    fn radio_clawd_types_on_a_floor_laptop_while_classic_clawd_keeps_the_terminal() {
        let typing = CrowdReport {
            activity: Activity::Working {
                work: WorkKind::Typing,
            },
            ..quiet()
        };
        let pose = crate::rig::Rig::new(36.0).pose().to_owned();
        for look in [Look::Classic, Look::Radio] {
            let mut director = Director::new(1, 72.0, look);
            let mut particles = Particles::default();
            let props: Vec<_> = (0..90)
                .map(|_| {
                    director
                        .direct(
                            &typing,
                            CacheAlert::Quiet,
                            &pose,
                            1.0 / 30.0,
                            &mut particles,
                        )
                        .prop
                })
                .collect();

            let is_on_floor = |prop: &Option<Prop>| {
                matches!(
                    prop,
                    Some(Prop::SideLaptop {
                        hold: LaptopHold::OnFloor { .. },
                        ..
                    })
                )
            };
            let is_terminal = |prop: &Option<Prop>| matches!(prop, Some(Prop::Terminal { .. }));
            match look {
                Look::Classic => assert!(props.iter().all(is_terminal)),
                Look::Radio => assert!(props.iter().any(is_on_floor)),
            }
        }
    }

    fn laptop_holds(
        director: &mut Director,
        report: &CrowdReport,
        frame_count: usize,
        particles: &mut Particles,
    ) -> Vec<Option<LaptopHold>> {
        let pose = crate::rig::Rig::new(36.0).pose().to_owned();
        (0..frame_count)
            .map(|_| {
                match director
                    .direct(report, CacheAlert::Quiet, &pose, 1.0 / 30.0, particles)
                    .prop
                {
                    Some(Prop::SideLaptop { hold, .. }) => Some(hold),
                    _ => None,
                }
            })
            .collect()
    }

    fn is_on_floor(hold: Option<LaptopHold>) -> bool {
        matches!(hold, Some(LaptopHold::OnFloor { .. }))
    }

    fn is_key_down(hold: Option<LaptopHold>) -> bool {
        matches!(hold, Some(LaptopHold::OnFloor { is_key_down: true }))
    }

    fn typing_report() -> CrowdReport {
        CrowdReport {
            activity: TYPING,
            ..CrowdReport::IDLE
        }
    }

    #[test]
    fn radio_clawd_types_on_for_as_long_as_the_command_runs() {
        let mut director = Director::new(1, 72.0, Look::Radio);
        let mut particles = Particles::default();
        laptop_holds(&mut director, &typing_report(), 30, &mut particles);

        let holds = laptop_holds(&mut director, &typing_report(), 600, &mut particles);

        assert!(holds.iter().copied().all(is_on_floor));
        for window in holds.chunks(90) {
            assert!(window.iter().copied().any(is_key_down));
        }
    }

    #[test]
    fn radio_clawd_ponders_at_the_laptop_between_commands_and_types_on_without_setting_up() {
        let thinking = CrowdReport {
            activity: Activity::Thinking,
            ..quiet()
        };
        let mut director = Director::new(1, 72.0, Look::Radio);
        let mut particles = Particles::default();
        laptop_holds(&mut director, &typing_report(), 30, &mut particles);

        let pondering = laptop_holds(&mut director, &thinking, 90, &mut particles);
        let resumed = laptop_holds(&mut director, &typing_report(), 90, &mut particles);

        assert!(pondering.iter().copied().all(is_on_floor));
        assert!(!pondering.iter().copied().any(is_key_down));
        assert!(resumed.iter().copied().all(is_on_floor));
        assert!(resumed.iter().copied().any(is_key_down));
    }

    #[test]
    fn a_fresh_report_does_not_replay_the_cues_it_already_carries() {
        let mut director = Director::new(1, 72.0, Look::Classic);
        let mut particles = Particles::default();
        let pose = crate::rig::Rig::new(36.0).pose().to_owned();
        let report = CrowdReport {
            prompt_serial: 4,
            ended_turn: Some(EndedTurn {
                serial: 2,
                ending: TurnEnding::Answer,
            }),
            ..quiet()
        };

        director.direct(
            &report,
            CacheAlert::Quiet,
            &pose,
            1.0 / 30.0,
            &mut particles,
        );

        assert_eq!(director.reaction, None);
    }

    #[test]
    fn a_new_prompt_makes_clawd_jump_with_an_exclamation() {
        let mut director = Director::new(1, 72.0, Look::Classic);
        let mut particles = Particles::default();
        let pose = crate::rig::Rig::new(36.0).pose().to_owned();
        director.direct(
            &quiet(),
            CacheAlert::Quiet,
            &pose,
            1.0 / 30.0,
            &mut particles,
        );
        let prompted = CrowdReport {
            prompt_serial: 1,
            activity: Activity::Thinking,
            ..quiet()
        };

        let lifts: Vec<f32> = (0..12)
            .map(|_| {
                director
                    .direct(
                        &prompted,
                        CacheAlert::Quiet,
                        &pose,
                        1.0 / 30.0,
                        &mut particles,
                    )
                    .intent
                    .lift
            })
            .collect();

        assert!(lifts.iter().any(|lift| *lift > 2.0));
        assert!(
            particles
                .shown()
                .any(|particle| particle.glyph == Glyph::Exclaim)
        );
    }

    fn head_marks(
        director: &mut Director,
        report: &CrowdReport,
        cache_alert: CacheAlert,
    ) -> Vec<Option<Glyph>> {
        let mut particles = Particles::default();
        let pose = crate::rig::Rig::new(36.0).pose().to_owned();
        (0..120)
            .map(|_| {
                director
                    .direct(report, cache_alert, &pose, 1.0 / 30.0, &mut particles)
                    .head_mark
                    .map(|mark| mark.glyph)
            })
            .collect()
    }

    fn is_hourglass(glyph: Option<Glyph>) -> bool {
        matches!(glyph, Some(Glyph::Hourglass { .. }))
    }

    #[test]
    fn idle_clawd_holds_up_a_running_hourglass_while_a_cache_cools() {
        let mut director = Director::new(1, 72.0, Look::Classic);

        let marks = head_marks(&mut director, &quiet(), CacheAlert::Cooling);

        assert!(marks.iter().copied().all(is_hourglass));
        assert!(marks.contains(&Some(Glyph::Hourglass { sand_step: 0 })));
        assert!(marks.contains(&Some(Glyph::Hourglass {
            sand_step: HOURGLASS_STEP_LAST
        })));
        assert!(
            head_marks(&mut director, &quiet(), CacheAlert::Quiet)
                .iter()
                .all(Option::is_none)
        );
    }

    #[test]
    fn a_cooling_cache_never_lets_clawd_fall_asleep() {
        let mut director = Director::new(1, 72.0, Look::Classic);
        let mut particles = Particles::default();
        let pose = crate::rig::Rig::new(36.0).pose().to_owned();

        while director.now <= StageInstant::START.after(SLEEP_AFTER_S + 5.0) {
            let direction = director.direct(
                &quiet(),
                CacheAlert::Cooling,
                &pose,
                1.0 / 30.0,
                &mut particles,
            );
            assert_ne!(direction.intent.eyes, Eyes::Closed);
        }
    }

    #[test]
    fn working_clawd_wears_the_hourglass_over_his_act() {
        let mut director = Director::new(1, 72.0, Look::Classic);
        let hammering = CrowdReport {
            activity: Activity::Working {
                work: WorkKind::Hammering,
            },
            ..quiet()
        };

        assert!(
            head_marks(&mut director, &hammering, CacheAlert::Cooling)
                .into_iter()
                .all(is_hourglass)
        );
    }

    #[test]
    fn an_asking_session_keeps_the_question_mark_over_a_cooling_cache() {
        let mut director = Director::new(1, 72.0, Look::Classic);
        let asking = CrowdReport {
            activity: ASKING,
            ..quiet()
        };

        let marks = head_marks(&mut director, &asking, CacheAlert::Cooling);

        assert!(marks.iter().all(|mark| *mark == Some(Glyph::Question)));
    }

    #[test]
    fn clamp_to_stage_leaves_room_for_a_prop_beside_clawd() {
        let x = clamp_to_stage(60.0, 72.0, TERMINAL_REACH, Side::Right);

        assert!(x + TERMINAL_REACH <= 72.0 - STAGE_MARGIN + f32::EPSILON);
    }

    fn count_shown(particles: &Particles, glyphs: &[Glyph]) -> usize {
        particles
            .shown()
            .filter(|particle| glyphs.contains(&particle.glyph))
            .count()
    }

    /// Runs a celebration over `frames_s` and counts its hearts and sparkles.
    fn celebrate_over(director: &mut Director, frames_s: &[f32]) -> (usize, usize) {
        let mut particles = Particles::default();
        let pose = crate::rig::Rig::new(36.0).pose().to_owned();
        director.direct(
            &quiet(),
            CacheAlert::Quiet,
            &pose,
            1.0 / 60.0,
            &mut particles,
        );
        let answered = CrowdReport {
            ended_turn: Some(EndedTurn {
                serial: 1,
                ending: TurnEnding::Answer,
            }),
            ..quiet()
        };
        for delta_s in frames_s {
            director.direct(
                &answered,
                CacheAlert::Quiet,
                &pose,
                *delta_s,
                &mut particles,
            );
        }
        assert_eq!(director.reaction, None, "the celebration should be over");
        (
            count_shown(&particles, &[Glyph::Heart]),
            count_shown(&particles, &[Glyph::Sparkle, Glyph::Twinkle]),
        )
    }

    #[test]
    fn a_celebration_after_days_of_uptime_spawns_its_hearts_and_sparkles_once() {
        let mut director = Director::new(1, 72.0, Look::Classic);
        director.now = StageInstant::START.after(4.0 * 86_400.0);

        let counts = celebrate_over(&mut director, &[1.0 / 60.0; 150]);

        assert_eq!(counts, (2, 7));
    }

    #[test]
    fn a_celebration_over_uneven_frames_spawns_its_hearts_and_sparkles_once() {
        let mut director = Director::new(1, 72.0, Look::Classic);
        // The celebration starts on the first frame; the sparkles at 0.35 s and the second heart
        // at 0.95 s each come due just after a frame ends.
        let mut frames_s = vec![0.1, 0.1, 0.1, 0.1, 0.049_99];
        frames_s.extend([0.1; 7]);
        frames_s.extend([0.003, 0.08, 0.016, 0.1, 0.001, 0.1, 0.1, 0.1, 0.1, 0.1]);
        frames_s.extend([0.1; 4]);

        let counts = celebrate_over(&mut director, &frames_s);

        assert_eq!(counts, (2, 7));
    }

    #[test]
    fn a_hammer_scene_reopened_after_a_landing_waits_for_its_first_strike() {
        let mut director = Director::new(1, 72.0, Look::Classic);
        let pose = crate::rig::Rig::new(36.0).pose().to_owned();
        let hammering = CrowdReport {
            activity: Activity::Working {
                work: WorkKind::Hammering,
            },
            ..quiet()
        };
        let mut particles = Particles::default();
        for _ in 0..900 {
            director.direct(
                &hammering,
                CacheAlert::Quiet,
                &pose,
                1.0 / 30.0,
                &mut particles,
            );
        }

        director.relocate(72.0, 36.0);
        let mut particles = Particles::default();
        director.direct(
            &hammering,
            CacheAlert::Quiet,
            &pose,
            1.0 / 30.0,
            &mut particles,
        );

        assert_eq!(particles.shown().count(), 0);
    }

    #[test]
    fn one_report_of_a_new_prompt_and_an_ended_turn_reacts_to_the_later_one() {
        let pose = crate::rig::Rig::new(36.0).pose().to_owned();
        for (activity, expected) in [
            (Activity::Thinking, Reaction::Notice { was_asleep: false }),
            (Activity::Idle, Reaction::Celebrate),
        ] {
            let mut director = Director::new(1, 72.0, Look::Classic);
            let mut particles = Particles::default();
            director.direct(
                &quiet(),
                CacheAlert::Quiet,
                &pose,
                1.0 / 30.0,
                &mut particles,
            );
            let report = CrowdReport {
                activity,
                prompt_serial: 1,
                ended_turn: Some(EndedTurn {
                    serial: 1,
                    ending: TurnEnding::Answer,
                }),
            };

            director.direct(
                &report,
                CacheAlert::Quiet,
                &pose,
                1.0 / 30.0,
                &mut particles,
            );

            assert_eq!(
                director.reaction.map(|(reaction, _)| reaction),
                Some(expected)
            );
        }
    }

    #[test]
    fn answering_keeps_the_hands_beside_the_laptop() {
        let mut director = Director::new(1, 72.0, Look::Classic);
        let mut particles = Particles::default();
        let pose = crate::rig::Rig::new(36.0).pose().to_owned();
        let answering = CrowdReport {
            prompt_serial: 1,
            activity: Activity::Answering,
            ..quiet()
        };
        director.direct(
            &answering,
            CacheAlert::Quiet,
            &pose,
            1.0 / 30.0,
            &mut particles,
        );

        for _ in 0..60 {
            let intent = director
                .direct(
                    &answering,
                    CacheAlert::Quiet,
                    &pose,
                    1.0 / 30.0,
                    &mut particles,
                )
                .intent;
            assert!(intent.arms.iter().all(|arm| arm.inward < 0.5));
        }
    }

    /// Each frame's direction over `frame_count` frames of `report`, and the particles left.
    fn perform(
        look: Look,
        report: &CrowdReport,
        cache_alert: CacheAlert,
        frame_count: usize,
    ) -> (Vec<Direction>, Particles) {
        let mut director = Director::new(1, 72.0, look);
        let pose = crate::rig::Rig::new(36.0).pose().to_owned();
        let mut particles = Particles::default();
        let directions = (0..frame_count)
            .map(|_| director.direct(report, cache_alert, &pose, 1.0 / 30.0, &mut particles))
            .collect();
        (directions, particles)
    }

    fn head_glyph(direction: &Direction) -> Option<Glyph> {
        direction.head_mark.map(|mark| mark.glyph)
    }

    #[test]
    fn thinking_dots_fill_then_empty_over_his_head() {
        let thinking = CrowdReport {
            activity: Activity::Thinking,
            ..quiet()
        };

        let (directions, _) = perform(Look::Classic, &thinking, CacheAlert::Quiet, 60);

        let mut steps: Vec<u8> = Vec::new();
        for direction in &directions {
            let Some(Glyph::Ellipsis { step }) = head_glyph(direction) else {
                continue;
            };
            if steps.last() != Some(&step) {
                steps.push(step);
            }
        }
        assert!(steps.starts_with(&[0, 1, 2, 3, 4, 5, 0]), "{steps:?}");
    }

    #[test]
    fn a_cooling_cache_outranks_the_thinking_dots() {
        let thinking = CrowdReport {
            activity: Activity::Thinking,
            ..quiet()
        };

        let (directions, _) = perform(Look::Classic, &thinking, CacheAlert::Cooling, 10);

        assert!(
            directions
                .iter()
                .all(|direction| matches!(head_glyph(direction), Some(Glyph::Hourglass { .. })))
        );
    }

    #[test]
    fn delegating_works_at_the_computer_while_notes_rise() {
        let delegating = CrowdReport {
            activity: DELEGATING,
            ..quiet()
        };
        for look in [Look::Classic, Look::Radio] {
            let (directions, particles) = perform(look, &delegating, CacheAlert::Quiet, 150);

            let props: Vec<_> = directions.iter().map(|direction| direction.prop).collect();
            match look {
                Look::Classic => assert!(
                    props
                        .iter()
                        .all(|prop| matches!(prop, Some(Prop::Terminal { .. })))
                ),
                Look::Radio => assert!(props.iter().any(|prop| matches!(
                    prop,
                    Some(Prop::SideLaptop {
                        hold: LaptopHold::OnFloor { is_key_down: true },
                        ..
                    })
                ))),
            }
            assert!(
                directions
                    .iter()
                    .all(|direction| direction.head_mark.is_none())
            );
            assert!(count_shown(&particles, &[Glyph::Note]) > 0, "{look:?}");
        }
    }
}
