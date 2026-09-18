use std::time::Duration;

use leptos::{
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    prelude::*,
};
use mimux_models::terminal_controls::TerminalControlOpacityBehavior;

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
    pointer_hovered: RwSignal<bool>,
    hold_timeout: StoredValue<Option<TimeoutHandle>>,
}

impl TerminalFloatingControlInteraction {
    pub(in crate::views::terminal) fn new() -> Self {
        let hold_timeout = StoredValue::new(None);
        on_cleanup(move || clear_terminal_floating_control_timeout(hold_timeout));
        Self {
            visibility: RwSignal::new(TerminalFloatingControlVisibility::Idle),
            pointer_hovered: RwSignal::new(false),
            hold_timeout,
        }
    }

    pub(in crate::views::terminal) fn start_interaction(self) {
        self.apply_input(TerminalFloatingControlInput::InteractionStarted);
    }

    pub(in crate::views::terminal) fn finish_interaction(self) {
        if !self.pointer_hovered.get_untracked() {
            self.apply_input(TerminalFloatingControlInput::InteractionFinished);
        }
    }

    pub(in crate::views::terminal) fn pulse_interaction(self) {
        self.start_interaction();
        self.finish_interaction();
    }

    fn start_pointer_hover(self) {
        self.pointer_hovered.set(true);
        self.start_interaction();
    }

    fn finish_pointer_hover(self) {
        self.pointer_hovered.set(false);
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
    #[prop(into)] opacity_behavior: Signal<TerminalControlOpacityBehavior>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let opacity = Memo::new(move |_| {
        terminal_floating_control_opacity(
            opacity_behavior.get(),
            disabled.get(),
            interaction.is_revealed(),
        )
    });
    view! {
        <div
            class="terminal-floating-control-surface"
            on:pointerenter=move |event| {
                if event.pointer_type() == "mouse" && !disabled.get_untracked()
                    && opacity_behavior.get_untracked()
                        == TerminalControlOpacityBehavior::TranslucentUntilInteraction
                {
                    interaction.start_pointer_hover();
                }
            }
            on:pointerleave=move |event| {
                if event.pointer_type() == "mouse" && interaction.pointer_hovered.get_untracked() {
                    interaction.finish_pointer_hover();
                }
            }
            data-opacity=move || opacity.get().name()
            data-revealed=move || {
                (opacity_behavior.get()
                    == TerminalControlOpacityBehavior::TranslucentUntilInteraction
                    && !disabled.get() && interaction.is_revealed())
                    .to_string()
            }
            class:opacity-40=move || opacity.get() == TerminalFloatingControlOpacity::Disabled
            class:opacity-45=move || opacity.get() == TerminalFloatingControlOpacity::Translucent
            class:opacity-100=move || opacity.get() == TerminalFloatingControlOpacity::Opaque
            class=(
                "hover:opacity-100",
                move || {
                    !disabled.get()
                        && opacity_behavior.get()
                            == TerminalControlOpacityBehavior::TranslucentUntilInteraction
                },
            )
            class=(
                "has-[:focus-visible]:opacity-100",
                move || {
                    !disabled.get()
                        && opacity_behavior.get()
                            == TerminalControlOpacityBehavior::TranslucentUntilInteraction
                },
            )
        >
            {children()}
        </div>
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TerminalFloatingControlOpacity {
    Disabled,
    Translucent,
    Opaque,
}

impl TerminalFloatingControlOpacity {
    const fn name(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Translucent => "translucent",
            Self::Opaque => "opaque",
        }
    }
}

const fn terminal_floating_control_opacity(
    behavior: TerminalControlOpacityBehavior,
    disabled: bool,
    revealed: bool,
) -> TerminalFloatingControlOpacity {
    if disabled {
        return TerminalFloatingControlOpacity::Disabled;
    }
    match behavior {
        TerminalControlOpacityBehavior::Opaque => TerminalFloatingControlOpacity::Opaque,
        TerminalControlOpacityBehavior::Translucent => TerminalFloatingControlOpacity::Translucent,
        TerminalControlOpacityBehavior::TranslucentUntilInteraction if revealed => {
            TerminalFloatingControlOpacity::Opaque
        }
        TerminalControlOpacityBehavior::TranslucentUntilInteraction => {
            TerminalFloatingControlOpacity::Translucent
        }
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

    #[test]
    fn configured_opacity_resolves_without_overriding_disabled_state() {
        let cases = [
            (
                TerminalControlOpacityBehavior::Opaque,
                false,
                false,
                TerminalFloatingControlOpacity::Opaque,
            ),
            (
                TerminalControlOpacityBehavior::TranslucentUntilInteraction,
                false,
                false,
                TerminalFloatingControlOpacity::Translucent,
            ),
            (
                TerminalControlOpacityBehavior::TranslucentUntilInteraction,
                false,
                true,
                TerminalFloatingControlOpacity::Opaque,
            ),
            (
                TerminalControlOpacityBehavior::Translucent,
                false,
                true,
                TerminalFloatingControlOpacity::Translucent,
            ),
            (
                TerminalControlOpacityBehavior::Opaque,
                true,
                true,
                TerminalFloatingControlOpacity::Disabled,
            ),
        ];
        for (behavior, disabled, revealed, expected) in cases {
            assert_eq!(
                terminal_floating_control_opacity(behavior, disabled, revealed),
                expected
            );
        }
    }
}
