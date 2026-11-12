//! How far each tab stands in the row over time, after the MUX-0318 defaults: a tab that comes
//! grows from nothing to its share and one that goes shrinks back to nothing, both on
//! [`ease_out_cubic`] and over [`motion`](crate::motion)'s durations, so tabs close quicker than
//! they open. A tab that comes back while it leaves turns back from where it stands.
//!
//! A batch of tabs coming or going together, such as a window restoring its tabs or a profile
//! switch replacing them, the row's first tabs, and a row that draws no motion change at once.

use std::time::Duration;

use crate::motion::{CLOSE_DURATION, FrameTime, OPEN_DURATION, ease_out_cubic};

/// At most this many tabs leave at once; one more ends the leaving tab that would end first.
const LEAVING_TABS_MAX: usize = 8;

/// How much of its share of the row a tab takes, from none to all of it.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub(super) struct Presence(f64);

impl Presence {
    pub(super) const GONE: Self = Self(0.0);
    pub(super) const SHOWN: Self = Self(1.0);

    /// Clamps `fraction` into a presence; NaN is gone.
    pub(super) fn new(fraction: f64) -> Self {
        if fraction.is_nan() {
            return Self::GONE;
        }
        Self(fraction.clamp(0.0, 1.0))
    }

    pub(super) const fn get(self) -> f64 {
        self.0
    }
}

/// When the row's changes take effect.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MotionClock {
    /// At once, as GNOME's reduce-animations setting or a hidden row asks.
    Instant,
    /// Moving from the frame clock's current time.
    Animated(FrameTime),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Heading {
    Shown,
    Gone,
}

impl Heading {
    const fn presence(self) -> Presence {
        match self {
            Self::Shown => Presence::SHOWN,
            Self::Gone => Presence::GONE,
        }
    }
}

/// A move from `from` toward a heading's presence, eased over `duration` from `started`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Glide {
    from: Presence,
    started: FrameTime,
    duration: Duration,
}

impl Glide {
    /// A glide from `from` toward `heading` starting `now`, its duration shortened by the part of
    /// the way already behind it.
    fn toward(heading: Heading, from: Presence, now: FrameTime) -> Self {
        let (full, remaining) = match heading {
            Heading::Shown => (OPEN_DURATION, 1.0 - from.get()),
            Heading::Gone => (CLOSE_DURATION, from.get()),
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_precision_loss,
            clippy::cast_sign_loss,
            reason = "a fraction of a duration of at most a second, in microseconds"
        )]
        let duration_us = (full.as_micros() as f64 * remaining).round() as u64;
        Self {
            from,
            started: now,
            duration: Duration::from_micros(duration_us),
        }
    }

    fn progress(self, now: FrameTime) -> f64 {
        now.progress_since(self.started, self.duration)
    }

    fn presence(self, heading: Heading, now: FrameTime) -> Presence {
        let from = self.from.get();
        let to = heading.presence().get();
        Presence::new(from + (to - from) * ease_out_cubic(self.progress(now)))
    }
}

/// Where a tab stands: settled in its share, or on its way in or out.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TabPresence {
    Shown,
    Moving { heading: Heading, glide: Glide },
}

impl TabPresence {
    fn at(self, now: FrameTime) -> Presence {
        match self {
            Self::Shown => Presence::SHOWN,
            Self::Moving { heading, glide } => glide.presence(heading, now),
        }
    }

    const fn is_leaving(self) -> bool {
        matches!(
            self,
            Self::Moving {
                heading: Heading::Gone,
                ..
            }
        )
    }

    /// Turns toward `heading` from where the tab stands `now`.
    fn turn(self, heading: Heading, now: FrameTime) -> Self {
        Self::Moving {
            heading,
            glide: Glide::toward(heading, self.at(now), now),
        }
    }

    /// The heading a moving tab reached by `now`, if its glide ended.
    fn reached(self, now: FrameTime) -> Option<Heading> {
        match self {
            Self::Moving { heading, glide } if glide.progress(now) >= 1.0 => Some(heading),
            Self::Moving { .. } | Self::Shown => None,
        }
    }
}

#[derive(Clone, Debug)]
struct RowTab<K> {
    key: K,
    presence: TabPresence,
}

/// One tab of the row as it stands at a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct StandingTab<'a, K> {
    pub(super) key: &'a K,
    pub(super) presence: Presence,
    pub(super) leaving: bool,
}

/// What following the row's tabs changed.
#[derive(Debug, PartialEq)]
pub(super) struct RowChange<K> {
    /// Tabs that left the row, which their widgets leave too; none of them is in the row.
    pub(super) reaped: Vec<K>,
    /// Whether the row's tabs, their order, or where they stand changed.
    pub(super) changed: bool,
}

impl<K> Default for RowChange<K> {
    fn default() -> Self {
        Self {
            reaped: Vec::new(),
            changed: false,
        }
    }
}

/// The row's tabs in order, those leaving among them, and where each stands. Keys are unique.
#[derive(Debug)]
pub(super) struct TabMotions<K> {
    tabs: Vec<RowTab<K>>,
    /// Whether the row ever showed a tab, so that the window's first tabs show at once.
    shown_any: bool,
}

impl<K> Default for TabMotions<K> {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            shown_any: false,
        }
    }
}

impl<K: Clone + PartialEq> TabMotions<K> {
    /// Follows the row's tabs, `keys` in order. A new key grows in, a missing one shrinks out
    /// where it stood, before the next tab that stays, and a leaving key that returns turns back.
    /// Everything settles at once on an instant clock, for the row's first tabs, and for more
    /// than one tab added or removed together.
    pub(super) fn follow(&mut self, keys: &[K], clock: MotionClock) -> RowChange<K> {
        let mut change = match clock {
            MotionClock::Animated(now) => self.advance(now),
            MotionClock::Instant => RowChange::default(),
        };
        let unchanged = self
            .tabs
            .iter()
            .filter(|tab| !tab.presence.is_leaving())
            .map(|tab| &tab.key)
            .eq(keys);
        if unchanged && (clock != MotionClock::Instant || !self.is_moving()) {
            return change;
        }
        let added = keys
            .iter()
            .filter(|key| !self.tabs.iter().any(|tab| tab.key == **key))
            .count();
        let removed = self
            .tabs
            .iter()
            .filter(|tab| !tab.presence.is_leaving() && !keys.contains(&tab.key))
            .count();
        let now = match clock {
            MotionClock::Animated(now) if self.shown_any && added <= 1 && removed <= 1 => Some(now),
            MotionClock::Animated(_) | MotionClock::Instant => None,
        };
        change.reaped.extend(self.merge(keys, now));
        change.reaped.extend(self.cap_leaving());
        // A tab whose close ended this frame and that comes back grows in anew, keeping its
        // widget.
        change.reaped.retain(|key| !keys.contains(key));
        self.shown_any |= !keys.is_empty();
        change.changed = true;
        change
    }

    /// Settles the tabs whose glides ended by `now` and reaps those that left.
    pub(super) fn advance(&mut self, now: FrameTime) -> RowChange<K> {
        let moving = self.is_moving();
        let mut change = RowChange::default();
        for mut tab in std::mem::take(&mut self.tabs) {
            match tab.presence.reached(now) {
                Some(Heading::Gone) => change.reaped.push(tab.key),
                Some(Heading::Shown) => {
                    tab.presence = TabPresence::Shown;
                    self.tabs.push(tab);
                }
                None => self.tabs.push(tab),
            }
        }
        // A tab that settled this frame still moved since the last one.
        change.changed = moving;
        change
    }

    pub(super) fn is_moving(&self) -> bool {
        self.tabs
            .iter()
            .any(|tab| matches!(tab.presence, TabPresence::Moving { .. }))
    }

    /// The row's tabs in order as they stand at `now`.
    pub(super) fn standing(&self, now: FrameTime) -> impl Iterator<Item = StandingTab<'_, K>> {
        self.tabs.iter().map(move |tab| StandingTab {
            key: &tab.key,
            presence: tab.presence.at(now),
            leaving: tab.presence.is_leaving(),
        })
    }

    /// Replaces the row's tabs with `keys`, each tab leaving just before the next tab that stood
    /// after it and stays, or at the end, and returns the tabs reaped. Moving from `now`, tabs
    /// turn toward their new headings from where they stand; without it, everything settles.
    fn merge(&mut self, keys: &[K], now: Option<FrameTime>) -> Vec<K> {
        let mut reaped = Vec::new();
        let mut staying: Vec<Option<RowTab<K>>> = vec![None; keys.len()];
        let mut leaving_before: Vec<Vec<RowTab<K>>> = vec![Vec::new(); keys.len()];
        let mut leaving = Vec::new();
        for mut tab in self.tabs.drain(..) {
            let Some(index) = keys.iter().position(|key| *key == tab.key) else {
                match now {
                    Some(_) if tab.presence.is_leaving() => leaving.push(tab),
                    Some(now) => leaving.push(RowTab {
                        presence: tab.presence.turn(Heading::Gone, now),
                        ..tab
                    }),
                    None => reaped.push(tab.key),
                }
                continue;
            };
            tab.presence = match now {
                Some(now) if tab.presence.is_leaving() => tab.presence.turn(Heading::Shown, now),
                Some(_) => tab.presence,
                None => TabPresence::Shown,
            };
            staying[index] = Some(tab);
            leaving_before[index] = std::mem::take(&mut leaving);
        }
        let mut merged = Vec::with_capacity(keys.len() + leaving.len());
        for ((key, tab), before) in keys.iter().zip(staying).zip(leaving_before) {
            merged.extend(before);
            merged.push(tab.unwrap_or_else(|| RowTab {
                key: key.clone(),
                presence: match now {
                    Some(now) => TabPresence::Moving {
                        heading: Heading::Shown,
                        glide: Glide::toward(Heading::Shown, Presence::GONE, now),
                    },
                    None => TabPresence::Shown,
                },
            }));
        }
        merged.extend(leaving);
        self.tabs = merged;
        reaped
    }

    /// Reaps the leaving tabs that would end first beyond [`LEAVING_TABS_MAX`].
    fn cap_leaving(&mut self) -> Vec<K> {
        let mut reaped = Vec::new();
        while self
            .tabs
            .iter()
            .filter(|tab| tab.presence.is_leaving())
            .count()
            > LEAVING_TABS_MAX
        {
            let earliest = self
                .tabs
                .iter()
                .enumerate()
                .filter_map(|(index, tab)| match tab.presence {
                    TabPresence::Moving {
                        heading: Heading::Gone,
                        glide,
                    } => Some((index, glide.started.saturating_add(glide.duration))),
                    TabPresence::Moving { .. } | TabPresence::Shown => None,
                })
                .min_by_key(|&(_, ends)| ends)
                .map(|(index, _)| index);
            let Some(index) = earliest else {
                break;
            };
            reaped.push(self.tabs.remove(index).key);
        }
        reaped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[expect(clippy::cast_possible_truncation, reason = "a fraction of a second")]
    const OPEN_US: i64 = OPEN_DURATION.as_micros() as i64;
    #[expect(clippy::cast_possible_truncation, reason = "a fraction of a second")]
    const CLOSE_US: i64 = CLOSE_DURATION.as_micros() as i64;

    fn at(time_us: i64) -> MotionClock {
        MotionClock::Animated(FrameTime::from_us(time_us))
    }

    /// A row that showed `keys` and settled.
    fn shown(keys: &[&'static str]) -> TabMotions<&'static str> {
        let mut motions = TabMotions::default();
        motions.follow(keys, MotionClock::Instant);
        motions
    }

    /// Each tab's key, presence rounded to thousandths, and whether it leaves, at `time_us`.
    fn standing(
        motions: &TabMotions<&'static str>,
        time_us: i64,
    ) -> Vec<(&'static str, f64, bool)> {
        motions
            .standing(FrameTime::from_us(time_us))
            .map(|tab| {
                let presence = (tab.presence.get() * 1000.0).round() / 1000.0;
                (*tab.key, presence, tab.leaving)
            })
            .collect()
    }

    #[test]
    fn an_added_tab_grows_from_nothing_on_the_open_curve() {
        let mut motions = shown(&["a"]);
        let change = motions.follow(&["a", "b"], at(0));
        assert_eq!(
            change,
            RowChange {
                reaped: Vec::new(),
                changed: true
            }
        );
        assert_eq!(standing(&motions, 0)[1], ("b", 0.0, false));
        assert_eq!(standing(&motions, OPEN_US / 10)[1], ("b", 0.271, false));
        assert_eq!(standing(&motions, OPEN_US * 4 / 10)[1], ("b", 0.784, false));
        motions.advance(FrameTime::from_us(OPEN_US - 1));
        assert!(motions.is_moving());
        assert!(motions.advance(FrameTime::from_us(OPEN_US)).changed);
        assert!(!motions.is_moving());
        assert!(!motions.advance(FrameTime::from_us(OPEN_US + 1)).changed);
        assert_eq!(
            standing(&motions, OPEN_US),
            [("a", 1.0, false), ("b", 1.0, false)]
        );
    }

    #[test]
    fn a_removed_tab_shrinks_in_place_and_is_reaped_once_gone() {
        let mut motions = shown(&["a", "b", "c"]);
        motions.follow(&["a", "c"], at(0));
        assert_eq!(
            standing(&motions, CLOSE_US / 4),
            [("a", 1.0, false), ("b", 0.422, true), ("c", 1.0, false)]
        );
        let change = motions.advance(FrameTime::from_us(CLOSE_US - 1));
        assert_eq!(change.reaped, [""; 0]);
        let change = motions.advance(FrameTime::from_us(CLOSE_US));
        assert_eq!(change.reaped, ["b"]);
        assert_eq!(
            standing(&motions, CLOSE_US),
            [("a", 1.0, false), ("c", 1.0, false)]
        );
    }

    #[test]
    fn unchanged_tabs_keep_every_glide() {
        let mut motions = shown(&["a"]);
        motions.follow(&["a", "b"], at(0));
        let change = motions.follow(&["a", "b"], at(OPEN_US / 2));
        assert_eq!(
            change,
            RowChange {
                reaped: Vec::new(),
                changed: true
            }
        );
        assert_eq!(standing(&motions, OPEN_US / 2)[1], ("b", 0.875, false));
        let mut settled = shown(&["a"]);
        assert_eq!(settled.follow(&["a"], at(0)), RowChange::default());
    }

    #[test]
    fn first_tabs_batches_and_instant_clocks_settle_at_once() {
        let mut motions = TabMotions::default();
        motions.follow(&["a"], at(0));
        assert!(!motions.is_moving());
        motions.follow(&["a", "b", "c"], at(0));
        assert!(!motions.is_moving());
        motions.follow(&["a", "b"], at(0));
        assert!(motions.is_moving());
        let change = motions.follow(&["d", "e"], at(1000));
        assert_eq!(change.reaped, ["a", "b", "c"]);
        assert_eq!(
            standing(&motions, 1000),
            [("d", 1.0, false), ("e", 1.0, false)]
        );
        motions.follow(&["d", "e", "f"], at(2000));
        let change = motions.follow(&["d", "e"], MotionClock::Instant);
        assert_eq!(change.reaped, ["f"]);
        assert!(!motions.is_moving());
    }

    #[test]
    fn a_tab_returning_while_it_leaves_turns_back_from_where_it_stands() {
        let mut motions = shown(&["a", "b"]);
        motions.follow(&["a"], at(0));
        let leaving = standing(&motions, CLOSE_US / 4)[1].1;
        motions.follow(&["a", "b"], at(CLOSE_US / 4));
        assert_eq!(standing(&motions, CLOSE_US / 4)[1], ("b", leaving, false));
        let change = motions.advance(FrameTime::from_us(CLOSE_US));
        assert_eq!(change.reaped, [""; 0]);
        #[expect(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            reason = "a duration of a fraction of a second, in microseconds"
        )]
        let back_us = CLOSE_US / 4 + (OPEN_US as f64 * (1.0 - leaving)).round() as i64;
        motions.advance(FrameTime::from_us(back_us - 1000));
        assert!(motions.is_moving());
        motions.advance(FrameTime::from_us(back_us + 1000));
        assert_eq!(
            standing(&motions, back_us + 1000),
            [("a", 1.0, false), ("b", 1.0, false)]
        );
    }

    #[test]
    fn a_tab_returning_as_its_close_ends_stays_in_the_row_and_grows_in_again() {
        let mut motions = shown(&["a", "b"]);
        motions.follow(&["a"], at(0));
        let change = motions.follow(&["a", "b"], at(CLOSE_US));
        assert_eq!(
            change,
            RowChange {
                reaped: Vec::new(),
                changed: true
            }
        );
        assert_eq!(
            standing(&motions, CLOSE_US),
            [("a", 1.0, false), ("b", 0.0, false)]
        );
        assert!(motions.is_moving());
    }

    #[test]
    fn leaving_tabs_keep_their_place_before_their_next_surviving_neighbor() {
        let mut motions = shown(&["a", "b", "c", "d"]);
        motions.follow(&["a", "c", "d"], at(0));
        motions.follow(&["a", "d"], at(1000));
        let keys = |motions: &TabMotions<&'static str>| {
            standing(motions, 2000)
                .into_iter()
                .map(|(key, _, leaving)| (key, leaving))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            keys(&motions),
            [("a", false), ("b", true), ("c", true), ("d", false)]
        );
        motions.follow(&["d", "a"], at(2000));
        assert_eq!(
            keys(&motions),
            [("b", true), ("c", true), ("d", false), ("a", false)]
        );
        let mut motions = shown(&["a", "b"]);
        motions.follow(&["a"], at(0));
        motions.follow(&["a", "e"], at(1000));
        assert_eq!(keys(&motions), [("a", false), ("e", false), ("b", true)]);
    }

    #[test]
    fn overlapping_closes_end_on_their_own_clocks() {
        let mut motions = shown(&["a", "b", "c", "d"]);
        motions.follow(&["a", "c", "d"], at(0));
        motions.follow(&["a", "d"], at(40_000));
        motions.follow(&["a"], at(80_000));
        assert_eq!(motions.advance(FrameTime::from_us(CLOSE_US)).reaped, ["b"]);
        assert_eq!(
            motions
                .advance(FrameTime::from_us(40_000 + CLOSE_US))
                .reaped,
            ["c"]
        );
        assert_eq!(
            motions
                .advance(FrameTime::from_us(80_000 + CLOSE_US))
                .reaped,
            ["d"]
        );
        assert!(!motions.is_moving());
    }

    #[test]
    fn leaving_tabs_beyond_the_cap_reap_the_nearest_gone() {
        let keys: Vec<&'static str> = vec!["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
        let mut motions = shown(&keys);
        let mut reaped = Vec::new();
        for closed in 0..=LEAVING_TABS_MAX {
            reaped.extend(motions.follow(&keys[closed + 1..], at(0)).reaped);
        }
        assert_eq!(reaped, ["0"]);
        assert_eq!(
            standing(&motions, 0)
                .iter()
                .filter(|(_, _, leaving)| *leaving)
                .count(),
            LEAVING_TABS_MAX
        );
    }
}
