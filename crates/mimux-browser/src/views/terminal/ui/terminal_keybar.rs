//! Project-selected terminal keybar rendered from persisted terminal-action placements.
use leptos::prelude::*;
use leptos_i18n::t_string;
use leptos_use::{
    UseIntervalFnOptions, UseTimeoutFnReturn, use_interval_fn_with_options, use_timeout_fn,
    utils::Pausable,
};
use mimux_i18n::use_i18n;
use mimux_models::{
    TerminalAction, TerminalActionDefinition, TerminalActionId, TerminalBuiltInAction,
};
use mimux_ui_contracts::test_ids;

use super::super::{
    terminal_model::terminal_input::{
        TERMINAL_KEY_REPEAT_DELAY_MS, TERMINAL_KEY_REPEAT_INTERVAL_MS, TerminalModifier,
    },
    terminal_state::TerminalSessionsContext,
};
use crate::{
    shared::ui::keycap::{KeyTray, Keycap, KeycapVariant},
    views::terminal::{
        terminal_actions::{
            TerminalActionHandlers, TerminalActionPresentation,
            api::query::{use_active_terminal_keybar, use_list_terminal_actions},
            resolve_terminal_action, terminal_action_key, terminal_action_presentation,
        },
        ui::keycap_content::TerminalActionKeycapContent,
    },
};

fn repeats_while_held(target: &TerminalActionDefinition) -> bool {
    matches!(
        target,
        TerminalActionDefinition::BuiltIn(
            TerminalBuiltInAction::Backspace
                | TerminalBuiltInAction::Left
                | TerminalBuiltInAction::Up
                | TerminalBuiltInAction::Down
                | TerminalBuiltInAction::Right
        )
    )
}

fn keycap_variant(
    selection: &TerminalAction,
    terminal_sessions: TerminalSessionsContext,
) -> Signal<KeycapVariant> {
    let modifier = match selection.definition() {
        TerminalActionDefinition::BuiltIn(TerminalBuiltInAction::Control) => {
            Some(TerminalModifier::Ctrl)
        }
        TerminalActionDefinition::BuiltIn(TerminalBuiltInAction::Alt) => {
            Some(TerminalModifier::Alt)
        }
        TerminalActionDefinition::BuiltIn(TerminalBuiltInAction::Interrupt) => {
            return Signal::derive(|| KeycapVariant::Danger);
        }
        TerminalActionDefinition::KeyCombination(_)
        | TerminalActionDefinition::Text(_)
        | TerminalActionDefinition::BuiltIn(_) => None,
    };
    Signal::derive(move || {
        if terminal_sessions.armed_modifier.get() == modifier && modifier.is_some() {
            KeycapVariant::Active
        } else {
            KeycapVariant::Default
        }
    })
}

#[component]
fn OneShotTerminalActionKeycap(
    selection: TerminalAction,
    presentation: TerminalActionPresentation,
    test_id: String,
) -> impl IntoView {
    let handlers = expect_context::<TerminalActionHandlers>();
    let terminal_sessions = expect_context::<TerminalSessionsContext>();
    let available_selection = StoredValue::new(selection.clone());
    let activate_selection = StoredValue::new(selection.clone());
    let disabled = Signal::derive(move || !handlers.is_available(available_selection.get_value()));
    let variant = keycap_variant(&selection, terminal_sessions);
    let modifier = match selection.definition() {
        TerminalActionDefinition::BuiltIn(TerminalBuiltInAction::Control) => {
            Some(TerminalModifier::Ctrl)
        }
        TerminalActionDefinition::BuiltIn(TerminalBuiltInAction::Alt) => {
            Some(TerminalModifier::Alt)
        }
        TerminalActionDefinition::KeyCombination(_)
        | TerminalActionDefinition::Text(_)
        | TerminalActionDefinition::BuiltIn(_) => None,
    };
    let aria_pressed = Signal::derive(move || {
        modifier.map(|modifier| terminal_sessions.armed_modifier.get() == Some(modifier))
    });
    let aria_label = presentation.label.clone();

    view! {
        <Keycap
            variant
            aria_pressed
            aria_label
            test_id
            disabled
            on_click=Callback::new(move |()| {
                handlers.activate(activate_selection.get_value());
            })
        >
            <TerminalActionKeycapContent presentation />
        </Keycap>
    }
}

#[component]
fn RepeatingTerminalActionKeycap(
    selection: TerminalAction,
    presentation: TerminalActionPresentation,
    test_id: String,
) -> impl IntoView {
    let handlers = expect_context::<TerminalActionHandlers>();
    let available_selection = StoredValue::new(selection.clone());
    let pressed_selection = StoredValue::new(selection.clone());
    let repeated_selection = StoredValue::new(selection);
    let disabled = Signal::derive(move || !handlers.is_available(available_selection.get_value()));
    let Pausable { pause, resume, .. } = use_interval_fn_with_options(
        move || {
            handlers.activate(repeated_selection.get_value());
        },
        u64::from(TERMINAL_KEY_REPEAT_INTERVAL_MS),
        UseIntervalFnOptions::default()
            .immediate(false)
            .immediate_callback(true),
    );
    let UseTimeoutFnReturn { start, stop, .. } =
        use_timeout_fn(move |()| resume(), f64::from(TERMINAL_KEY_REPEAT_DELAY_MS));
    let press = Callback::new(move |event: web_sys::PointerEvent| {
        event.prevent_default();
        handlers.activate(pressed_selection.get_value());
        start(());
    });
    let release = Callback::new(move |_: web_sys::PointerEvent| {
        stop();
        pause();
    });
    let aria_label = presentation.label.clone();

    view! {
        <Keycap aria_label test_id disabled on_pointer_down=press on_pointer_release=release>
            <TerminalActionKeycapContent presentation />
        </Keycap>
    }
}

fn render_action(
    target: TerminalActionId,
    selection: TerminalAction,
    locale: mimux_i18n::Locale,
) -> AnyView {
    let presentation = terminal_action_presentation(locale, &selection);
    let test_id = presentation.keybar_content.compact_label().map_or_else(
        || test_ids::terminal_keybar_action(&terminal_action_key(target)),
        test_ids::terminal_key,
    );
    if repeats_while_held(selection.definition()) {
        view! { <RepeatingTerminalActionKeycap selection presentation test_id /> }.into_any()
    } else {
        view! { <OneShotTerminalActionKeycap selection presentation test_id /> }.into_any()
    }
}

#[component]
pub fn TerminalKeybar() -> impl IntoView {
    let i18n = use_i18n();
    let keybar_resource = use_active_terminal_keybar();
    let actions_resource = use_list_terminal_actions();

    view! {
        <KeyTray
            test_id=test_ids::TERMINAL_KEYBAR.value()
            aria_label=t_string!(i18n, terminal_controls.shortcut_keys)
        >
            {move || {
                let (Some(Some(Ok(configuration))), Some(Ok(actions))) = (
                    keybar_resource.get(),
                    actions_resource.get(),
                ) else {
                    return Vec::<AnyView>::new();
                };
                configuration
                    .placements()
                    .iter()
                    .filter_map(|target| {
                        resolve_terminal_action(*target, &actions)
                            .map(|selection| render_action(*target, selection, i18n.get_locale()))
                    })
                    .collect::<Vec<_>>()
            }}
        </KeyTray>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_navigation_and_backspace_actions_repeat() {
        for action in [
            TerminalBuiltInAction::Backspace,
            TerminalBuiltInAction::Left,
            TerminalBuiltInAction::Up,
            TerminalBuiltInAction::Down,
            TerminalBuiltInAction::Right,
        ] {
            assert!(repeats_while_held(&TerminalActionDefinition::BuiltIn(
                action
            )));
        }
        assert!(!repeats_while_held(&TerminalActionDefinition::BuiltIn(
            TerminalBuiltInAction::Escape
        )));
    }
}
