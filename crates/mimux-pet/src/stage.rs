//! The animation's functional core: each tick advances the director and the marks, and a paint
//! turns the result into pixels.

mod carry;

use carry::Carry;
use mimux_wire::pet::PetLook;

use crate::{
    canvas::{Canvas, to_f32},
    director::{CacheAlert, Director, STAGE_INSET, TICK_S},
    marks::{Mark, Marks},
    paint::{DoneBadge, Layout, Scene, paint_into},
    pose::{Pose, Prop},
    report::CrowdReport,
};

/// A longer wait between poses, as after a stall, advances the animation only this far.
const DELTA_S_MAX: f32 = 0.25;

pub struct Stage {
    look: PetLook,
    layout: Layout,
    director: Director,
    marks: Marks,
    pose: Pose,
    prop: Option<Prop>,
    head_mark: Option<Mark>,
    carry: Option<Carry>,
    /// Time owed to the clock, which takes a tick once half of one is owed, so poses a tenth of
    /// a second apart take one tick each however their timing jitters.
    tick_debt_s: f32,
}

impl Stage {
    pub fn new(layout: Layout, seed: u64) -> Self {
        let director = Director::new(seed, stage_width(layout));
        Self {
            look: PetLook::default(),
            layout,
            pose: Pose::standing(director.x()),
            director,
            marks: Marks::default(),
            prop: None,
            head_mark: None,
            carry: None,
            tick_debt_s: 0.0,
        }
    }

    pub(crate) fn set_look(&mut self, look: PetLook) {
        self.look = look;
    }

    /// Advances the animation by `delta_s`, a tick for each tenth of a second.
    pub fn advance(&mut self, report: &CrowdReport, cache_alert: CacheAlert, delta_s: f32) {
        self.tick_debt_s += delta_s.clamp(0.0, DELTA_S_MAX);
        while self.tick_debt_s >= TICK_S / 2.0 {
            self.step(report, cache_alert);
            self.tick_debt_s -= TICK_S;
        }
    }

    fn step(&mut self, report: &CrowdReport, cache_alert: CacheAlert) {
        self.marks.step();
        let carried = self.carry.as_mut().and_then(Carry::advance);
        let direction = carried.unwrap_or_else(|| {
            self.carry = None;
            self.director.direct(report, cache_alert, &mut self.marks)
        });
        self.pose = direction.pose;
        self.prop = direction.prop;
        self.head_mark = direction.head_mark;
    }

    /// Idles him without painting until two ticks before he falls asleep, as a clip cuts ahead.
    pub(crate) fn skip_to_dozing(&mut self, report: &CrowdReport, cache_alert: CacheAlert) {
        let tick_count = self.director.ticks_until_asleep().saturating_sub(2);
        for _ in 0..tick_count {
            self.step(report, cache_alert);
        }
    }

    /// Plays a fidget now, for offscreen clips that show each one.
    pub(crate) fn start_fidget(&mut self, fidget: crate::director::Fidget) {
        self.director.start_fidget(fidget);
    }

    pub(crate) fn pick_up(&mut self) {
        self.carry = Some(Carry::new(self.director.x()));
        self.marks = Marks::default();
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "pointer deltas only turn his gaze"
    )]
    pub(crate) fn carry_by(&mut self, delta_px: (i32, i32)) {
        if let Some(carry) = &mut self.carry {
            carry.move_by(delta_px.0 as f32 / self.layout.scale_px);
        }
    }

    pub(crate) fn put_down(&mut self) {
        if let Some(carry) = &mut self.carry {
            carry.release();
        }
    }

    pub(crate) fn fall(&mut self) {
        if let Some(carry) = &mut self.carry {
            carry.fall();
        }
    }

    pub(crate) fn x_px(&self) -> f32 {
        art_to_f32(self.director.x()) * self.layout.scale_px
    }

    pub(crate) fn feet_y_px(&self) -> f32 {
        self.layout.ground_px - f32::from(self.pose.lift) * self.layout.scale_px
    }

    pub(crate) fn clamp_x_px(&self, x_px: f32) -> f32 {
        let margin = f32::from(STAGE_INSET) * self.layout.scale_px;
        x_px.clamp(margin, (to_f32(self.layout.width_px) - margin).max(margin))
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "the clamped place lies on the stage, far inside i32"
    )]
    pub(crate) fn relocate(&mut self, layout: Layout, x_px: f32) {
        self.layout = layout;
        let x = (self.clamp_x_px(x_px) / layout.scale_px).round() as i32;
        self.director.relocate(stage_width(layout), x);
        if let Some(carry) = &mut self.carry {
            carry.place_x(x);
        }
        self.pose.x = x;
        self.marks = Marks::default();
        self.prop = None;
        self.head_mark = None;
    }

    #[cfg(test)]
    pub(crate) fn pose(&self) -> &Pose {
        &self.pose
    }

    #[cfg(test)]
    pub(crate) fn prop(&self) -> Option<Prop> {
        self.prop
    }

    /// Paints the frame, with the done badge and, while Mimux's server is lost, the loose cord.
    pub(crate) fn paint_into(
        &self,
        canvas: &mut Canvas,
        done_badge: Option<DoneBadge>,
        is_unplugged: bool,
    ) {
        let marks: Vec<Mark> = self.marks.shown().copied().chain(self.head_mark).collect();
        paint_into(
            self.layout,
            &Scene {
                look: self.look,
                pose: self.pose,
                prop: self.prop,
                marks: &marks,
                done_badge,
                is_unplugged,
            },
            canvas,
        );
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a stage is a few hundred art pixels wide"
)]
fn stage_width(layout: Layout) -> i32 {
    layout.width_art().floor() as i32
}

fn art_to_f32(value: i32) -> f32 {
    f32::from(i16::try_from(value).unwrap_or(if value < 0 { i16::MIN } else { i16::MAX }))
}

#[cfg(test)]
mod tests;
