//! Terminal app-bar controls and gestures.

use std::{cell::Cell, rc::Rc};

use leptos::{html, prelude::*};
use leptos_use::use_event_listener;
use mimux_models::SessionName;
use mimux_ui_contracts::test_ids;

use super::{
    super::{
        TerminalSessions, TerminalSessionsContext, TerminalStatusKind, TerminalTarget,
        terminal_model::step_session,
    },
    TerminalSelectionInteraction,
};
use crate::{
    app::use_app_navigation,
    shared::ui::{
        AppBar, Button, ButtonSize, ButtonVariant, DialogTrigger, DialogTriggerPresentation,
        LucideIcon,
    },
};

/// Renders terminal navigation and the non-scrolling swipe surface.
#[component]
pub(in crate::views::terminal) fn TerminalAppBar(
    active: SessionName,
    selection_interaction: TerminalSelectionInteraction,
) -> impl IntoView {
    let app_navigation = use_app_navigation();
    let app_bar = NodeRef::<html::Div>::new();
    let title = active.to_string();
    use_terminal_app_bar_gestures(app_bar, active.clone());
    let selecting = selection_interaction.clone();
    let terminal_sessions = expect_context::<TerminalSessionsContext>().sessions;
    let status_name = active.clone();
    let announced_status_name = active.clone();
    let interaction_name = active;

    view! {
        <AppBar
            title=title
            back_label="Terminal sessions"
            on_back=Callback::new(move |()| app_navigation.terminal.picker())
            node_ref=app_bar
        >
            <span class="ml-auto text-xs font-semibold text-dim" aria-hidden="true">
                {move || {
                    terminal_sessions
                        .with(|sessions| {
                            let status = sessions.find(&status_name)?.status();
                            (status.kind != TerminalStatusKind::Connected).then_some(status.label)
                        })
                }}
            </span>
            <span class="sr-only" aria-live="polite" role="status">
                {move || {
                    terminal_sessions
                        .with(|sessions| {
                            sessions
                                .find(&announced_status_name)
                                .map(|session| session.status().label)
                        })
                }}
            </span>
            {move || {
                let interactive = terminal_sessions
                    .with(|sessions| {
                        sessions
                            .find(&interaction_name)
                            .is_some_and(super::super::TerminalSession::is_interactive)
                    });
                if !interactive {
                    ().into_any()
                } else if selecting.is_selecting() {
                    view! {
                        <TerminalSelectionActions selection_interaction=selection_interaction
                            .clone() />
                    }
                        .into_any()
                } else {
                    view! { <TerminalCommandPaletteTrigger /> }.into_any()
                }
            }}
        </AppBar>
    }
}

#[component]
fn TerminalSelectionActions(selection_interaction: TerminalSelectionInteraction) -> impl IntoView {
    let pending_interaction = selection_interaction.clone();
    let copy_interaction = selection_interaction.clone();
    view! {
        <div class="ml-auto flex flex-none items-center gap-1 rounded-xl border border-line bg-bg p-0.5">
            <Button
                test_id=test_ids::TERMINAL_COPY_SELECTION.value()
                size=ButtonSize::Compact
                variant=ButtonVariant::AccentSubtle
                aria_label="Copy selection"
                disabled=Signal::derive(move || pending_interaction.is_copy_pending())
                on_click=Callback::new(move |()| copy_interaction.copy_selection())
            >
                <LucideIcon icon=icondata::LuCopy size=17 />
                "Copy"
            </Button>
            <Button
                test_id=test_ids::TERMINAL_CANCEL_SELECTION.value()
                size=ButtonSize::Compact
                variant=ButtonVariant::Ghost
                aria_label="Cancel selection"
                on_click=Callback::new(move |()| selection_interaction.cancel_selection())
            >
                <LucideIcon icon=icondata::LuX size=17 />
                "Cancel"
            </Button>
        </div>
    }
}

#[component]
fn TerminalCommandPaletteTrigger() -> impl IntoView {
    view! {
        <DialogTrigger
            presentation=DialogTriggerPresentation::HeaderIcon
            aria_label="Command palette"
            test_id=test_ids::TERMINAL_COMMAND_PALETTE.value()
        >
            <LucideIcon icon=icondata::LuCommand size=20 />
        </DialogTrigger>
    }
}

fn use_terminal_app_bar_gestures(app_bar: NodeRef<html::Div>, active: SessionName) {
    let app_navigation = use_app_navigation();
    let terminal_sessions = expect_context::<TerminalSessionsContext>().sessions;
    let touch_start = Rc::new(Cell::new((0.0_f64, 0.0_f64)));

    {
        let touch_start = Rc::clone(&touch_start);
        let _ = use_event_listener(
            app_bar,
            leptos::ev::touchstart,
            move |event: web_sys::TouchEvent| {
                if let Some(touch) = event.touches().get(0) {
                    touch_start.set((f64::from(touch.client_x()), f64::from(touch.client_y())));
                }
            },
        );
    }

    let _ = use_event_listener(
        app_bar,
        leptos::ev::touchend,
        move |event: web_sys::TouchEvent| {
            let Some(touch) = event.changed_touches().get(0) else {
                return;
            };
            let (start_x, start_y) = touch_start.get();
            let delta_x = f64::from(touch.client_x()) - start_x;
            let delta_y = f64::from(touch.client_y()) - start_y;
            if delta_x.abs() < 40.0 || delta_x.abs() < delta_y.abs() {
                return;
            }
            if let Some(next) = step_session(
                &terminal_sessions.with_untracked(TerminalSessions::names),
                &active,
                delta_x < 0.0,
            ) {
                app_navigation.terminal.terminal(TerminalTarget {
                    name: next,
                    cwd: None,
                });
            }
        },
    );
}
