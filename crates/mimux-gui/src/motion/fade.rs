//! A strength that fades with a surface, such as the glass beneath a panel, a card, or the Agents
//! column: [`Fade`] says where it stands over time, and [`FadeDriver`] moves it on a widget's
//! frame clock, telling its owner at each frame.

use std::{cell::Cell, rc::Rc, time::Duration};

use gtk4::{glib, prelude::*};

use super::{FrameTime, ease_out_cubic};

/// A strength over time: it fades toward a target from where it stood, along
/// [`ease_out_cubic`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fade {
    from: f32,
    to: f32,
    started: FrameTime,
    duration: Duration,
}

impl Fade {
    pub(crate) const HIDDEN: Self = Self::settled(0.0);

    pub(crate) const fn settled(strength: f32) -> Self {
        Self {
            from: strength,
            to: strength,
            started: FrameTime::from_us(0),
            duration: Duration::ZERO,
        }
    }

    /// A fade to `to` over `duration` from where this one stands at `now`.
    pub(crate) fn toward(self, to: f32, now: FrameTime, duration: Duration) -> Self {
        Self {
            from: self.strength_at(now),
            to,
            started: now,
            duration,
        }
    }

    pub(crate) fn strength_at(self, now: FrameTime) -> f32 {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the eased progress lies between 0 and 1"
        )]
        let eased = ease_out_cubic(now.progress_since(self.started, self.duration)) as f32;
        (self.to - self.from).mul_add(eased, self.from)
    }

    pub(crate) fn ended_at(self, now: FrameTime) -> bool {
        now.progress_since(self.started, self.duration) >= 1.0
    }
}

/// Moves a [`Fade`] on a widget's frame clock; clones share it.
#[derive(Clone, Debug)]
pub(crate) struct FadeDriver {
    fade: Rc<Cell<Fade>>,
}

impl FadeDriver {
    pub(crate) fn hidden() -> Self {
        Self {
            fade: Rc::new(Cell::new(Fade::HIDDEN)),
        }
    }

    /// Fades toward `strength` over `duration` from where the fade stands, calling `frame` with
    /// the time of each of `widget`'s frames until the fade ends or a later one takes over.
    /// Returns `false` when `widget` draws no motion: the strength then settles at once and no
    /// frame follows, so the owner tells it itself.
    pub(crate) fn fade(
        &self,
        widget: &impl IsA<gtk4::Widget>,
        strength: f32,
        duration: Duration,
        frame: impl Fn(FrameTime) + 'static,
    ) -> bool {
        let Some(now) = FrameTime::animating(widget) else {
            self.settle(strength);
            return false;
        };
        let fade = self.fade.get().toward(strength, now, duration);
        self.fade.set(fade);
        let current = Rc::clone(&self.fade);
        widget.add_tick_callback(move |_, clock| {
            if current.get() != fade {
                // A later fade took over.
                return glib::ControlFlow::Break;
            }
            let now = FrameTime::from_us(clock.frame_time());
            frame(now);
            if fade.ended_at(now) {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
        true
    }

    /// Sets the strength at once, ending any fade.
    pub(crate) fn settle(&self, strength: f32) {
        self.fade.set(Fade::settled(strength));
    }

    pub(crate) fn strength_at(&self, now: FrameTime) -> f32 {
        self.fade.get().strength_at(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(time_us: i64) -> FrameTime {
        FrameTime::from_us(time_us)
    }

    #[test]
    fn a_fade_moves_toward_its_target_and_turns_back_from_where_it_stands() {
        let opening = Fade::HIDDEN.toward(1.0, at(1_000), Duration::from_millis(160));
        assert_eq!(opening.strength_at(at(1_000)), 0.0);
        assert!(opening.strength_at(at(81_000)) > 0.5);
        assert!(!opening.ended_at(at(160_999)));
        assert_eq!(opening.strength_at(at(161_000)), 1.0);
        assert!(opening.ended_at(at(161_000)));
        let closing = opening.toward(0.0, at(41_000), Duration::from_millis(120));
        let turned = opening.strength_at(at(41_000));
        assert_eq!(closing.strength_at(at(41_000)), turned);
        assert_eq!(closing.strength_at(at(161_000)), 0.0);
    }

    #[test]
    fn a_fade_without_duration_ends_at_once_and_a_settled_time_stands_at_the_end() {
        let fade = Fade::HIDDEN.toward(1.0, at(1_000), Duration::ZERO);
        assert_eq!(fade.strength_at(at(1_000)), 1.0);
        assert!(fade.ended_at(at(1_000)));
        assert_eq!(Fade::settled(1.0).strength_at(at(0)), 1.0);
        let opening = Fade::HIDDEN.toward(1.0, at(1_000), Duration::from_millis(160));
        assert_eq!(opening.strength_at(FrameTime::SETTLED), 1.0);
    }
}
