//! The shown tab's glow, after the MUX-0463 design: a soft light in its project's color, the run's
//! underline color, or soft white for a tab outside every project and the Settings tab, rising
//! from the tab's bottom edge, just above its underline, toward its top within its rounded shape.
//! The strip draws it beneath the tab's content and CSS fills, so a tab's agent mark tints lie
//! over it.
//!
//! A tab gaining focus has its glow climb in over [`RISE_DURATION`] on [`ease_out_cubic`], then
//! rest; the tab losing focus lets its glow sink and fade over [`FADE_DURATION`], and a glow that
//! turns back does so from where it stands. While the window is in the background every glow dims
//! to the share [`TabGlowLook::backdrop_alpha_share`] keeps, and rises again once the window is
//! active. An instant clock settles everything at once.

use std::time::Duration;

use gtk4::{gdk, graphene, gsk, prelude::*};

use super::tab_motion::MotionClock;
use crate::motion::{CLOSE_DURATION, FrameTime, ease_out_cubic};

/// How long a glow takes to climb in from nothing, and to rise again from the background's trace.
const RISE_DURATION: Duration = Duration::from_millis(400);
/// How long a glow takes to fade out from its full strength, or to dim to the background's trace.
const FADE_DURATION: Duration = CLOSE_DURATION;
/// The tab's corner radius, as `.tab`'s `border-radius` in style.css draws it.
const TAB_RADIUS_PX: f32 = 7.0;
/// Where the glow's falloff is sampled, from the tab's bottom edge (0) to the glow's reach (1).
const FALLOFF_OFFSETS: [f32; 6] = [0.0, 0.12, 0.28, 0.48, 0.72, 1.0];
/// Below this opacity a glow draws nothing.
const ALPHA_VISIBLE_MIN: f32 = 1.0 / 255.0;

/// How strongly the shown tab glows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TabGlowLook {
    /// The glow's opacity at the tab's bottom edge, in its project's color.
    pub(crate) project_alpha: f32,
    /// The same for the soft white glow of a tab outside every project and the Settings tab.
    pub(crate) neutral_alpha: f32,
    /// How far up the tab the glow reaches before it fades out, as a share of the tab's height.
    pub(crate) reach_share: f32,
    /// The share of its opacity a glow keeps while the window is in the background.
    pub(crate) backdrop_alpha_share: f32,
}

impl TabGlowLook {
    /// The look the windows draw.
    pub(crate) const WINDOW: Self = Self {
        project_alpha: 0.42,
        neutral_alpha: 0.2,
        reach_share: 0.85,
        backdrop_alpha_share: 0.35,
    };

    /// What a tab glowing in `color` draws at `level` of its glow while the window stands at
    /// `window_level`, from the background (0) to active (1); `None` where it would not show.
    pub(super) fn paint(
        self,
        color: GlowColor,
        level: f64,
        window_level: f64,
    ) -> Option<GlowPaint> {
        let (rgb, alpha_max) = match color {
            GlowColor::Project(rgb) => (rgb, self.project_alpha),
            GlowColor::Neutral => ([u8::MAX; 3], self.neutral_alpha),
        };
        #[expect(
            clippy::cast_possible_truncation,
            reason = "levels from 0 to 1 lose nothing visible as f32"
        )]
        let (level, window_level) = (level as f32, window_level as f32);
        let window = self.backdrop_alpha_share + (1.0 - self.backdrop_alpha_share) * window_level;
        let alpha = alpha_max * level * window;
        let reach_share = (self.reach_share * level).min(1.0);
        (alpha >= ALPHA_VISIBLE_MIN && reach_share > 0.0).then_some(GlowPaint {
            rgb,
            alpha,
            reach_share,
        })
    }
}

impl Default for TabGlowLook {
    fn default() -> Self {
        Self::WINDOW
    }
}

/// What color a tab glows in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GlowColor {
    /// Its project's underline color.
    Project([u8; 3]),
    /// Soft white, for a tab outside every project and the Settings tab.
    Neutral,
}

/// The glow one tab draws: its color, its opacity at the tab's bottom edge, and how far up the
/// tab it reaches, as a share of the tab's height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GlowPaint {
    rgb: [u8; 3],
    alpha: f32,
    reach_share: f32,
}

impl GlowPaint {
    /// Draws the glow within `bounds`, the tab's box, rising from its bottom edge and clipped to
    /// its rounded corners.
    pub(super) fn snapshot(self, snapshot: &gtk4::Snapshot, bounds: &graphene::Rect) {
        let height = bounds.height() * self.reach_share;
        if height < 0.5 || bounds.width() < 0.5 {
            return;
        }
        let bottom = bounds.y() + bounds.height();
        let top = bottom - height;
        let [red, green, blue] = self.rgb.map(|channel| f32::from(channel) / 255.0);
        let stops = FALLOFF_OFFSETS.map(|offset| {
            gsk::ColorStop::new(
                offset,
                gdk::RGBA::new(red, green, blue, self.alpha * falloff(offset)),
            )
        });
        let radius = TAB_RADIUS_PX
            .min(bounds.width() / 2.0)
            .min(bounds.height() / 2.0);
        snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(*bounds, radius));
        snapshot.append_linear_gradient(
            &graphene::Rect::new(bounds.x(), top, bounds.width(), height),
            &graphene::Point::new(bounds.x(), bottom),
            &graphene::Point::new(bounds.x(), top),
            &stops,
        );
        snapshot.pop();
    }
}

/// The share of its opacity the glow keeps `offset` of the way up its reach: strongest at the
/// tab's bottom edge, easing out to nothing.
fn falloff(offset: f32) -> f32 {
    (1.0 - offset).powi(2)
}

/// A level from 0 to 1 easing from `from` toward `to` over `duration` from `started`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ramp {
    from: f64,
    to: f64,
    started: FrameTime,
    duration: Duration,
}

impl Ramp {
    const fn resting(level: f64) -> Self {
        Self {
            from: level,
            to: level,
            started: FrameTime::from_us(0),
            duration: Duration::ZERO,
        }
    }

    fn level(self, now: FrameTime) -> f64 {
        let progress = now.progress_since(self.started, self.duration);
        self.from + (self.to - self.from) * ease_out_cubic(progress)
    }

    fn is_moving(self, now: FrameTime) -> bool {
        now.progress_since(self.started, self.duration) < 1.0
    }

    /// Turns toward `to` from where the level stands, over the share of a whole rise or fade the
    /// way left takes; an instant clock rests there at once.
    fn toward(self, to: f64, clock: MotionClock) -> Self {
        let MotionClock::Animated(now) = clock else {
            return Self::resting(to);
        };
        if (self.to - to).abs() < f64::EPSILON {
            return self;
        }
        let from = self.level(now);
        let whole = if to > from {
            RISE_DURATION
        } else {
            FADE_DURATION
        };
        Self {
            from,
            to,
            started: now,
            duration: whole.mul_f64((to - from).abs().min(1.0)),
        }
    }
}

/// The glows of a row's tabs: the focused tab's rising or resting, others fading, and how the
/// window's activity dims them all. Keys are unique.
#[derive(Debug)]
pub(super) struct TabGlows<K> {
    focused: Option<K>,
    /// Each tab whose glow shows, the focused one among them; a glow that faded out leaves.
    tabs: Vec<(K, Ramp)>,
    /// How active the window stands, from in the background (0) to active (1).
    window: Ramp,
}

impl<K> Default for TabGlows<K> {
    fn default() -> Self {
        Self {
            focused: None,
            tabs: Vec::new(),
            window: Ramp::resting(1.0),
        }
    }
}

impl<K: Clone + PartialEq> TabGlows<K> {
    /// Glows the tab with `key`, or none, and fades every other glow; returns whether a glow
    /// changed its heading. On an instant clock everything rests at once.
    pub(super) fn focus(&mut self, key: Option<&K>, clock: MotionClock) -> bool {
        if self.focused.as_ref() == key && clock != MotionClock::Instant {
            return false;
        }
        let before = (self.focused.clone(), self.tabs.clone());
        self.focused = key.cloned();
        for (tab, ramp) in &mut self.tabs {
            let to = if Some(&*tab) == key { 1.0 } else { 0.0 };
            *ramp = ramp.toward(to, clock);
        }
        if let Some(key) = key
            && !self.tabs.iter().any(|(tab, _)| tab == key)
        {
            self.tabs
                .push((key.clone(), Ramp::resting(0.0).toward(1.0, clock)));
        }
        if clock == MotionClock::Instant {
            self.advance(FrameTime::SETTLED);
        }
        (self.focused.as_ref(), &self.tabs) != (before.0.as_ref(), &before.1)
    }

    /// Dims the glows while the window is in the background and raises them once it is active;
    /// returns whether that changed their heading.
    pub(super) fn follow_window(&mut self, active: bool, clock: MotionClock) -> bool {
        let to = if active { 1.0 } else { 0.0 };
        let window = self.window.toward(to, clock);
        let changed = window != self.window;
        self.window = window;
        changed
    }

    /// How far the glow of the tab with `key` stands at `now`, from nothing to whole, if it has
    /// one.
    pub(super) fn level(&self, key: &K, now: FrameTime) -> Option<f64> {
        self.tabs
            .iter()
            .find(|(tab, _)| tab == key)
            .map(|(_, ramp)| ramp.level(now))
    }

    /// How active the window stands at `now`, from in the background (0) to active (1).
    pub(super) fn window_level(&self, now: FrameTime) -> f64 {
        self.window.level(now)
    }

    pub(super) fn is_moving(&self, now: FrameTime) -> bool {
        self.window.is_moving(now) || self.tabs.iter().any(|(_, ramp)| ramp.is_moving(now))
    }

    /// Lets go of the glows that faded out by `now`.
    pub(super) fn advance(&mut self, now: FrameTime) {
        let focused = self.focused.as_ref();
        self.tabs
            .retain(|(tab, ramp)| Some(tab) == focused || ramp.is_moving(now));
    }

    /// Lets go of the glows of tabs that left the row.
    pub(super) fn forget(&mut self, keys: &[K]) {
        self.tabs.retain(|(tab, _)| !keys.contains(tab));
        if self.focused.as_ref().is_some_and(|key| keys.contains(key)) {
            self.focused = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[expect(clippy::cast_possible_truncation, reason = "a fraction of a second")]
    const RISE_US: i64 = RISE_DURATION.as_micros() as i64;
    #[expect(clippy::cast_possible_truncation, reason = "a fraction of a second")]
    const FADE_US: i64 = FADE_DURATION.as_micros() as i64;

    fn at(time_us: i64) -> MotionClock {
        MotionClock::Animated(FrameTime::from_us(time_us))
    }

    /// Each glowing tab's key and level rounded to thousandths at `time_us`.
    fn levels(glows: &TabGlows<&'static str>, time_us: i64) -> Vec<(&'static str, f64)> {
        glows
            .tabs
            .iter()
            .map(|(key, _)| {
                let level = glows.level(key, FrameTime::from_us(time_us)).unwrap();
                (*key, (level * 1000.0).round() / 1000.0)
            })
            .collect()
    }

    /// Glows that rest on `key`.
    fn resting_on(key: &'static str) -> TabGlows<&'static str> {
        let mut glows = TabGlows::default();
        glows.focus(Some(&key), MotionClock::Instant);
        glows
    }

    #[test]
    fn a_focused_tab_climbs_in_on_the_rise_curve_then_rests() {
        let mut glows = resting_on("a");
        assert!(glows.focus(Some(&"b"), at(0)));
        assert_eq!(levels(&glows, 0), [("a", 1.0), ("b", 0.0)]);
        assert_eq!(levels(&glows, RISE_US / 10)[1], ("b", 0.271));
        assert_eq!(levels(&glows, RISE_US / 2)[1], ("b", 0.875));
        assert!(glows.is_moving(FrameTime::from_us(RISE_US - 1)));
        assert!(!glows.is_moving(FrameTime::from_us(RISE_US)));
        glows.advance(FrameTime::from_us(RISE_US));
        assert_eq!(levels(&glows, RISE_US), [("b", 1.0)]);
        assert!(!glows.focus(Some(&"b"), at(RISE_US + 1)));
    }

    #[test]
    fn the_tab_losing_focus_fades_quicker_than_a_glow_climbs() {
        let mut glows = resting_on("a");
        glows.focus(Some(&"b"), at(0));
        const { assert!(FADE_US < RISE_US) };
        assert_eq!(levels(&glows, FADE_US / 2)[0], ("a", 0.125));
        glows.advance(FrameTime::from_us(FADE_US - 1));
        assert_eq!(glows.tabs.len(), 2);
        glows.advance(FrameTime::from_us(FADE_US));
        assert_eq!(glows.tabs.len(), 1);
        assert_eq!(glows.level(&"a", FrameTime::from_us(FADE_US)), None);
    }

    #[test]
    fn a_glow_turning_back_starts_from_where_it_stands() {
        let mut glows = resting_on("a");
        glows.focus(Some(&"b"), at(0));
        let faded = levels(&glows, FADE_US / 4)[0].1;
        glows.focus(Some(&"a"), at(FADE_US / 4));
        assert_eq!(levels(&glows, FADE_US / 4)[0], ("a", faded));
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_precision_loss,
            reason = "a fraction of a second in microseconds"
        )]
        let back_us = FADE_US / 4 + (RISE_US as f64 * (1.0 - faded)).round() as i64;
        assert!(glows.is_moving(FrameTime::from_us(back_us - 1000)));
        assert_eq!(levels(&glows, back_us)[0], ("a", 1.0));
    }

    #[test]
    fn an_instant_clock_and_no_focus_settle_at_once() {
        let mut glows = resting_on("a");
        glows.focus(Some(&"b"), at(0));
        assert!(glows.focus(Some(&"c"), MotionClock::Instant));
        assert_eq!(levels(&glows, 0), [("c", 1.0)]);
        assert!(!glows.is_moving(FrameTime::from_us(0)));
        glows.focus(None, at(0));
        glows.advance(FrameTime::from_us(FADE_US));
        assert_eq!(levels(&glows, FADE_US), []);
    }

    #[test]
    fn the_background_dims_every_glow_and_activity_raises_them_again() {
        let mut glows = resting_on("a");
        assert!(!glows.follow_window(true, at(0)));
        assert!(glows.follow_window(false, at(0)));
        assert!(!glows.follow_window(false, at(1000)));
        assert!(glows.is_moving(FrameTime::from_us(FADE_US - 1)));
        assert!((glows.window_level(FrameTime::from_us(FADE_US))).abs() < f64::EPSILON);
        assert!(glows.follow_window(true, at(FADE_US)));
        assert!(glows.window_level(FrameTime::from_us(FADE_US + RISE_US / 2)) > 0.8);
        glows.follow_window(false, MotionClock::Instant);
        assert!(!glows.is_moving(FrameTime::from_us(0)));
    }

    #[test]
    fn tabs_leaving_the_row_take_their_glow() {
        let mut glows = resting_on("a");
        glows.focus(Some(&"b"), at(0));
        glows.forget(&["a", "b"]);
        assert_eq!(levels(&glows, 0), []);
        assert!(glows.focus(Some(&"b"), MotionClock::Instant));
    }

    #[test]
    fn the_paint_scales_with_the_glow_and_the_window() {
        let look = TabGlowLook {
            project_alpha: 0.4,
            neutral_alpha: 0.2,
            reach_share: 0.8,
            backdrop_alpha_share: 0.25,
        };
        let project = GlowColor::Project([10, 20, 30]);
        assert_eq!(
            look.paint(project, 1.0, 1.0),
            Some(GlowPaint {
                rgb: [10, 20, 30],
                alpha: 0.4,
                reach_share: 0.8
            })
        );
        assert_eq!(
            look.paint(GlowColor::Neutral, 0.5, 1.0),
            Some(GlowPaint {
                rgb: [255; 3],
                alpha: 0.1,
                reach_share: 0.4
            })
        );
        assert_eq!(
            look.paint(project, 1.0, 0.0),
            Some(GlowPaint {
                rgb: [10, 20, 30],
                alpha: 0.1,
                reach_share: 0.8
            })
        );
        assert_eq!(look.paint(project, 0.0, 1.0), None);
        let off = TabGlowLook {
            project_alpha: 0.0,
            neutral_alpha: 0.0,
            ..look
        };
        assert_eq!(off.paint(project, 1.0, 1.0), None);
    }

    #[test]
    fn the_glow_is_strongest_at_the_bottom_edge_and_fades_to_nothing() {
        assert!((falloff(FALLOFF_OFFSETS[0]) - 1.0).abs() < f32::EPSILON);
        assert!(falloff(FALLOFF_OFFSETS[5]).abs() < f32::EPSILON);
        assert!(
            FALLOFF_OFFSETS
                .windows(2)
                .all(|pair| falloff(pair[0]) > falloff(pair[1]))
        );
    }
}
