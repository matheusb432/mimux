use leptos::prelude::*;
use leptos_router::hooks::{use_location, use_query_map};
use mimux_models::SessionName;

use super::{
    OpenTerminalSessions, TerminalSessionRendererHost, TerminalSessionState, TerminalTarget,
    terminal_model::open_tab,
    ui::{
        ScrollRoller, TerminalAppBar, TerminalCommandPalette, TerminalKeybar,
        TerminalSelectionInteraction, TerminalTabs,
    },
};
use crate::{
    entities::terminal_settings::TerminalSettingsContext,
    shared::{
        toast::ToastContext,
        ui::{DialogRoot, StatusState, TerminalScreen},
    },
};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct TerminalMount {
    name: SessionName,
    cwd: Option<String>,
}

#[component]
pub fn TerminalView() -> impl IntoView {
    let terminal_session_state = TerminalSessionState::new();
    provide_context(terminal_session_state);
    let query = use_query_map();
    let location = use_location();
    let route_target = Memo::new(move |_| {
        let name = query.with(|query| {
            query
                .get_str("term")
                .and_then(|name| SessionName::try_new(name.to_string()).ok())
        })?;
        Some(TerminalTarget {
            name,
            cwd: location.state.get().to_js_value().as_string(),
        })
    });
    let selected_target = RwSignal::new(route_target.get_untracked());
    Effect::new(move |_| selected_target.set(route_target.get()));

    let terminal_mount = Memo::new(move |_| {
        let target = selected_target.get()?;
        Some(TerminalMount {
            name: target.name,
            cwd: target.cwd,
        })
    });
    let active_terminal = Memo::new(move |_| selected_target.get().map(|target| target.name));

    view! {
        <TerminalScreen>
            {move || {
                terminal_mount
                    .get()
                    .is_none()
                    .then(|| {
                        view! {
                            <div class="order-2 flex-1 min-h-0">
                                <StatusState message="Terminal session not specified" />
                            </div>
                        }
                    })
            }} <Show when=move || active_terminal.get().is_some() fallback=|| ()>
                <TerminalTabs active=active_terminal />
            </Show>
            <For
                each=move || terminal_mount.get().into_iter()
                key=|mount| (mount.name.clone(), mount.cwd.clone())
                let:mount
            >
                <TerminalSession name=mount.name cwd=mount.cwd />
            </For>
        </TerminalScreen>
    }
}

/// Composes one terminal session's chrome around its renderer host.
#[component]
fn TerminalSession(name: SessionName, cwd: Option<String>) -> impl IntoView {
    let terminal_settings = expect_context::<TerminalSettingsContext>();
    let terminal_session_state = expect_context::<TerminalSessionState>();
    let toasts = expect_context::<ToastContext>();
    let selection_interaction = TerminalSelectionInteraction::new(terminal_session_state, toasts);

    // Register from an effect so route rendering never mutates its own tab signal.
    let open_terminals = expect_context::<OpenTerminalSessions>().0;
    let registered_name = name.clone();
    Effect::new(move |_| {
        let registered_name = registered_name.clone();
        open_terminals.update(|terminals| {
            open_tab(terminals, &registered_name);
        });
    });

    let app_bar_name = name.clone();
    let app_bar_selection = selection_interaction.clone();
    let palette_selection = selection_interaction.clone();

    view! {
        <DialogRoot>
            <TerminalAppBar
                active=app_bar_name.clone()
                selection_interaction=app_bar_selection.clone()
            />
            <TerminalSessionRendererHost
                session_name=name.clone()
                working_directory=cwd.clone()
                selection_interaction=selection_interaction.clone()
            />
            <div class="order-3 flex flex-col flex-none bg-surface border-t border-line">
                <TerminalKeybar />
            </div>
            <TerminalCommandPalette selection_interaction=palette_selection.clone() />
            {move || {
                if terminal_settings.settings.get().scroll_roller().is_enabled() {
                    view! { <ScrollRoller /> }.into_any()
                } else {
                    ().into_any()
                }
            }}
        </DialogRoot>
    }
}
