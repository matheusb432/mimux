//! The acts for a session's activity: thinking, writing an answer, typing at the laptop, reading,
//! studying, hammering, surfing, and asking. Each walks to where it plays first, if it must.

use super::{
    CODE_INKS, DREAM, Direction, FOAM, MARK, Moment, NOTE, RUNE, SPARKLE, Tick, WORD, Walk,
    clamp_to_stage, random_between, side_toward_middle,
};
use crate::{
    marks::{Anchor, Drift, ELLIPSIS_STEP_LAST, Glyph, Mark},
    paint::{self, board_top},
    pose::{
        Arm, Body, Cover, Eyes, Facing, GazeX, GazeY, Legs, Lid, Page, Pose, Prop, Side, Swing,
    },
    report::{Activity, WorkKind},
};

/// While agents work for him, a note rises from his head this often.
pub(super) const NOTE_BEAT_TICKS: u32 = 8;
/// How long the thinking ellipsis holds each step of its dots filling and emptying.
const THINKING_DOTS_STEP_TICKS: u32 = 3;
/// The laptop's setup: he turns with it, holds it up, sets it down shut, it pops open, and he
/// throws both arms up; then he is at the keys.
const LAPTOP_SETUP_TICKS: u32 = 7;
/// How far either side prop reaches from his middle to its far edge.
const LAPTOP_REACH: i32 = 17;
const HAMMER_REACH: i32 = 17;
const NAIL_OFFSET: i32 = 12;
const NAIL_HEIGHT_MAX: u8 = 3;
const HAMMER_CYCLE_TICKS: u32 = 10;
const HAMMER_STRIKE_TICK: u32 = 6;

pub(super) struct Scene {
    act: Act,
    /// The walk to where the act plays, while he is still on his way.
    approach: Option<Walk>,
    started: Tick,
}

enum Act {
    Think(Think),
    Write { next_word: Tick },
    Laptop(Laptop),
    Book(Book),
    Hammer(Hammer),
    Surf(Surf),
    Ask,
}

impl Scene {
    pub(super) fn open(activity: Activity, (x, stage_width): (i32, i32), now: Tick) -> Self {
        let side = side_toward_middle(x, stage_width);
        let standing_home = clamp_to_stage(x, stage_width, 0, Side::Right);
        let (act, home) = match activity {
            Activity::Idle | Activity::Thinking => (
                Act::Think(Think {
                    hand_side: side.opposite(),
                    walk: None,
                    next_pace: now.after(30),
                }),
                x,
            ),
            Activity::Answering => (
                Act::Write {
                    next_word: now.after(3),
                },
                standing_home,
            ),
            Activity::Working { work } => match work {
                WorkKind::Typing | WorkKind::Delegating => (
                    Act::Laptop(Laptop::new(side)),
                    clamp_to_stage(x, stage_width, LAPTOP_REACH, side),
                ),
                WorkKind::Reading | WorkKind::Studying => (
                    Act::Book(Book {
                        cover: if work == WorkKind::Studying {
                            Cover::Grimoire
                        } else {
                            Cover::Book
                        },
                        line_seed: now.seed(),
                        next_turn: now.after(18),
                        turn_started: None,
                        next_rune: now.after(2),
                    }),
                    standing_home,
                ),
                WorkKind::Hammering => (
                    Act::Hammer(Hammer {
                        side,
                        nail_height: NAIL_HEIGHT_MAX,
                    }),
                    clamp_to_stage(x, stage_width, HAMMER_REACH, side),
                ),
                WorkKind::Surfing => (
                    Act::Surf(Surf {
                        lane: side,
                        pause_until: now,
                    }),
                    x,
                ),
                WorkKind::Asking => (Act::Ask, standing_home),
            },
        };
        Self {
            act,
            approach: (home != x).then(|| Walk::new(x, home, now)),
            started: now,
        }
    }

    /// Whether the act carries on through a change to `activity` instead of starting over: the
    /// laptop stays out while the session thinks between commands.
    pub(super) fn carries_into(&self, activity: Activity) -> bool {
        matches!(self.act, Act::Laptop(_))
            && matches!(
                activity,
                Activity::Thinking
                    | Activity::Working {
                        work: WorkKind::Typing | WorkKind::Delegating
                    }
            )
    }

    pub(super) fn direct(
        &mut self,
        is_typing: bool,
        x: &mut i32,
        moment: &mut Moment,
    ) -> Direction {
        let now = moment.now;
        if let Some(walk) = &mut self.approach {
            let pose = walk.step(x, now);
            if walk.is_done(now) {
                self.approach = None;
                self.started = now;
            }
            return Direction::bare(pose);
        }
        let into = now.since(self.started);
        match &mut self.act {
            Act::Think(think) => think.direct(into, x, moment),
            Act::Write { next_word } => direct_write(*x, into, next_word, moment),
            Act::Laptop(laptop) => laptop.direct(into, *x, is_typing, moment),
            Act::Book(book) => book.direct(into, *x, moment),
            Act::Hammer(hammer) => hammer.direct(into, *x, moment),
            Act::Surf(surf) => surf.direct(x, moment),
            Act::Ask => direct_ask(*x, into),
        }
    }
}

/// The '...' over his head while he thinks, `into` ticks into the act: its dots fill from the
/// left, then empty.
fn thinking_dots(into: u32) -> Mark {
    let steps = u32::from(ELLIPSIS_STEP_LAST) + 1;
    let step = (into % (THINKING_DOTS_STEP_TICKS * steps)) / THINKING_DOTS_STEP_TICKS;
    Mark::over_head(
        Glyph::Ellipsis {
            step: u8::try_from(step).unwrap_or(0),
        },
        DREAM,
        2,
    )
}

/// While agents work for him, a note rises from his head on the side away from his laptop.
pub(super) fn hum_note(pose: &Pose, moment: &mut Moment) {
    let away = side_toward_middle(pose.x, moment.stage_width)
        .opposite()
        .sign();
    moment.marks.spawn(
        Mark::new(Glyph::Note, NOTE, Anchor::Head, (away * 4 - 1, 1))
            .drifting(Drift::every(2, (0, 1)))
            .living(12),
    );
}

/// Thinking: a hand on his head, on the side away from the stage's middle, and his eyes up,
/// glancing one way and then the other, and now and then a few hops to pace.
struct Think {
    hand_side: Side,
    walk: Option<Walk>,
    next_pace: Tick,
}

impl Think {
    fn direct(&mut self, into: u32, x: &mut i32, moment: &mut Moment) -> Direction {
        let now = moment.now;
        if self.walk.is_none() && now >= self.next_pace {
            self.next_pace = now.after(moment.random.count_between(30, 50));
            let pace = random_between(moment.random, 3, 8)
                * if moment.random.chance(0.5) { 1 } else { -1 };
            let destination = clamp_to_stage(*x + pace, moment.stage_width, 0, Side::Right);
            if destination != *x {
                self.walk = Some(Walk::new(*x, destination, now));
            }
        }
        let pacing = self.walk.as_mut().map(|walk| walk.step(x, now));
        if self.walk.is_some_and(|walk| walk.is_done(now)) {
            self.walk = None;
        }
        let glance = if (into / 10).is_multiple_of(2) {
            GazeX::Left
        } else {
            GazeX::Right
        };
        let mut pose = pacing.unwrap_or(Pose {
            gaze: (glance, GazeY::Up),
            ..Pose::standing(*x)
        });
        *pose.arm_mut(self.hand_side) = Arm::Up;
        Direction {
            pose,
            prop: None,
            head_mark: Some(thinking_dots(into)),
        }
    }
}

/// Writing an answer: he stands behind his laptop, his hands bobbing over its keys and his eyes
/// on them, as words rise off it.
fn direct_write(x: i32, into: u32, next_word: &mut Tick, moment: &mut Moment) -> Direction {
    let now = moment.now;
    let mut pose = Pose::standing(x);
    pose.arms = if (into / 2).is_multiple_of(2) {
        [Arm::Raise, Arm::Rest]
    } else {
        [Arm::Rest, Arm::Raise]
    };
    let saccade =
        [GazeX::Left, GazeX::Middle, GazeX::Right][usize::try_from((into / 9) % 3).unwrap_or(1)];
    pose.gaze = (saccade, GazeY::Level);
    if now >= *next_word {
        *next_word = now.after(moment.random.count_between(3, 5));
        let glyph = if moment.random.chance(0.7) {
            Glyph::Dash
        } else {
            Glyph::Dot
        };
        let drift = random_between(moment.random, -5, 4);
        moment.marks.spawn(
            Mark::new(glyph, WORD, Anchor::World, (x + drift, pose.head_top() + 1))
                .drifting(Drift::every(2, (0, 1)))
                .living(12),
        );
    }
    Direction {
        pose,
        prop: Some(Prop::LaptopInFront { middle_x: x }),
        head_mark: None,
    }
}

/// Typing: keys in words and words in lines, each line ending with a press of enter and a look at
/// the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stroke {
    Press,
    Release,
    Space,
    EnterRaise,
    EnterPress,
    Read,
}

struct Laptop {
    side: Side,
    stroke: Stroke,
    stroke_started: Tick,
    stroke_ticks: u32,
    keys_left_in_word: u32,
    words_left_in_line: u32,
    lit_key: u8,
    is_pleased: bool,
}

impl Laptop {
    fn new(side: Side) -> Self {
        Self {
            side,
            stroke: Stroke::Read,
            stroke_started: Tick::START,
            stroke_ticks: 0,
            keys_left_in_word: 4,
            words_left_in_line: 3,
            lit_key: 0,
            is_pleased: false,
        }
    }

    /// The laptop's near end, where his pressing hand lands on its first key.
    fn near_x(&self, x: i32) -> i32 {
        let pressing = Pose {
            facing: Facing::toward(self.side),
            body: Body::Dip,
            arms: match self.side {
                Side::Left => [Arm::Press, Arm::Rest],
                Side::Right => [Arm::Rest, Arm::Press],
            },
            ..Pose::standing(x)
        };
        let (hand_x, _) = paint::hand(&pressing, self.side);
        hand_x + i32::from(self.side == Side::Left)
    }

    fn direct(&mut self, into: u32, x: i32, is_typing: bool, moment: &mut Moment) -> Direction {
        let side = self.side;
        let near_x = self.near_x(x);
        let laptop = |lid, lit_key| Prop::Laptop {
            side,
            near_x,
            lid,
            lit_key,
        };
        let mut pose = Pose {
            facing: Facing::toward(side),
            ..Pose::standing(x)
        };
        if into < LAPTOP_SETUP_TICKS {
            let prop = match into {
                0 => {
                    pose.body = Body::Squash;
                    pose.arms = [Arm::Low; 2];
                    None
                }
                1..=2 => {
                    pose.body = Body::Stretch;
                    *pose.arm_mut(side) = Arm::Hold;
                    Some(Prop::LaptopInHand { side })
                }
                3 => {
                    pose.body = Body::Squash;
                    *pose.arm_mut(side) = Arm::Press;
                    Some(laptop(Lid::Shut, None))
                }
                4 => {
                    pose.body = Body::Stretch;
                    pose.eyes = Eyes::Wide;
                    Some(laptop(Lid::Open, None))
                }
                _ => {
                    pose.arms = [Arm::Upright; 2];
                    pose.eyes = Eyes::Happy;
                    Some(laptop(Lid::Open, None))
                }
            };
            return Direction {
                pose,
                prop,
                head_mark: None,
            };
        }
        if !is_typing {
            self.hold(moment.now);
            *pose.arm_mut(side) = Arm::Reach;
            pose.body = Body::Dip;
            let glance = if (into / 13).is_multiple_of(2) {
                GazeX::toward(side)
            } else {
                GazeX::Middle
            };
            pose.gaze = (glance, GazeY::Up);
            return Direction {
                pose,
                prop: Some(laptop(Lid::Open, None)),
                head_mark: Some(thinking_dots(into)),
            };
        }
        self.advance(moment, near_x);
        let mut lit_key = None;
        match self.stroke {
            Stroke::Press => {
                *pose.arm_mut(side) = Arm::Press;
                pose.body = Body::Dip;
                lit_key = Some(self.lit_key);
            }
            Stroke::Release => *pose.arm_mut(side) = Arm::Out,
            Stroke::Space => {
                *pose.arm_mut(side) = Arm::Out;
                if moment.now == self.stroke_started {
                    pose.legs = Legs::StepA;
                }
            }
            Stroke::EnterRaise => {
                *pose.arm_mut(side) = Arm::Upright;
                pose.body = Body::Stretch;
            }
            Stroke::EnterPress => {
                *pose.arm_mut(side) = Arm::Press;
                pose.body = Body::Squash;
                lit_key = Some(0);
            }
            Stroke::Read => {
                *pose.arm_mut(side) = Arm::Out;
                pose.gaze = (GazeX::Middle, GazeY::Up);
                if self.is_pleased && moment.now.since(self.stroke_started) >= 2 {
                    pose.eyes = Eyes::Happy;
                }
            }
        }
        Direction {
            pose,
            prop: Some(laptop(Lid::Open, lit_key)),
            head_mark: None,
        }
    }

    /// Holds the next key back while he stops typing, so he picks up shortly after he resumes.
    fn hold(&mut self, now: Tick) {
        self.stroke = Stroke::Read;
        self.stroke_started = now;
        self.stroke_ticks = 2;
        self.is_pleased = false;
    }

    /// Moves on to the next stroke once this one has had its ticks.
    fn advance(&mut self, moment: &mut Moment, near_x: i32) {
        let now = moment.now;
        if now.since(self.stroke_started) < self.stroke_ticks {
            return;
        }
        let random = &mut *moment.random;
        let mut code = None;
        let (stroke, ticks) = match self.stroke {
            Stroke::Press => (Stroke::Release, 1),
            Stroke::Release | Stroke::Space | Stroke::Read if self.keys_left_in_word > 0 => {
                self.keys_left_in_word -= 1;
                self.lit_key = u8::try_from(random.count_between(0, 1)).unwrap_or(0);
                (Stroke::Press, 1)
            }
            Stroke::Release if self.words_left_in_line > 0 => {
                self.words_left_in_line -= 1;
                self.keys_left_in_word = random.count_between(2, 6);
                if random.chance(0.6) {
                    code = Some((Glyph::Dot, 1));
                }
                (Stroke::Space, 2)
            }
            Stroke::Release => (Stroke::EnterRaise, 1),
            Stroke::EnterRaise => {
                code = Some((Glyph::Dash, random.count_between(1, 3)));
                (Stroke::EnterPress, 1)
            }
            Stroke::EnterPress => {
                self.words_left_in_line = random.count_between(1, 4);
                self.keys_left_in_word = random.count_between(2, 6);
                self.is_pleased = random.chance(0.2);
                let reading = if self.is_pleased {
                    random.count_between(13, 20)
                } else {
                    random.count_between(4, 9)
                };
                (Stroke::Read, reading)
            }
            Stroke::Space | Stroke::Read => (Stroke::Press, 1),
        };
        self.stroke = stroke;
        self.stroke_started = now;
        self.stroke_ticks = ticks;
        if let Some((glyph, count)) = code {
            self.code(moment, near_x, glyph, count);
        }
    }

    /// Typed code floats up off the screen: a word as a dot, a finished line as dashes.
    fn code(&self, moment: &mut Moment, near_x: i32, glyph: Glyph, count: u32) {
        let toward = self.side.sign();
        let lid_x = near_x + toward * 6 - i32::from(self.side == Side::Left);
        for (index, ink) in (0_i32..)
            .zip(CODE_INKS)
            .take(usize::try_from(count).unwrap_or(1))
        {
            moment.marks.spawn(
                Mark::new(
                    glyph,
                    ink,
                    Anchor::World,
                    (lid_x - toward * 3 * index, 6 - index),
                )
                .drifting(Drift::every(1, (0, 2)))
                .living(4),
            );
        }
    }
}

/// Reading or studying: he holds an open book up in front of him and his eyes scan its lines;
/// a page turns now and then. Studying, he floats over a grimoire as runes rise off it.
struct Book {
    cover: Cover,
    line_seed: u32,
    next_turn: Tick,
    turn_started: Option<Tick>,
    next_rune: Tick,
}

impl Book {
    fn direct(&mut self, into: u32, x: i32, moment: &mut Moment) -> Direction {
        let now = moment.now;
        if self.turn_started.is_none() && now >= self.next_turn {
            self.turn_started = Some(now);
            self.next_turn = now.after(moment.random.count_between(22, 34));
        }
        let page = match self.turn_started.map(|started| now.since(started)) {
            Some(0) => Page::Lifting,
            Some(1) => Page::Upright,
            Some(2) => Page::Falling,
            Some(_) => {
                self.turn_started = None;
                self.line_seed = self.line_seed.wrapping_add(4);
                Page::Still
            }
            None => Page::Still,
        };
        let mut pose = Pose::standing(x);
        pose.arms = [Arm::Low; 2];
        let scan = [GazeX::Left, GazeX::Middle, GazeX::Right]
            [usize::try_from((into / 4) % 3).unwrap_or(1)];
        pose.gaze = (scan, GazeY::Level);
        if page == Page::Upright {
            pose.body = Body::Dip;
        }
        if self.cover == Cover::Grimoire {
            pose.lift = if (now.since(Tick::START) / 10).is_multiple_of(2) {
                1
            } else {
                2
            };
            pose.legs = Legs::Kick;
            if now >= self.next_rune {
                self.next_rune = now.after(3);
                spawn_rune((x, pose.head_top()), moment);
            }
        }
        Direction {
            pose,
            prop: Some(Prop::Book {
                cover: self.cover,
                page,
                line_seed: self.line_seed,
            }),
            head_mark: None,
        }
    }
}

/// Hammering: he raises the hammer, draws it back over his head with a stretch, swings, and
/// strikes the nail with a squash as sparks fly; three strikes sink it, and a new one pops up.
struct Hammer {
    side: Side,
    nail_height: u8,
}

impl Hammer {
    fn direct(&mut self, into: u32, x: i32, moment: &mut Moment) -> Direction {
        let side = self.side;
        let nail_x = x + side.sign() * NAIL_OFFSET;
        let cycle = into % HAMMER_CYCLE_TICKS;
        let mut shown_height = self.nail_height;
        if cycle == 0 && self.nail_height == 0 && into > 0 {
            self.nail_height = NAIL_HEIGHT_MAX;
            shown_height = NAIL_HEIGHT_MAX + 1;
        }
        let mut pose = Pose {
            facing: Facing::toward(side),
            gaze: (GazeX::toward(side), GazeY::Down),
            ..Pose::standing(x)
        };
        let swing = match cycle {
            0..=1 => {
                *pose.arm_mut(side) = Arm::Upright;
                Swing::Raised
            }
            2..=4 => {
                *pose.arm_mut(side) = Arm::Up;
                pose.body = Body::Stretch;
                Swing::Back
            }
            HAMMER_STRIKE_TICK => {
                self.nail_height = self.nail_height.saturating_sub(1);
                shown_height = self.nail_height;
                *pose.arm_mut(side) = Arm::Press;
                pose.body = Body::Squash;
                pose.eyes = Eyes::Closed;
                burst_sparks(nail_x, self.nail_height, moment);
                Swing::Struck
            }
            _ => {
                *pose.arm_mut(side) = Arm::Out;
                Swing::Forward
            }
        };
        Direction {
            pose,
            prop: Some(Prop::Hammer {
                side,
                nail_x,
                nail_height: shown_height,
                swing,
            }),
            head_mark: None,
        }
    }
}

/// A rune or a twinkle rises off the grimoire somewhere over his head.
fn spawn_rune((x, head_top): (i32, i32), moment: &mut Moment) {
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
    let drift = random_between(moment.random, -7, 5);
    let rise = random_between(moment.random, 0, 2);
    moment.marks.spawn(
        Mark::new(glyph, color, Anchor::World, (x + drift, head_top + rise))
            .drifting(Drift::every(2, (0, 1)))
            .living(12),
    );
}

fn burst_sparks(nail_x: i32, nail_height: u8, moment: &mut Moment) {
    let top = i32::from(nail_height) + 2;
    for (index, step_x) in [-2, -1, 1, 2].into_iter().enumerate() {
        let (glyph, color) = if index % 2 == 0 {
            (Glyph::Twinkle, SPARKLE)
        } else {
            (Glyph::Dot, MARK)
        };
        moment.marks.spawn(
            Mark::new(glyph, color, Anchor::World, (nail_x - 1 + step_x, top))
                .drifting(Drift::thrown((step_x, 2), 1))
                .living(4),
        );
    }
}

/// Surfing: he rides his board across the waves from one lane to the other and back, his arms
/// out for balance, spray flying off the board's tail.
struct Surf {
    lane: Side,
    pause_until: Tick,
}

impl Surf {
    fn direct(&mut self, x: &mut i32, moment: &mut Moment) -> Direction {
        let now = moment.now;
        let wave_phase = u8::try_from((now.since(Tick::START) / 2) % 12).unwrap_or(0);
        let lane_x = |lane: Side| {
            let x = match lane {
                Side::Left => moment.stage_width * 3 / 10,
                Side::Right => moment.stage_width * 7 / 10,
            };
            clamp_to_stage(x, moment.stage_width, 0, Side::Right)
        };
        let target = lane_x(self.lane);
        let is_riding = now >= self.pause_until;
        if is_riding && *x == target {
            self.lane = self.lane.opposite();
            self.pause_until = now.after(10);
        }
        let heading = (is_riding && *x != target).then(|| Side::from_distance(target - *x));
        if let Some(side) = heading.filter(|_| now.phase(2) == 0) {
            *x += side.sign();
        }
        let wobble = (now.since(Tick::START) / 6).is_multiple_of(2);
        let mut pose = Pose {
            lift: u8::try_from(board_top(*x, wave_phase)).unwrap_or(2),
            arms: if wobble {
                [Arm::Out, Arm::Raise]
            } else {
                [Arm::Raise, Arm::Out]
            },
            ..Pose::standing(*x)
        };
        if let Some(side) = heading {
            pose.facing = Facing::toward(side);
            pose.gaze = (GazeX::toward(side), GazeY::Level);
            if now.phase(3) == 0 {
                let tail = -side.sign();
                moment.marks.spawn(
                    Mark::new(
                        Glyph::Dot,
                        FOAM,
                        Anchor::World,
                        (*x + tail * 7, i32::from(pose.lift)),
                    )
                    .drifting(Drift::thrown((tail, 1), 1))
                    .living(4),
                );
            }
        }
        Direction {
            pose,
            prop: Some(Prop::Surf { wave_phase }),
            head_mark: None,
        }
    }
}

/// Asking: he holds his arms open, sways, and taps a foot, looking down and then up at the
/// question mark bobbing over his head.
fn direct_ask(x: i32, into: u32) -> Direction {
    let mut pose = Pose {
        x: x + i32::from((into / 12) % 2 == 1),
        arms: [Arm::Out; 2],
        ..Pose::standing(x)
    };
    if (into / 4) % 2 == 1 {
        pose.legs = Legs::StepB;
    }
    pose.gaze = if into % 40 < 30 {
        (GazeX::Middle, GazeY::Down)
    } else {
        (GazeX::Middle, GazeY::Up)
    };
    let rise = 2 + i32::from(into < 2 || (into / 6) % 2 == 1);
    Direction {
        pose,
        prop: None,
        head_mark: Some(Mark::over_head(Glyph::Question, MARK, rise)),
    }
}
