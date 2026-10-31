//! When Clawd's card of waiting sessions shows, decided from where the pointer is and the time
//! alone. Resting the pointer on Clawd opens it; it stays while the pointer is over Clawd or the
//! card, and closes a moment after the pointer leaves both, once nothing waits, or when a click, a
//! drag, or his menu takes over. After such a dismissal the pointer must leave Clawd before resting
//! on him opens the card again.

use std::time::{Duration, Instant};

/// How long the pointer rests on Clawd before the card opens.
pub(super) const DWELL: Duration = Duration::from_millis(600);
/// How long the card stays after the pointer leaves Clawd and the card.
pub(super) const LINGER: Duration = Duration::from_millis(300);

/// A window the pointer can be over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HoverTarget {
    Pet,
    Card,
}

/// What besides the pointer decides whether the card may show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Surroundings {
    pub(super) is_any_waiting: bool,
    /// Clawd is dragged, his menu is open, or he is hidden.
    pub(super) is_blocked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Closed,
    /// The pointer rests on Clawd; the card opens once it has rested `DWELL` since `since`.
    Dwelling {
        since: Instant,
    },
    Shown,
    /// The pointer left Clawd and the card at `since`; the card closes `LINGER` later.
    Lingering {
        since: Instant,
    },
    /// Closed by a click, a drag, or the menu, until the pointer leaves Clawd and the card.
    Dismissed,
}

#[derive(Debug)]
pub(super) struct HoverCard {
    phase: Phase,
    is_over_pet: bool,
    is_over_card: bool,
}

impl HoverCard {
    pub(super) const fn new() -> Self {
        Self {
            phase: Phase::Closed,
            is_over_pet: false,
            is_over_card: false,
        }
    }

    /// The pointer entered or left `target`.
    pub(super) fn cross(&mut self, target: HoverTarget, is_inside: bool) {
        match target {
            HoverTarget::Pet => self.is_over_pet = is_inside,
            HoverTarget::Card => self.is_over_card = is_inside,
        }
    }

    /// Shows the card at once, as a click on Clawd with several sessions waiting does.
    pub(super) fn show_now(&mut self) {
        self.phase = Phase::Shown;
    }

    /// Closes the card until the pointer leaves Clawd and the card.
    pub(super) fn dismiss(&mut self) {
        self.phase = Phase::Dismissed;
    }

    /// Moves on to `now` and reports whether the card shows.
    pub(super) fn advance(&mut self, now: Instant, surroundings: Surroundings) -> bool {
        let is_over_either = self.is_over_pet || self.is_over_card;
        self.phase = if surroundings.is_blocked {
            Phase::Dismissed
        } else {
            match self.phase {
                Phase::Dismissed if is_over_either => Phase::Dismissed,
                _ if !surroundings.is_any_waiting => Phase::Closed,
                Phase::Closed | Phase::Dismissed if self.is_over_pet => Self::dwell(now, now),
                Phase::Dwelling { since } if self.is_over_pet => Self::dwell(since, now),
                Phase::Closed | Phase::Dismissed | Phase::Dwelling { .. } => Phase::Closed,
                Phase::Shown | Phase::Lingering { .. } if is_over_either => Phase::Shown,
                Phase::Shown => Phase::Lingering { since: now },
                Phase::Lingering { since } if now >= since + LINGER => Phase::Closed,
                Phase::Lingering { since } => Phase::Lingering { since },
            }
        };
        if !self.is_shown() {
            self.is_over_card = false;
        }
        self.is_shown()
    }

    fn dwell(since: Instant, now: Instant) -> Phase {
        if now >= since + DWELL {
            Phase::Shown
        } else {
            Phase::Dwelling { since }
        }
    }

    pub(super) fn is_shown(&self) -> bool {
        matches!(self.phase, Phase::Shown | Phase::Lingering { .. })
    }

    /// When the card next opens or closes on its own, if it would.
    pub(super) fn deadline(&self) -> Option<Instant> {
        match self.phase {
            Phase::Dwelling { since } => Some(since + DWELL),
            Phase::Lingering { since } => Some(since + LINGER),
            Phase::Closed | Phase::Shown | Phase::Dismissed => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAITING: Surroundings = Surroundings {
        is_any_waiting: true,
        is_blocked: false,
    };
    const NOTHING_WAITING: Surroundings = Surroundings {
        is_any_waiting: false,
        is_blocked: false,
    };
    const BLOCKED: Surroundings = Surroundings {
        is_any_waiting: true,
        is_blocked: true,
    };
    const MS: Duration = Duration::from_millis(1);

    /// A card the pointer opened by resting on Clawd from `start`.
    fn shown_card(start: Instant) -> HoverCard {
        let mut card = HoverCard::new();
        card.cross(HoverTarget::Pet, true);
        card.advance(start, WAITING);
        assert!(card.advance(start + DWELL, WAITING));
        card
    }

    #[test]
    fn resting_on_clawd_opens_the_card_after_the_dwell() {
        let start = Instant::now();
        let mut card = HoverCard::new();

        card.cross(HoverTarget::Pet, true);

        assert!(!card.advance(start, WAITING));
        assert_eq!(card.deadline(), Some(start + DWELL));
        assert!(!card.advance(start + DWELL.saturating_sub(MS), WAITING));
        assert!(card.advance(start + DWELL, WAITING));
        assert_eq!(card.deadline(), None);
    }

    #[test]
    fn leaving_before_the_dwell_or_with_nothing_waiting_opens_nothing() {
        let start = Instant::now();
        let mut card = HoverCard::new();
        card.cross(HoverTarget::Pet, true);
        card.advance(start, WAITING);

        card.cross(HoverTarget::Pet, false);
        assert!(!card.advance(start + 100 * MS, WAITING));
        card.cross(HoverTarget::Pet, true);
        assert!(!card.advance(start + 200 * MS, WAITING));
        assert!(
            !card.advance(start + DWELL, WAITING),
            "the dwell starts again on each entry"
        );
        assert!(card.advance(start + 200 * MS + DWELL, WAITING));

        let mut idle = HoverCard::new();
        idle.cross(HoverTarget::Pet, true);
        assert!(!idle.advance(start, NOTHING_WAITING));
        assert!(!idle.advance(start + 2 * DWELL, NOTHING_WAITING));
        assert!(
            !idle.advance(start + 2 * DWELL, WAITING),
            "a session that starts waiting starts the dwell"
        );
        assert!(idle.advance(start + 3 * DWELL, WAITING));
    }

    #[test]
    fn the_card_stays_while_the_pointer_moves_onto_it_and_closes_after_leaving_both() {
        let start = Instant::now();
        let mut card = shown_card(start);
        let left = start + DWELL + 50 * MS;

        card.cross(HoverTarget::Pet, false);
        assert!(card.advance(left, WAITING));
        assert_eq!(card.deadline(), Some(left + LINGER));
        card.cross(HoverTarget::Card, true);
        assert!(card.advance(left + 100 * MS, WAITING));
        assert!(card.advance(left + 2 * LINGER, WAITING));

        let left_card = left + 2 * LINGER;
        card.cross(HoverTarget::Card, false);
        assert!(card.advance(left_card, WAITING));
        assert!(card.advance(left_card + LINGER.saturating_sub(MS), WAITING));
        assert!(!card.advance(left_card + LINGER, WAITING));
    }

    #[test]
    fn returning_to_clawd_while_the_card_lingers_keeps_it() {
        let start = Instant::now();
        let mut card = shown_card(start);
        let left = start + DWELL;

        card.cross(HoverTarget::Pet, false);
        card.advance(left, WAITING);
        card.cross(HoverTarget::Pet, true);

        assert!(card.advance(left + LINGER.saturating_sub(MS), WAITING));
        assert!(card.advance(left + 2 * LINGER, WAITING));
    }

    #[test]
    fn the_card_closes_once_nothing_waits() {
        let start = Instant::now();
        let mut card = shown_card(start);

        assert!(!card.advance(start + DWELL + MS, NOTHING_WAITING));
    }

    #[test]
    fn a_dismissal_or_a_block_holds_the_card_closed_until_the_pointer_leaves_clawd() {
        let start = Instant::now();
        let mut card = shown_card(start);

        card.dismiss();
        assert!(!card.advance(start + DWELL, WAITING));
        assert!(!card.advance(start + 4 * DWELL, WAITING));
        card.cross(HoverTarget::Pet, false);
        card.advance(start + 4 * DWELL, WAITING);
        card.cross(HoverTarget::Pet, true);
        card.advance(start + 5 * DWELL, WAITING);
        assert!(card.advance(start + 6 * DWELL, WAITING));

        assert!(!card.advance(start + 6 * DWELL, BLOCKED));
        assert!(
            !card.advance(start + 8 * DWELL, WAITING),
            "a drag or the menu leaves the card closed while the pointer stays on Clawd"
        );
    }

    #[test]
    fn a_click_shows_the_card_at_once_and_the_pointer_keeps_it() {
        let start = Instant::now();
        let mut card = HoverCard::new();
        card.cross(HoverTarget::Pet, true);
        card.advance(start, WAITING);

        card.show_now();

        assert!(card.advance(start + MS, WAITING));
        assert!(card.advance(start + 4 * DWELL, WAITING));
    }
}
