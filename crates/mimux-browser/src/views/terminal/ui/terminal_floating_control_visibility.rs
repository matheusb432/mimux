use std::time::Duration;

use leptos::{
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    prelude::*,
};

const TERMINAL_FLOATING_CONTROL_HOLD_DURATION: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TerminalFloatingControlVisibility {
    Idle,
    Interacting,
    Holding,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TerminalFloatingControlInput {
    InteractionStarted,
    InteractionFinished,
    HoldElapsed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TerminalFloatingControlTimeoutAction {
    Preserve,
    Cancel,
    Restart,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TerminalFloatingControlTransition {
    visibility: TerminalFloatingControlVisibility,
    timeout_action: TerminalFloatingControlTimeoutAction,
}

fn decide_terminal_floating_control_transition(
    visibility: TerminalFloatingControlVisibility,
    input: TerminalFloatingControlInput,
) -> TerminalFloatingControlTransition {
    match (visibility, input) {
        (_, TerminalFloatingControlInput::InteractionStarted) => {
            TerminalFloatingControlTransition {
                visibility: TerminalFloatingControlVisibility::Interacting,
                timeout_action: TerminalFloatingControlTimeoutAction::Cancel,
            }
        }
        (
            TerminalFloatingControlVisibility::Interacting,
            TerminalFloatingControlInput::InteractionFinished,
        ) => TerminalFloatingControlTransition {
            visibility: TerminalFloatingControlVisibility::Holding,
            timeout_action: TerminalFloatingControlTimeoutAction::Restart,
        },
        (TerminalFloatingControlVisibility::Holding, TerminalFloatingControlInput::HoldElapsed) => {
            TerminalFloatingControlTransition {
                visibility: TerminalFloatingControlVisibility::Idle,
                timeout_action: TerminalFloatingControlTimeoutAction::Preserve,
            }
        }
        _ => TerminalFloatingControlTransition {
            visibility,
            timeout_action: TerminalFloatingControlTimeoutAction::Preserve,
        },
    }
}

#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct TerminalFloatingControlInteraction {
    visibility: RwSignal<TerminalFloatingControlVisibility>,
    hold_timeout: StoredValue<Option<TimeoutHandle>>,
}

impl TerminalFloatingControlInteraction {
    pub(super) fn new() -> Self {
        let hold_timeout = StoredValue::new(None);
        on_cleanup(move || clear_terminal_floating_control_timeout(hold_timeout));
        Self {
            visibility: RwSignal::new(TerminalFloatingControlVisibility::Idle),
            hold_timeout,
        }
    }

    pub(super) fn start_interaction(self) {
        self.apply_input(TerminalFloatingControlInput::InteractionStarted);
    }

    pub(super) fn finish_interaction(self) {
        self.apply_input(TerminalFloatingControlInput::InteractionFinished);
    }

    pub(super) fn pulse_interaction(self) {
        self.start_interaction();
        self.finish_interaction();
    }

    fn is_revealed(self) -> bool {
        self.visibility.get() != TerminalFloatingControlVisibility::Idle
    }

    fn apply_input(self, input: TerminalFloatingControlInput) {
        let transition =
            decide_terminal_floating_control_transition(self.visibility.get_untracked(), input);
        self.visibility.set(transition.visibility);
        match transition.timeout_action {
            TerminalFloatingControlTimeoutAction::Preserve => {}
            TerminalFloatingControlTimeoutAction::Cancel => {
                clear_terminal_floating_control_timeout(self.hold_timeout);
            }
            TerminalFloatingControlTimeoutAction::Restart => self.restart_hold_timeout(),
        }
    }

    fn restart_hold_timeout(self) {
        clear_terminal_floating_control_timeout(self.hold_timeout);
        match set_timeout_with_handle(
            move || {
                self.hold_timeout.set_value(None);
                self.apply_input(TerminalFloatingControlInput::HoldElapsed);
            },
            TERMINAL_FLOATING_CONTROL_HOLD_DURATION,
        ) {
            Ok(handle) => self.hold_timeout.set_value(Some(handle)),
            Err(_) => self.apply_input(TerminalFloatingControlInput::HoldElapsed),
        }
    }
}

#[component]
pub(in crate::views::terminal) fn TerminalFloatingControlSurface(
    children: Children,
    interaction: TerminalFloatingControlInteraction,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    view! {
        <div
            class="w-fit motion-safe:transition-opacity motion-safe:duration-300 motion-safe:ease-floating-control-exit motion-safe:data-[revealed=true]:ease-floating-control-enter motion-safe:hover:ease-floating-control-enter motion-safe:has-[:focus-visible]:ease-floating-control-enter motion-reduce:transition-none"
            data-revealed=move || { (!disabled.get() && interaction.is_revealed()).to_string() }
            class:opacity-40=move || disabled.get()
            class:opacity-45=move || !disabled.get() && !interaction.is_revealed()
            class:opacity-100=move || !disabled.get() && interaction.is_revealed()
            class=("hover:opacity-100", move || !disabled.get())
            class=("has-[:focus-visible]:opacity-100", move || !disabled.get())
        >
            {children()}
        </div>
    }
}

fn clear_terminal_floating_control_timeout(hold_timeout: StoredValue<Option<TimeoutHandle>>) {
    if let Some(Some(handle)) = hold_timeout.try_get_value() {
        handle.clear();
        hold_timeout.set_value(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interaction_visibility_holds_then_returns_to_idle() {
        let cases = [
            (
                TerminalFloatingControlVisibility::Idle,
                TerminalFloatingControlInput::InteractionStarted,
                TerminalFloatingControlTransition {
                    visibility: TerminalFloatingControlVisibility::Interacting,
                    timeout_action: TerminalFloatingControlTimeoutAction::Cancel,
                },
            ),
            (
                TerminalFloatingControlVisibility::Interacting,
                TerminalFloatingControlInput::InteractionFinished,
                TerminalFloatingControlTransition {
                    visibility: TerminalFloatingControlVisibility::Holding,
                    timeout_action: TerminalFloatingControlTimeoutAction::Restart,
                },
            ),
            (
                TerminalFloatingControlVisibility::Holding,
                TerminalFloatingControlInput::HoldElapsed,
                TerminalFloatingControlTransition {
                    visibility: TerminalFloatingControlVisibility::Idle,
                    timeout_action: TerminalFloatingControlTimeoutAction::Preserve,
                },
            ),
            (
                TerminalFloatingControlVisibility::Holding,
                TerminalFloatingControlInput::InteractionStarted,
                TerminalFloatingControlTransition {
                    visibility: TerminalFloatingControlVisibility::Interacting,
                    timeout_action: TerminalFloatingControlTimeoutAction::Cancel,
                },
            ),
            (
                TerminalFloatingControlVisibility::Interacting,
                TerminalFloatingControlInput::HoldElapsed,
                TerminalFloatingControlTransition {
                    visibility: TerminalFloatingControlVisibility::Interacting,
                    timeout_action: TerminalFloatingControlTimeoutAction::Preserve,
                },
            ),
            (
                TerminalFloatingControlVisibility::Idle,
                TerminalFloatingControlInput::InteractionFinished,
                TerminalFloatingControlTransition {
                    visibility: TerminalFloatingControlVisibility::Idle,
                    timeout_action: TerminalFloatingControlTimeoutAction::Preserve,
                },
            ),
        ];

        for (visibility, input, expected) in cases {
            assert_eq!(
                decide_terminal_floating_control_transition(visibility, input),
                expected,
                "unexpected transition for {visibility:?} and {input:?}",
            );
        }
    }
}
