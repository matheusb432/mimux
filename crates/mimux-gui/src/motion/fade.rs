//! A strength that fades with a surface, such as the glass beneath a panel, a card, or the Agents
//! column, or how far a surface stands open: [`Fade`] says where it stands over time, and
//! [`FadeDriver`] moves it on a widget's frame clock, telling its owner at each frame.

use std::{cell::Cell, rc::Rc, time::Duration};

use gtk4::{glib, prelude::*};

use super::{FrameTime, ease_out_cubic};

/// How a fade moves along its duration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Easing {
    /// [`ease_out_cubic`], which the glass fades follow.
    OutCubic,
    /// CSS `ease-out`, `cubic-bezier(0, 0, 0.58, 1)`.
    CssEaseOut,
    /// CSS `ease-in`, `cubic-bezier(0.42, 0, 1, 1)`.
    CssEaseIn,
}

impl Easing {
    fn eased(self, progress: f64) -> f64 {
        match self {
            Self::OutCubic => ease_out_cubic(progress),
            Self::CssEaseOut => css_ease_out(progress),
            Self::CssEaseIn => 1.0 - css_ease_out(1.0 - progress),
        }
    }
}

/// CSS `ease-out` at `progress`: the y of `cubic-bezier(0, 0, 0.58, 1)` where its x is `progress`.
fn css_ease_out(progress: f64) -> f64 {
    const X1: f64 = 0.0;
    const X2: f64 = 0.58;
    const Y1: f64 = 0.0;
    const Y2: f64 = 1.0;
    const STEPS_MAX: u32 = 32;
    let bezier = |p1: f64, p2: f64, t: f64| {
        let rest = 1.0 - t;
        3.0 * rest * rest * t * p1 + 3.0 * rest * t * t * p2 + t * t * t
    };
    if progress <= 0.0 {
        return 0.0;
    }
    if progress >= 1.0 {
        return 1.0;
    }
    // x grows with t on [0, 1], so halving finds the t whose x is progress.
    let (mut low, mut high) = (0.0_f64, 1.0_f64);
    for _ in 0..STEPS_MAX {
        let middle = f64::midpoint(low, high);
        if bezier(X1, X2, middle) < progress {
            low = middle;
        } else {
            high = middle;
        }
    }
    bezier(Y1, Y2, f64::midpoint(low, high))
}

/// A strength over time: it fades toward a target from where it stood, along its [`Easing`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fade {
    from: f32,
    to: f32,
    started: FrameTime,
    duration: Duration,
    easing: Easing,
}

impl Fade {
    pub(crate) const HIDDEN: Self = Self::settled(0.0);

    pub(crate) const fn settled(strength: f32) -> Self {
        Self {
            from: strength,
            to: strength,
            started: FrameTime::from_us(0),
            duration: Duration::ZERO,
            easing: Easing::OutCubic,
        }
    }

    /// A fade to `to` over `duration` from where this one stands at `now`, along `easing`.
    pub(crate) fn toward_eased(
        self,
        to: f32,
        now: FrameTime,
        duration: Duration,
        easing: Easing,
    ) -> Self {
        Self {
            from: self.strength_at(now),
            to,
            started: now,
            duration,
            easing,
        }
    }

    pub(crate) fn strength_at(self, now: FrameTime) -> f32 {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the eased progress lies between 0 and 1"
        )]
        let eased = self
            .easing
            .eased(now.progress_since(self.started, self.duration)) as f32;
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
        self.fade_eased(widget, strength, duration, Easing::OutCubic, frame)
    }

    /// [`Self::fade`] along `easing`.
    pub(crate) fn fade_eased(
        &self,
        widget: &impl IsA<gtk4::Widget>,
        strength: f32,
        duration: Duration,
        easing: Easing,
        frame: impl Fn(FrameTime) + 'static,
    ) -> bool {
        let Some(now) = FrameTime::animating(widget) else {
            self.settle(strength);
            return false;
        };
        let fade = self
            .fade
            .get()
            .toward_eased(strength, now, duration, easing);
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
        let opening =
            Fade::HIDDEN.toward_eased(1.0, at(1_000), Duration::from_millis(160), Easing::OutCubic);
        assert_eq!(opening.strength_at(at(1_000)), 0.0);
        assert!(opening.strength_at(at(81_000)) > 0.5);
        assert!(!opening.ended_at(at(160_999)));
        assert_eq!(opening.strength_at(at(161_000)), 1.0);
        assert!(opening.ended_at(at(161_000)));
        let closing = opening.toward_eased(
            0.0,
            at(41_000),
            Duration::from_millis(120),
            Easing::OutCubic,
        );
        let turned = opening.strength_at(at(41_000));
        assert_eq!(closing.strength_at(at(41_000)), turned);
        assert_eq!(closing.strength_at(at(161_000)), 0.0);
    }

    #[test]
    fn css_easings_match_the_browsers_curves() {
        let ease_out = |progress| Easing::CssEaseOut.eased(progress);
        let ease_in = |progress| Easing::CssEaseIn.eased(progress);
        assert_eq!((ease_out(0.0), ease_out(1.0)), (0.0, 1.0));
        assert!((ease_out(0.5) - 0.684_643).abs() < 1e-5);
        assert!((ease_out(0.25) - 0.378_138).abs() < 1e-5);
        assert!((ease_in(0.5) - 0.315_357).abs() < 1e-5);
        assert_eq!((ease_in(0.0), ease_in(1.0)), (0.0, 1.0));
    }

    #[test]
    fn a_fade_without_duration_ends_at_once_and_a_settled_time_stands_at_the_end() {
        let fade = Fade::HIDDEN.toward_eased(1.0, at(1_000), Duration::ZERO, Easing::OutCubic);
        assert_eq!(fade.strength_at(at(1_000)), 1.0);
        assert!(fade.ended_at(at(1_000)));
        assert_eq!(Fade::settled(1.0).strength_at(at(0)), 1.0);
        let opening =
            Fade::HIDDEN.toward_eased(1.0, at(1_000), Duration::from_millis(160), Easing::OutCubic);
        assert_eq!(opening.strength_at(FrameTime::SETTLED), 1.0);
    }
}
