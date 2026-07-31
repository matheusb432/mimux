use leptos::prelude::*;
use leptos_router::hooks::{use_location, use_query_map};
use leptos_use::{UseTimeoutFnReturn, use_timeout_fn};
use models::SessionName;

use super::{
    OpenTerminalSessions, TerminalNavigation, TerminalSessionActions, TerminalSessionRendererHost,
    TerminalSessionState, TerminalTarget,
    terminal_model::open_tab,
    ui::{
        ScrollRoller, TerminalAppBar, TerminalCommandPalette, TerminalKeybar,
        TerminalSelectionInteraction, TerminalTabs,
    },
};
use crate::{
    entities::terminal_settings::TerminalSettingsContext,
    shared::{toast::ToastContext, ui::EmptyState},
};

const ROUTE_SYNC_DELAY_MS: f64 = 100.0;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct TerminalMount {
    name: SessionName,
    cwd: Option<String>,
    generation: u64,
}

#[component]
pub fn TerminalView() -> impl IntoView {
    let terminal_session_state = TerminalSessionState::new();
    provide_context(terminal_session_state);
    let query = use_query_map();
    let location = use_location();
    let mount_generation = RwSignal::new(0_u64);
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

    let application_navigation =
        use_context::<TerminalNavigation>().expect("TerminalNavigation ctx");
    let pending_route_target = RwSignal::new(None::<TerminalTarget>);
    let UseTimeoutFnReturn {
        start: start_route_sync,
        stop: stop_route_sync,
        ..
    } = use_timeout_fn(
        move |()| {
            if let Some(target) = pending_route_target.get_untracked() {
                application_navigation.open_terminal(target);
            }
        },
        ROUTE_SYNC_DELAY_MS,
    );
    let picker_navigation = application_navigation;
    let settings_navigation = application_navigation;
    provide_context(TerminalNavigation::new(
        Callback::new(move |()| picker_navigation.open_picker()),
        Callback::new(move |()| settings_navigation.open_settings()),
        Callback::new(move |target: TerminalTarget| {
            selected_target.set(Some(target.clone()));
            pending_route_target.set(Some(target));
            stop_route_sync();
            start_route_sync(());
        }),
    ));

    provide_context(TerminalSessionActions::new(Callback::new(move |()| {
        mount_generation.update(|generation| {
            *generation = generation.wrapping_add(1);
        });
    })));
    let terminal_mount = Memo::new(move |_| {
        let target = selected_target.get()?;
        Some(TerminalMount {
            name: target.name,
            cwd: target.cwd,
            generation: mount_generation.get(),
        })
    });
    let active_terminal = Memo::new(move |_| selected_target.get().map(|target| target.name));

    view! {
        <div class="screen terminal-screen">
            {move || {
                terminal_mount
                    .get()
                    .is_none()
                    .then(|| {
                        view! {
                            <div class="order-2 flex-1 min-h-0">
                                <EmptyState>"terminal session not specified"</EmptyState>
                            </div>
                        }
                    })
            }} <Show when=move || active_terminal.get().is_some() fallback=|| ()>
                <TerminalTabs active=active_terminal />
            </Show>
            <For
                each=move || terminal_mount.get().into_iter()
                key=|mount| (mount.name.clone(), mount.cwd.clone(), mount.generation)
                let:mount
            >
                <TerminalSession name=mount.name cwd=mount.cwd />
            </For>
        </div>
    }
}

/// Composes one terminal session's chrome around its renderer host.
#[component]
fn TerminalSession(name: SessionName, cwd: Option<String>) -> impl IntoView {
    let terminal_settings =
        use_context::<TerminalSettingsContext>().expect("TerminalSettingsContext");
    let terminal_session_state =
        use_context::<TerminalSessionState>().expect("TerminalSessionState");
    let toasts = use_context::<ToastContext>().expect("ToastContext");
    let selection_interaction = TerminalSelectionInteraction::new(terminal_session_state, toasts);

    // Register from an effect so route rendering never mutates its own tab signal.
    let open_terminals = use_context::<OpenTerminalSessions>()
        .expect("OpenTerminalSessions")
        .0;
    let registered_name = name.clone();
    Effect::new(move |_| {
        let registered_name = registered_name.clone();
        open_terminals.update(|terminals| {
            open_tab(terminals, &registered_name);
        });
    });

    let app_bar_name = name.clone();
    let app_bar_selection = selection_interaction.clone();

    view! {
        <>
            <TerminalAppBar active=app_bar_name selection_interaction=app_bar_selection />
            <TerminalSessionRendererHost
                session_name=name
                working_directory=cwd
                selection_interaction=selection_interaction
            />
            <div class="order-3 flex flex-col flex-none bg-surface border-t border-line">
                <TerminalKeybar />
            </div>
            <TerminalCommandPalette />
            {move || {
                if terminal_settings.settings.get().scroll_roller().is_enabled() {
                    view! { <ScrollRoller /> }.into_any()
                } else {
                    ().into_any()
                }
            }}
        </>
    }
}
