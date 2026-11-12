//! Marks around Clawd: a sparkle, a falling bead of sweat, a rising Z. Each stands on whole art
//! pixels, moves in whole-pixel steps on authored ticks, and leaves when its life ends.

use crate::{
    canvas::Rgba,
    sprites::{self, Sprite},
};

const MARK_COUNT_MAX: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Exclaim,
    ExclaimBig,
    Question,
    /// How far the dots have filled and emptied, from 0 (all empty) to `ELLIPSIS_STEP_LAST`.
    Ellipsis {
        step: u8,
    },
    /// How far the sand has run, from 0 (all on top) to `HOURGLASS_STEP_LAST`.
    Hourglass {
        sand_step: u8,
    },
    HourglassTurning,
    SmallZ,
    BigZ,
    Note,
    Heart,
    HeartSmall,
    Sparkle,
    Twinkle,
    Dot,
    Dash,
    Sweat,
    Rune,
}

pub const ELLIPSIS_STEP_LAST: u8 = 5;
pub const HOURGLASS_STEP_LAST: u8 = 3;

impl Glyph {
    pub fn sprite(self) -> Sprite {
        match self {
            Self::Exclaim => sprites::EXCLAIM,
            Self::ExclaimBig => sprites::EXCLAIM_BIG,
            Self::Question => sprites::QUESTION,
            Self::Ellipsis { step } => sprites::ELLIPSIS[usize::from(step.min(ELLIPSIS_STEP_LAST))],
            Self::Hourglass { sand_step } => {
                sprites::HOURGLASS[usize::from(sand_step.min(HOURGLASS_STEP_LAST))]
            }
            Self::HourglassTurning => sprites::HOURGLASS_TURNING,
            Self::SmallZ => sprites::SMALL_Z,
            Self::BigZ => sprites::BIG_Z,
            Self::Note => sprites::NOTE,
            Self::Heart => sprites::HEART,
            Self::HeartSmall => sprites::HEART_SMALL,
            Self::Sparkle => sprites::SPARKLE,
            Self::Twinkle => sprites::TWINKLE,
            Self::Dot => sprites::DOT,
            Self::Dash => sprites::DASH,
            Self::Sweat => sprites::SWEAT,
            Self::Rune => sprites::RUNE,
        }
    }
}

/// Where a mark's place counts from: the stage, or the top middle of his head, so it rides along
/// as he moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    World,
    Head,
}

/// How a mark moves: `step` pixels every `every_ticks` ticks, and each tick it falls `fall`
/// pixels more than the tick before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drift {
    pub step: (i32, i32),
    pub every_ticks: u16,
    pub fall: i32,
}

impl Drift {
    pub const STILL: Self = Self {
        step: (0, 0),
        every_ticks: 1,
        fall: 0,
    };

    pub fn every(every_ticks: u16, step: (i32, i32)) -> Self {
        Self {
            step,
            every_ticks: every_ticks.max(1),
            fall: 0,
        }
    }

    pub fn thrown(step: (i32, i32), fall: i32) -> Self {
        Self {
            step,
            every_ticks: 1,
            fall,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub glyph: Glyph,
    pub color: Rgba,
    pub anchor: Anchor,
    /// The bottom-left pixel it starts from.
    pub start: (i32, i32),
    pub drift: Drift,
    pub age_ticks: u16,
    pub life_ticks: u16,
}

impl Mark {
    pub fn new(glyph: Glyph, color: Rgba, anchor: Anchor, start: (i32, i32)) -> Self {
        Self {
            glyph,
            color,
            anchor,
            start,
            drift: Drift::STILL,
            age_ticks: 0,
            life_ticks: 1,
        }
    }

    /// A mark over his head, its bottom `rise` pixels above it and centered on his middle.
    pub fn over_head(glyph: Glyph, color: Rgba, rise: i32) -> Self {
        let left = -sprites::width(glyph.sprite()) / 2;
        Self::new(glyph, color, Anchor::Head, (left, rise))
    }

    pub fn living(self, life_ticks: u16) -> Self {
        Self { life_ticks, ..self }
    }

    pub fn drifting(self, drift: Drift) -> Self {
        Self { drift, ..self }
    }

    pub fn position(&self) -> (i32, i32) {
        let age = i32::from(self.age_ticks);
        let steps = i32::from(self.age_ticks / self.drift.every_ticks);
        (
            self.start.0 + self.drift.step.0 * steps,
            self.start.1 + self.drift.step.1 * steps - self.drift.fall * age * (age - 1) / 2,
        )
    }
}

#[derive(Default)]
pub struct Marks(Vec<Mark>);

impl Marks {
    pub fn spawn(&mut self, mark: Mark) {
        if self.0.len() == MARK_COUNT_MAX {
            self.0.remove(0);
        }
        self.0.push(mark);
    }

    /// Ages every mark a tick and lets those whose life ended go.
    pub fn step(&mut self) {
        for mark in &mut self.0 {
            mark.age_ticks = mark.age_ticks.saturating_add(1);
        }
        self.0.retain(|mark| mark.age_ticks < mark.life_ticks);
    }

    pub fn clear_head_marks(&mut self) {
        self.0.retain(|mark| mark.anchor != Anchor::Head);
    }

    pub fn shown(&self) -> impl Iterator<Item = &Mark> {
        self.0.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Rgba = Rgba::rgb(255, 255, 255);

    #[test]
    fn a_mark_steps_whole_pixels_on_its_ticks_and_leaves_once_its_life_ends() {
        let mut marks = Marks::default();
        marks.spawn(
            Mark::new(Glyph::Dot, WHITE, Anchor::World, (10, 5))
                .drifting(Drift::every(2, (1, 1)))
                .living(5),
        );
        let positions: Vec<(i32, i32)> = (0..5)
            .map(|_| {
                let position = marks.shown().next().map(Mark::position);
                marks.step();
                position.unwrap_or_default()
            })
            .collect();

        assert_eq!(positions, [(10, 5), (10, 5), (11, 6), (11, 6), (12, 7)]);
        assert_eq!(marks.shown().count(), 0);
    }

    #[test]
    fn a_thrown_mark_falls_faster_each_tick() {
        let mut mark = Mark::new(Glyph::Sweat, WHITE, Anchor::World, (0, 10))
            .drifting(Drift::thrown((1, 2), 1))
            .living(10);
        let heights: Vec<i32> = (0..5)
            .map(|age| {
                mark.age_ticks = age;
                mark.position().1
            })
            .collect();

        assert_eq!(heights, [10, 12, 13, 13, 12]);
    }

    #[test]
    fn the_crowd_of_marks_stays_bounded() {
        let mut marks = Marks::default();
        for _ in 0..MARK_COUNT_MAX * 2 {
            marks.spawn(Mark::new(Glyph::Dot, WHITE, Anchor::World, (0, 0)).living(10));
        }

        assert_eq!(marks.shown().count(), MARK_COUNT_MAX);
    }
}
