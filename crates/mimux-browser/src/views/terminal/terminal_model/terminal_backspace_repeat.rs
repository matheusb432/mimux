//! Typed renderer events and pure native-keyboard Backspace repeat behavior.

const MAX_SYNTHETIC_BACKSPACE_EMISSIONS: u8 = 50;

/// A key event exposed by the terminal renderer port.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalRendererKeyEvent {
    Backspace(TerminalBackspaceKeyEvent),
    NonBackspacePressed,
}

/// Backspace key lifecycle observed by the renderer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalBackspaceKeyEvent {
    Pressed { kind: TerminalBackspaceKeyPressKind },
    Released,
}

/// Browser metadata distinguishing an initial keydown from native repetition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalBackspaceKeyPressKind {
    Initial,
    NativeRepeat,
}

/// Reactive renderer-event feed before and after its first real emission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalRendererKeyEventFeed {
    AwaitingFirstEmission,
    Emitted(TerminalRendererKeyEmission),
}

impl TerminalRendererKeyEventFeed {
    /// Publishes one real renderer event with a fresh sequence identity.
    pub(in crate::views::terminal) fn emit(&mut self, event: TerminalRendererKeyEvent) {
        let sequence = match self {
            Self::AwaitingFirstEmission => TerminalRendererKeyEventSequence::FIRST,
            Self::Emitted(emission) => emission.sequence.next(),
        };
        *self = Self::Emitted(TerminalRendererKeyEmission { sequence, event });
    }
}

/// One event emission and its identity in the session-local feed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) struct TerminalRendererKeyEmission {
    sequence: TerminalRendererKeyEventSequence,
    event: TerminalRendererKeyEvent,
}

impl TerminalRendererKeyEmission {
    pub(in crate::views::terminal) const fn event(self) -> TerminalRendererKeyEvent {
        self.event
    }
}

/// Sequence identity that keeps equal consecutive renderer events distinct.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) struct TerminalRendererKeyEventSequence(u64);

impl TerminalRendererKeyEventSequence {
    const FIRST: Self = Self(1);

    const fn next(self) -> Self {
        Self(self.0.wrapping_add(1))
    }
}

/// Current native-keyboard Backspace repeat phase.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalBackspaceRepeatState {
    Idle,
    DelayPending,
    SyntheticRepeating { emissions: u8 },
    NativeRepeating,
}

/// One renderer or browser-lifecycle input to the repeat transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalBackspaceRepeatInput {
    Renderer(TerminalRendererKeyEvent),
    DelayElapsed,
    IntervalElapsed,
    FocusLost,
    Disposed,
}

/// Result of applying one input to the native-keyboard repeat state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalBackspaceRepeatTransition {
    InputIgnored {
        state: TerminalBackspaceRepeatState,
    },
    Applied {
        state: TerminalBackspaceRepeatState,
        effect: TerminalBackspaceRepeatEffect,
    },
}

/// Browser-shell work requested by the pure repeat transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalBackspaceRepeatEffect {
    StartDelay,
    CancelTimers,
    SendBackspace,
    SendBackspaceAndStartInterval,
    SendBackspaceAndCancelTimers,
}

/// Applies one renderer or lifecycle input to the native-keyboard repeat state.
pub(in crate::views::terminal) const fn transition_terminal_backspace_repeat(
    state: TerminalBackspaceRepeatState,
    input: TerminalBackspaceRepeatInput,
) -> TerminalBackspaceRepeatTransition {
    use TerminalBackspaceKeyEvent::{Pressed, Released};
    use TerminalBackspaceKeyPressKind::{Initial, NativeRepeat};
    use TerminalBackspaceRepeatEffect::{
        CancelTimers, SendBackspace, SendBackspaceAndCancelTimers, SendBackspaceAndStartInterval,
        StartDelay,
    };
    use TerminalBackspaceRepeatInput::{DelayElapsed, Disposed, FocusLost, IntervalElapsed};
    use TerminalBackspaceRepeatState::{DelayPending, Idle, NativeRepeating, SyntheticRepeating};
    use TerminalBackspaceRepeatTransition::{Applied, InputIgnored};
    use TerminalRendererKeyEvent::{Backspace, NonBackspacePressed};

    match input {
        TerminalBackspaceRepeatInput::Renderer(Backspace(Pressed { kind: Initial })) => Applied {
            state: DelayPending,
            effect: StartDelay,
        },
        TerminalBackspaceRepeatInput::Renderer(Backspace(Pressed { kind: NativeRepeat })) => {
            match state {
                NativeRepeating => InputIgnored { state },
                Idle | DelayPending | SyntheticRepeating { .. } => Applied {
                    state: NativeRepeating,
                    effect: CancelTimers,
                },
            }
        }
        DelayElapsed => match state {
            DelayPending => Applied {
                state: SyntheticRepeating { emissions: 1 },
                effect: SendBackspaceAndStartInterval,
            },
            Idle | SyntheticRepeating { .. } | NativeRepeating => InputIgnored { state },
        },
        IntervalElapsed => match state {
            SyntheticRepeating { emissions }
                if emissions >= MAX_SYNTHETIC_BACKSPACE_EMISSIONS - 1 =>
            {
                Applied {
                    state: Idle,
                    effect: SendBackspaceAndCancelTimers,
                }
            }
            SyntheticRepeating { emissions } => Applied {
                state: SyntheticRepeating {
                    emissions: emissions + 1,
                },
                effect: SendBackspace,
            },
            Idle | DelayPending | NativeRepeating => InputIgnored { state },
        },
        TerminalBackspaceRepeatInput::Renderer(Backspace(Released) | NonBackspacePressed)
        | FocusLost
        | Disposed => match state {
            Idle => InputIgnored { state },
            DelayPending | SyntheticRepeating { .. } | NativeRepeating => Applied {
                state: Idle,
                effect: CancelTimers,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_SYNTHETIC_BACKSPACE_EMISSIONS, TerminalBackspaceKeyEvent,
        TerminalBackspaceKeyPressKind, TerminalBackspaceRepeatEffect, TerminalBackspaceRepeatInput,
        TerminalBackspaceRepeatState, TerminalBackspaceRepeatTransition, TerminalRendererKeyEvent,
        TerminalRendererKeyEventFeed, transition_terminal_backspace_repeat,
    };

    const INITIAL_PRESS: TerminalBackspaceRepeatInput = TerminalBackspaceRepeatInput::Renderer(
        TerminalRendererKeyEvent::Backspace(TerminalBackspaceKeyEvent::Pressed {
            kind: TerminalBackspaceKeyPressKind::Initial,
        }),
    );
    const NATIVE_REPEAT: TerminalBackspaceRepeatInput = TerminalBackspaceRepeatInput::Renderer(
        TerminalRendererKeyEvent::Backspace(TerminalBackspaceKeyEvent::Pressed {
            kind: TerminalBackspaceKeyPressKind::NativeRepeat,
        }),
    );
    const RELEASED: TerminalBackspaceRepeatInput = TerminalBackspaceRepeatInput::Renderer(
        TerminalRendererKeyEvent::Backspace(TerminalBackspaceKeyEvent::Released),
    );

    #[test]
    fn equal_consecutive_events_have_distinct_feed_emissions() {
        let mut feed = TerminalRendererKeyEventFeed::AwaitingFirstEmission;
        feed.emit(TerminalRendererKeyEvent::NonBackspacePressed);
        let first = feed;
        feed.emit(TerminalRendererKeyEvent::NonBackspacePressed);

        assert_ne!(feed, first);
        assert_eq!(
            feed,
            TerminalRendererKeyEventFeed::Emitted(super::TerminalRendererKeyEmission {
                sequence: super::TerminalRendererKeyEventSequence(2),
                event: TerminalRendererKeyEvent::NonBackspacePressed,
            })
        );
    }

    #[test]
    fn initial_press_starts_the_synthetic_repeat_delay() {
        assert_eq!(
            transition_terminal_backspace_repeat(TerminalBackspaceRepeatState::Idle, INITIAL_PRESS),
            TerminalBackspaceRepeatTransition::Applied {
                state: TerminalBackspaceRepeatState::DelayPending,
                effect: TerminalBackspaceRepeatEffect::StartDelay,
            }
        );
    }

    #[test]
    fn release_before_the_delay_cancels_without_sending() {
        assert_eq!(
            transition_terminal_backspace_repeat(
                TerminalBackspaceRepeatState::DelayPending,
                RELEASED,
            ),
            TerminalBackspaceRepeatTransition::Applied {
                state: TerminalBackspaceRepeatState::Idle,
                effect: TerminalBackspaceRepeatEffect::CancelTimers,
            }
        );
    }

    #[test]
    fn elapsed_delay_sends_the_first_synthetic_backspace_and_starts_the_interval() {
        assert_eq!(
            transition_terminal_backspace_repeat(
                TerminalBackspaceRepeatState::DelayPending,
                TerminalBackspaceRepeatInput::DelayElapsed,
            ),
            TerminalBackspaceRepeatTransition::Applied {
                state: TerminalBackspaceRepeatState::SyntheticRepeating { emissions: 1 },
                effect: TerminalBackspaceRepeatEffect::SendBackspaceAndStartInterval,
            }
        );
    }

    #[test]
    fn native_repeat_takes_over_without_sending_a_duplicate() {
        assert_eq!(
            transition_terminal_backspace_repeat(
                TerminalBackspaceRepeatState::SyntheticRepeating { emissions: 3 },
                NATIVE_REPEAT,
            ),
            TerminalBackspaceRepeatTransition::Applied {
                state: TerminalBackspaceRepeatState::NativeRepeating,
                effect: TerminalBackspaceRepeatEffect::CancelTimers,
            }
        );
        assert_eq!(
            transition_terminal_backspace_repeat(
                TerminalBackspaceRepeatState::NativeRepeating,
                NATIVE_REPEAT,
            ),
            TerminalBackspaceRepeatTransition::InputIgnored {
                state: TerminalBackspaceRepeatState::NativeRepeating,
            }
        );
    }

    #[test]
    fn non_backspace_press_focus_loss_and_disposal_cancel_a_pending_hold() {
        for input in [
            TerminalBackspaceRepeatInput::Renderer(TerminalRendererKeyEvent::NonBackspacePressed),
            TerminalBackspaceRepeatInput::FocusLost,
            TerminalBackspaceRepeatInput::Disposed,
        ] {
            assert_eq!(
                transition_terminal_backspace_repeat(
                    TerminalBackspaceRepeatState::SyntheticRepeating { emissions: 4 },
                    input,
                ),
                TerminalBackspaceRepeatTransition::Applied {
                    state: TerminalBackspaceRepeatState::Idle,
                    effect: TerminalBackspaceRepeatEffect::CancelTimers,
                }
            );
        }
    }

    #[test]
    fn synthetic_repeat_stops_after_fifty_emissions_when_release_is_lost() {
        assert_eq!(
            transition_terminal_backspace_repeat(
                TerminalBackspaceRepeatState::SyntheticRepeating {
                    emissions: MAX_SYNTHETIC_BACKSPACE_EMISSIONS - 1,
                },
                TerminalBackspaceRepeatInput::IntervalElapsed,
            ),
            TerminalBackspaceRepeatTransition::Applied {
                state: TerminalBackspaceRepeatState::Idle,
                effect: TerminalBackspaceRepeatEffect::SendBackspaceAndCancelTimers,
            }
        );
    }
}
