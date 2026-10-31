//! Short-lived marks around Clawd: a sparkle, a falling bead of sweat, a rising Z.

use crate::canvas::Rgba;

const PARTICLE_COUNT_MAX: usize = 64;
const FADE_FRACTION: f32 = 0.3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glyph {
    Exclaim,
    Question,
    SmallZ,
    BigZ,
    Note,
    Sparkle,
    Twinkle,
    Dot,
    Dash,
    Sweat,
    Heart,
    Rune,
    /// How far the dots have filled and emptied, from 0 (all empty) to `ELLIPSIS_STEP_LAST`.
    Ellipsis {
        step: u8,
    },
    /// How far the sand has run, from 0 (all on top) to `HOURGLASS_STEP_LAST`.
    Hourglass {
        sand_step: u8,
    },
}

pub const HOURGLASS_STEP_LAST: u8 = 3;
pub const ELLIPSIS_STEP_LAST: u8 = 5;

/// A mark over Clawd's head lasts as long as the act that sets it each frame.
pub const HEAD_MARK_LIFE_S: f32 = f32::INFINITY;

/// A head-anchored particle keeps its place relative to the top of Clawd's head as he moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    World,
    Head,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    pub glyph: Glyph,
    pub color: Rgba,
    pub anchor: Anchor,
    pub position: (f32, f32),
    pub velocity: (f32, f32),
    pub gravity: f32,
    pub sway: f32,
    pub age_s: f32,
    pub life_s: f32,
    pub pop_s: f32,
}

impl Particle {
    pub fn new(
        glyph: Glyph,
        color: Rgba,
        anchor: Anchor,
        position: (f32, f32),
        life_s: f32,
    ) -> Self {
        Self {
            glyph,
            color,
            anchor,
            position,
            velocity: (0.0, 0.0),
            gravity: 0.0,
            sway: 0.0,
            age_s: 0.0,
            life_s,
            pop_s: 0.12,
        }
    }

    pub fn moving(self, velocity: (f32, f32)) -> Self {
        Self { velocity, ..self }
    }

    pub fn falling(self, gravity: f32) -> Self {
        Self { gravity, ..self }
    }

    pub fn swaying(self, sway: f32) -> Self {
        Self { sway, ..self }
    }

    pub fn popping(self, pop_s: f32) -> Self {
        Self { pop_s, ..self }
    }

    fn step(&mut self, delta_s: f32) {
        self.age_s += delta_s;
        self.velocity.1 -= self.gravity * delta_s;
        self.position.0 += self.velocity.0 * delta_s;
        self.position.1 += self.velocity.1 * delta_s;
    }

    pub fn opacity(&self) -> f32 {
        let fade_start = self.life_s * (1.0 - FADE_FRACTION);
        if self.age_s <= fade_start {
            return 1.0;
        }
        (1.0 - (self.age_s - fade_start) / (self.life_s * FADE_FRACTION)).clamp(0.0, 1.0)
    }

    /// Grows past its size and settles back as it appears.
    pub fn scale(&self) -> f32 {
        if self.pop_s <= 0.0 || self.age_s >= self.pop_s {
            return 1.0;
        }
        let progress = self.age_s / self.pop_s;
        ease_out_back(progress)
    }

    pub fn drawn_position(&self) -> (f32, f32) {
        let wobble = self.sway * (self.age_s * 5.0).sin();
        (self.position.0 + wobble, self.position.1)
    }
}

/// Eases from 0 to 1, overshooting about a tenth before settling.
pub fn ease_out_back(progress: f32) -> f32 {
    let overshoot = 1.70158;
    let shifted = progress.clamp(0.0, 1.0) - 1.0;
    1.0 + (overshoot + 1.0) * shifted.powi(3) + overshoot * shifted.powi(2)
}

#[derive(Default)]
pub struct Particles(Vec<Particle>);

impl Particles {
    pub fn spawn(&mut self, particle: Particle) {
        if self.0.len() == PARTICLE_COUNT_MAX {
            self.0.remove(0);
        }
        self.0.push(particle);
    }

    pub fn step(&mut self, delta_s: f32) {
        for particle in &mut self.0 {
            particle.step(delta_s);
        }
        self.0.retain(|particle| particle.age_s < particle.life_s);
    }

    pub fn clear_head_marks(&mut self) {
        self.0.retain(|particle| particle.anchor != Anchor::Head);
    }

    pub fn shown(&self) -> impl Iterator<Item = &Particle> {
        self.0.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_particle_fades_out_and_leaves_once_its_life_ends() {
        let mut particles = Particles::default();
        particles.spawn(Particle::new(
            Glyph::Dot,
            Rgba::rgb(255, 255, 255),
            Anchor::World,
            (0.0, 0.0),
            1.0,
        ));

        particles.step(0.9);
        let opacity = particles.shown().next().map(Particle::opacity);
        particles.step(0.2);

        assert!(opacity.is_some_and(|opacity| opacity > 0.0 && opacity < 0.5));
        assert_eq!(particles.shown().count(), 0);
    }

    #[test]
    fn the_crowd_of_particles_stays_bounded() {
        let mut particles = Particles::default();
        for _ in 0..PARTICLE_COUNT_MAX * 2 {
            particles.spawn(Particle::new(
                Glyph::Dot,
                Rgba::rgb(255, 255, 255),
                Anchor::World,
                (0.0, 0.0),
                1.0,
            ));
        }

        assert_eq!(particles.shown().count(), PARTICLE_COUNT_MAX);
    }
}
