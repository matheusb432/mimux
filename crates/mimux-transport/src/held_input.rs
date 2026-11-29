//! Input typed while a terminal's stream cannot take it, held to send once the stream attaches.
//!
//! Holding is bounded by size, and by age on the wall clock from the first key held, since keys
//! typed long before, as before the phone slept, may reach another prompt by the time the stream
//! attaches. Past either bound every later key is refused until the next release, so nothing
//! typed later overtakes what was refused, and what was held goes out whole or not at all, so a
//! command never runs cut short.

use crate::{
    Millis,
    limits::{HELD_INPUT_AGE_MAX_MS, HELD_INPUT_BYTES_MAX},
};

/// What to tell the user once held input stops being kept.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeldInputNotice {
    /// The held input is full: it still goes out, and later keys are refused until it does.
    Paused,
    /// The held input waited too long and was dropped, as are later keys until the stream attaches.
    Dropped,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HoldOutcome {
    Held,
    /// The input was not kept; the first refusal since the last release names why.
    Refused {
        notice: Option<HeldInputNotice>,
    },
}

#[derive(Debug, Eq, PartialEq)]
pub enum HeldInputRelease {
    Nothing,
    Send(Vec<u8>),
    /// What was held waited too long and is dropped.
    Dropped,
}

#[derive(Debug, Default)]
pub struct HeldInput {
    bytes: Vec<u8>,
    /// When the first key held since the last release was typed, on the wall clock.
    held_since: Option<Millis>,
    refusing: bool,
}

impl HeldInput {
    /// Holds `input`, typed at `now` on the wall clock, whole or not at all.
    pub fn hold(&mut self, input: &[u8], now: Millis) -> HoldOutcome {
        if self.refusing {
            return HoldOutcome::Refused { notice: None };
        }
        if self.expired(now) {
            self.bytes = Vec::new();
            self.held_since = None;
            self.refusing = true;
            return HoldOutcome::Refused {
                notice: Some(HeldInputNotice::Dropped),
            };
        }
        if self.bytes.len().saturating_add(input.len()) > HELD_INPUT_BYTES_MAX {
            self.refusing = true;
            return HoldOutcome::Refused {
                notice: Some(HeldInputNotice::Paused),
            };
        }
        self.bytes.extend_from_slice(input);
        self.held_since.get_or_insert(now);
        HoldOutcome::Held
    }

    /// Hands over what was held, once, as the stream takes input again at `now` on the wall
    /// clock, and keeps nothing.
    pub fn release(&mut self, now: Millis) -> HeldInputRelease {
        let expired = self.expired(now);
        let held = std::mem::take(self);
        if held.bytes.is_empty() {
            HeldInputRelease::Nothing
        } else if expired {
            HeldInputRelease::Dropped
        } else {
            HeldInputRelease::Send(held.bytes)
        }
    }

    /// Forgets what was held, as when the terminal fails and its failure says why.
    pub fn discard(&mut self) {
        *self = Self::default();
    }

    fn expired(&self, now: Millis) -> bool {
        self.held_since
            .is_some_and(|since| now.saturating_sub(since) > HELD_INPUT_AGE_MAX_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_input_goes_out_once_in_order() {
        let mut held = HeldInput::default();
        assert_eq!(held.hold(b"ls", 0), HoldOutcome::Held);
        assert_eq!(held.hold(b" -la\r", 10), HoldOutcome::Held);
        assert_eq!(
            held.release(20),
            HeldInputRelease::Send(b"ls -la\r".to_vec())
        );
        assert_eq!(held.release(30), HeldInputRelease::Nothing);
        assert_eq!(held.hold(b"pwd\r", 40), HoldOutcome::Held);
        assert_eq!(held.release(50), HeldInputRelease::Send(b"pwd\r".to_vec()));
    }

    #[test]
    fn input_past_the_size_bound_is_refused_whole_and_pauses_later_keys_until_the_release() {
        let mut held = HeldInput::default();
        assert_eq!(held.hold(b"first", 0), HoldOutcome::Held);
        assert_eq!(
            held.hold(&vec![b'x'; HELD_INPUT_BYTES_MAX], 1),
            HoldOutcome::Refused {
                notice: Some(HeldInputNotice::Paused)
            }
        );
        assert_eq!(
            held.hold(b"y", 2),
            HoldOutcome::Refused { notice: None },
            "a key after the refusal would overtake the refused paste"
        );
        assert_eq!(held.release(3), HeldInputRelease::Send(b"first".to_vec()));
        assert_eq!(
            held.hold(b"z", 4),
            HoldOutcome::Held,
            "a release resumes holding"
        );
    }

    #[test]
    fn input_held_past_the_age_bound_is_dropped_whole_with_later_keys() {
        let mut waiting = HeldInput::default();
        assert_eq!(waiting.hold(b"echo hel", 0), HoldOutcome::Held);
        assert_eq!(
            waiting.hold(b"lo\r", HELD_INPUT_AGE_MAX_MS + 1),
            HoldOutcome::Refused {
                notice: Some(HeldInputNotice::Dropped)
            }
        );
        assert_eq!(
            waiting.hold(b"x", HELD_INPUT_AGE_MAX_MS + 2),
            HoldOutcome::Refused { notice: None }
        );
        assert_eq!(
            waiting.release(HELD_INPUT_AGE_MAX_MS + 3),
            HeldInputRelease::Nothing
        );

        let mut asleep = HeldInput::default();
        assert_eq!(asleep.hold(b"rm build\r", 0), HoldOutcome::Held);
        assert_eq!(
            asleep.release(HELD_INPUT_AGE_MAX_MS),
            HeldInputRelease::Send(b"rm build\r".to_vec()),
            "input exactly at the bound still goes out"
        );
        assert_eq!(asleep.hold(b"rm build\r", 0), HoldOutcome::Held);
        assert_eq!(
            asleep.release(10 * 60 * 1000),
            HeldInputRelease::Dropped,
            "keys typed before the phone slept are not replayed"
        );
    }

    #[test]
    fn discarding_forgets_held_input_and_refusals() {
        let mut held = HeldInput::default();
        assert_eq!(held.hold(b"a", 0), HoldOutcome::Held);
        held.discard();
        assert_eq!(held.release(1), HeldInputRelease::Nothing);
        let _ = held.hold(&vec![b'x'; HELD_INPUT_BYTES_MAX + 1], 2);
        held.discard();
        assert_eq!(held.hold(b"b", 3), HoldOutcome::Held);
    }
}
