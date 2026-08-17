//! Floating terminal actions and live connection announcements.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use super::{
    super::terminal_state::{TerminalSession, TerminalSessionsContext, terminal_status_label},
    terminal_selection_interaction::TerminalSelectionInteraction,
};
use crate::shared::ui::{
    button::{Button, ButtonSize, ButtonVariant},
    dialog::use_dialog_control,
    floating_control::{FloatingControl, FloatingControlPlacement, FloatingToolbar},
    icon_button::{IconButton, IconButtonShape, IconButtonTone},
    lucide_icon::LucideIcon,
};

/// Renders the active terminal's palette or selection actions above the key tray.
#[component]
pub(in crate::views::terminal) fn TerminalFloatingActions() -> impl IntoView {
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let selection_interaction = expect_context::<TerminalSelectionInteraction>();
    let selecting = selection_interaction;

    view! {
        <span class="sr-only" aria-live="polite" role="status">
            {move || {
                terminal_sessions
                    .with(|sessions| {
                        terminal_sessions_ctx
                            .active_terminal
                            .get()
                            .as_ref()
                            .and_then(|name| sessions.find(name))
                            .map(|session| {
                                terminal_status_label(i18n.get_locale(), session.status())
                            })
                    })
            }}
        </span>
        {move || {
            let interactive = terminal_sessions
                .with(|sessions| {
                    terminal_sessions_ctx
                        .active_terminal
                        .get()
                        .as_ref()
                        .and_then(|name| sessions.find(name))
                        .is_some_and(TerminalSession::is_interactive)
                });
            if !interactive {
                ().into_any()
            } else if selecting.is_selecting() {
                view! {
                    <FloatingControl placement=FloatingControlPlacement::BottomEndAboveBar>
                        <TerminalSelectionActions />
                    </FloatingControl>
                }
                    .into_any()
            } else {
                view! {
                    <FloatingControl placement=FloatingControlPlacement::BottomEndAboveBar>
                        <TerminalCommandPaletteTrigger />
                    </FloatingControl>
                }
                    .into_any()
            }
        }}
    }
}

#[component]
fn TerminalSelectionActions() -> impl IntoView {
    let i18n = use_i18n();
    let selection_interaction = expect_context::<TerminalSelectionInteraction>();
    let pending_interaction = selection_interaction.clone();
    let copy_interaction = selection_interaction.clone();
    view! {
        <FloatingToolbar>
            <Button
                test_id=test_ids::TERMINAL_COPY_SELECTION.value()
                size=ButtonSize::Compact
                variant=ButtonVariant::AccentSubtle
                aria_label=t_string!(i18n, terminal_controls.copy_selection)
                disabled=Signal::derive(move || pending_interaction.is_copy_pending())
                on_click=Callback::new(move |()| copy_interaction.copy_selection())
            >
                <LucideIcon icon=icondata::LuCopy size=17 />
                {move || t_string!(i18n, common.copy)}
            </Button>
            <Button
                test_id=test_ids::TERMINAL_CANCEL_SELECTION.value()
                size=ButtonSize::Compact
                variant=ButtonVariant::Ghost
                aria_label=t_string!(i18n, terminal_controls.cancel_selection)
                on_click=Callback::new(move |()| selection_interaction.cancel_selection())
            >
                <LucideIcon icon=icondata::LuX size=17 />
                {move || t_string!(i18n, common.cancel)}
            </Button>
        </FloatingToolbar>
    }
}

#[component]
fn TerminalCommandPaletteTrigger() -> impl IntoView {
    let i18n = use_i18n();
    let dialog = use_dialog_control();
    let test_id = test_ids::TERMINAL_COMMAND_PALETTE.value();

    view! {
        <IconButton
            tone=IconButtonTone::Accent
            shape=IconButtonShape::Circle
            aria_label=t_string!(i18n, terminal_palette.title)
            test_id
            subdued=true
            on_click=Callback::new(move |()| dialog.open_from_trigger(test_id.to_owned()))
        >
            <LucideIcon icon=icondata::LuCommand size=20 />
        </IconButton>
    }
}
