//! The animation's functional core: one time step advances the director, the rig and the
//! particles, and a paint turns the result into pixels.

mod carry;

use carry::Carry;

use crate::{
    canvas::Canvas,
    director::{CacheAlert, Director, STAGE_INSET},
    paint::{DoneBadge, Layout, Look, Scene, paint_into},
    particles::{Particle, Particles},
    pose::Prop,
    report::CrowdReport,
    rig::Rig,
};

/// A longer frame, as after a stall, advances the animation only this far.
const DELTA_S_MAX: f32 = 0.1;

pub struct Stage {
    layout: Layout,
    look: Look,
    director: Director,
    rig: Rig,
    particles: Particles,
    prop: Option<Prop>,
    head_mark: Option<Particle>,
    carry: Option<Carry>,
}

impl Stage {
    pub fn new(layout: Layout, look: Look, seed: u64) -> Self {
        let stage_width = layout.width_art();
        Self {
            layout,
            look,
            director: Director::new(seed, stage_width, look),
            rig: Rig::new(stage_width / 2.0),
            particles: Particles::default(),
            prop: None,
            head_mark: None,
            carry: None,
        }
    }

    pub fn advance(&mut self, report: &CrowdReport, cache_alert: CacheAlert, delta_s: f32) {
        let delta_s = delta_s.min(DELTA_S_MAX);
        let carried = self.carry.as_mut().and_then(|carry| carry.advance(delta_s));
        let direction = carried.unwrap_or_else(|| {
            self.carry = None;
            self.director.direct(
                report,
                cache_alert,
                self.rig.pose(),
                delta_s,
                &mut self.particles,
            )
        });
        self.rig.advance(&direction.intent, delta_s);
        self.particles.step(delta_s);
        self.prop = direction.prop;
        self.head_mark = direction.head_mark;
    }

    pub(crate) fn pick_up(&mut self) {
        self.carry = Some(Carry::new(self.rig.pose().x));
        self.particles = Particles::default();
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "pointer deltas only drive bounded animation offsets"
    )]
    pub(crate) fn carry_by(&mut self, delta_px: (i32, i32)) {
        if let Some(carry) = &mut self.carry {
            carry.move_by((
                delta_px.0 as f32 / self.layout.scale_px,
                delta_px.1 as f32 / self.layout.scale_px,
            ));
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
        self.rig.pose().x * self.layout.scale_px
    }

    pub(crate) fn feet_y_px(&self) -> f32 {
        self.layout.ground_px - self.rig.pose().lift * self.layout.scale_px
    }

    pub(crate) fn clamp_x_px(&self, x_px: f32) -> f32 {
        let margin = STAGE_INSET * self.layout.scale_px;
        x_px.clamp(
            margin,
            (crate::canvas::to_f32(self.layout.width_px) - margin).max(margin),
        )
    }

    pub(crate) fn relocate(&mut self, layout: Layout, x_px: f32) {
        self.layout = layout;
        let x = self.clamp_x_px(x_px) / layout.scale_px;
        self.rig.place_x(x);
        self.director.relocate(layout.width_art(), x);
        if let Some(carry) = &mut self.carry {
            carry.place_x(x);
        }
        self.particles = Particles::default();
        self.prop = None;
        self.head_mark = None;
    }

    pub fn paint(&self) -> Canvas {
        let mut canvas = Canvas::new(self.layout.width_px, self.layout.height_px);
        self.paint_into(&mut canvas, None, false);
        canvas
    }

    /// Paints the frame, with the done badge and, while Mimux's server is lost, the loose cord.
    pub(crate) fn paint_into(
        &self,
        canvas: &mut Canvas,
        done_badge: Option<DoneBadge>,
        is_unplugged: bool,
    ) {
        let particles: Vec<Particle> = self
            .particles
            .shown()
            .copied()
            .chain(self.head_mark)
            .collect();
        paint_into(
            self.layout,
            &Scene {
                look: self.look,
                pose: *self.rig.pose(),
                prop: self.prop,
                particles: &particles,
                done_badge,
                is_unplugged,
            },
            canvas,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        pose::Eyes,
        report::{Activity, WorkKind},
    };

    const FRAME_S: f32 = 1.0 / 30.0;

    #[test]
    fn changing_the_range_and_putting_clawd_down_keep_his_walk_inside_it() {
        let mut stage = Stage::new(Layout::new(480, 120), Look::Radio, 7);
        for activity in [
            Activity::Idle,
            Activity::Thinking,
            Activity::Working {
                work: WorkKind::Surfing,
            },
        ] {
            let report = CrowdReport {
                activity,
                ..CrowdReport::IDLE
            };
            for _ in 0..180 {
                stage.advance(&report, CacheAlert::Quiet, FRAME_S);
            }
            let layout = Layout::new(180, 120);
            stage.relocate(layout, -500.0);
            assert!((stage.x_px() - 60.0).abs() < f32::EPSILON);
            stage.pick_up();
            stage.carry_by((300, -40));
            stage.relocate(layout, 2000.0);
            stage.put_down();
            assert!((stage.x_px() - 120.0).abs() < f32::EPSILON);
            for _ in 0..1200 {
                stage.advance(&report, CacheAlert::Quiet, FRAME_S);
                assert!((59.9..=120.1).contains(&stage.x_px()), "{}", stage.x_px());
            }
        }
    }

    #[test]
    fn carrying_interrupts_work_and_lands_before_resuming_the_latest_report() {
        let mut stage = Stage::new(Layout::new(480, 120), Look::Classic, 7);
        let working = CrowdReport {
            activity: Activity::Working {
                work: WorkKind::Surfing,
            },
            ..CrowdReport::IDLE
        };
        for _ in 0..30 {
            stage.advance(&working, CacheAlert::Quiet, FRAME_S);
        }
        assert!(matches!(stage.prop, Some(Prop::Surf { .. })));

        stage.pick_up();
        for _ in 0..30 {
            stage.carry_by((12, -3));
            stage.advance(&working, CacheAlert::Quiet, FRAME_S);
            assert_eq!(stage.prop, None);
        }
        let held = *stage.rig.pose();
        assert_eq!(held.eyes, Eyes::Happy);
        assert!(held.lift > 2.0 && held.blush > 0.5);
        assert!(held.leg_lifts.iter().any(|lift| *lift > 0.2));

        stage.fall();
        for _ in 0..30 {
            stage.advance(&working, CacheAlert::Quiet, FRAME_S);
            assert_eq!(stage.rig.pose().eyes, Eyes::Wide);
            assert!(stage.prop.is_none() && stage.head_mark.is_none());
        }
        assert!(stage.rig.pose().squash < -0.1);
        stage.put_down();
        let mut squash_max = f32::MIN;
        for _ in 0..17 {
            stage.advance(&CrowdReport::IDLE, CacheAlert::Quiet, FRAME_S);
            squash_max = squash_max.max(stage.rig.pose().squash);
            assert_eq!(stage.prop, None);
        }
        assert!(
            squash_max > 0.1,
            "putting Clawd down should give him a soft landing"
        );
        for _ in 0..30 {
            stage.advance(&CrowdReport::IDLE, CacheAlert::Quiet, FRAME_S);
        }
        assert!(stage.carry.is_none());
        assert_eq!(
            stage.prop, None,
            "the old work must not resume over the latest report"
        );
        assert!(stage.rig.pose().lift < 0.1);
    }
}
