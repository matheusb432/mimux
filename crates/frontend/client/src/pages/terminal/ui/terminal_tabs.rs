//! Terminal tab-strip presentation and close controls.

use leptos::{portal::Portal, prelude::*, task::spawn_local};
use models::SessionName;

use super::super::{
    OpenTerminalSessions, TerminalNavigation, TerminalSessionLabels, TerminalSessionState,
    TerminalTarget,
    terminal_model::{close_tab, next_active, visible_tabs},
};
use crate::{
    entities::profiles::{ProjectAppearanceMark, use_get_profiles},
    shared::ui::{DialogActionButton, DialogActions, DialogCard, DialogIntro, LucideIcon},
};

/// Renders profile-ordered terminal tabs and their close controls.
///
/// Only the active tab owns a PTY. Closing its plain shell requires confirmation; attachments and
/// inactive tabs close immediately.
#[component]
pub(in crate::pages::terminal) fn TerminalTabs(active: Memo<Option<SessionName>>) -> impl IntoView {
    let navigation = use_context::<TerminalNavigation>().expect("TerminalNavigation ctx");
    let open_terminals = use_context::<OpenTerminalSessions>()
        .expect("OpenTerminalSessions")
        .0;
    let profiles_resource = use_get_profiles();
    let visible_terminal_tabs = move || {
        let profiles = profiles_resource.get().and_then(Result::ok);
        let active_profile = profiles.as_ref().and_then(models::Profiles::active_profile);
        let open_tabs = open_terminals.get();
        visible_tabs(active_profile.map(models::Profile::projects), &open_tabs)
    };

    view! {
        <nav class="termtabs order-1 flex items-stretch gap-[5px] flex-none overflow-x-auto border-b border-line bg-surface py-[5px] px-1.5 [-webkit-overflow-scrolling:touch]">
            <For each=visible_terminal_tabs key=|tab| tab.name.clone() let:tab>
                <TerminalTab name=tab.name active />
            </For>
            <button
                type="button"
                class="grid h-[37px] w-[37px] flex-none place-items-center rounded-lg border border-dashed border-line bg-bg text-dim cursor-pointer hover:text-text hover:border-accent focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                aria-label="Open another terminal"
                on:click=move |_| navigation.open_picker()
            >
                <LucideIcon icon=icondata::LuPlus size=18 />
            </button>
        </nav>
    }
}

#[component]
fn TerminalTab(name: SessionName, active: Memo<Option<SessionName>>) -> impl IntoView {
    let navigation = use_context::<TerminalNavigation>().expect("TerminalNavigation ctx");
    let open_terminals = use_context::<OpenTerminalSessions>()
        .expect("OpenTerminalSessions")
        .0;
    let terminal_labels = use_context::<TerminalSessionLabels>()
        .expect("TerminalSessionLabels")
        .0;
    let open_terminal_name = name.clone();
    let is_open =
        Memo::new(move |_| open_terminals.with(|open| open.contains(&open_terminal_name)));
    let active_terminal_name = name.clone();
    let is_active =
        Memo::new(move |_| active.with(|active| active.as_ref() == Some(&active_terminal_name)));
    let tab_name = name;
    let terminal_to_close = tab_name.clone();
    let close_terminal_tab = Callback::new(move |terminal_to_close: SessionName| {
        let next = next_active(&open_terminals.get(), &terminal_to_close);
        let closed_active_terminal = is_active.get_untracked();
        // Defer mutation until the handler unwinds; synchronous navigation disposes this reactive
        // scope reentrantly.
        spawn_local(async move {
            open_terminals.update(|terminals| close_tab(terminals, &terminal_to_close));
            terminal_labels.update(|labels| {
                labels.remove(&terminal_to_close);
            });
            if closed_active_terminal {
                match next {
                    Some(name) => navigation.open_terminal(TerminalTarget { name, cwd: None }),
                    None => navigation.open_picker(),
                }
            }
        });
    });

    view! {
        <div
            data-terminal-tab=""
            data-tab-name=tab_name.to_string()
            class="flex items-center flex-none max-w-44 border rounded-lg pl-1"
            class=("border-accent", move || is_active.get())
            class=("border-line", move || !is_active.get())
            class=("bg-bg", move || is_open.get())
            class=("bg-transparent border-dashed", move || !is_open.get())
        >
            <TerminalTabTrigger name=tab_name.clone() is_open is_active />
            <TerminalTabClose
                name=terminal_to_close
                is_open
                is_active
                on_close=close_terminal_tab
            />
        </div>
    }
}

#[component]
fn TerminalTabAppearance(name: SessionName) -> impl IntoView {
    let profiles_resource = use_get_profiles();

    view! {
        {move || {
            profiles_resource
                .get()
                .and_then(Result::ok)
                .and_then(|profiles| {
                    let profile = profiles.active_profile()?;
                    let project_session_name = profile
                        .projects()
                        .iter()
                        .find(|project_session_name| {
                            project_session_name.as_ref() == name.as_ref()
                        })?;
                    profile.project_appearance(project_session_name)
                })
                .map_or_else(
                    || {
                        view! {
                            <span class="grid h-[33px] w-[33px] shrink-0 place-items-center rounded-[9px] bg-surface2 text-accent">
                                <LucideIcon icon=icondata::LuSquareTerminal size=16 />
                            </span>
                        }
                            .into_any()
                    },
                    |appearance| {
                        view! { <ProjectAppearanceMark appearance=appearance size=15 /> }.into_any()
                    },
                )
        }}
    }
}

#[component]
fn TerminalTabTrigger(
    name: SessionName,
    is_open: Memo<bool>,
    is_active: Memo<bool>,
) -> impl IntoView {
    let navigation = use_context::<TerminalNavigation>().expect("TerminalNavigation ctx");
    let terminal_labels = use_context::<TerminalSessionLabels>()
        .expect("TerminalSessionLabels")
        .0;
    let terminal_to_open = name.clone();
    let label_name = name.clone();
    let aria_label = format!("Open terminal tab {name}");
    let label = move || {
        terminal_labels
            .get()
            .get(&label_name)
            .cloned()
            .unwrap_or_else(|| label_name.to_string())
    };

    view! {
        <button
            type="button"
            class="flex min-w-0 items-center bg-transparent border-0 cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent"
            class=("text-accent", move || is_active.get())
            class=("text-dim", move || is_open.get() && !is_active.get())
            class=("text-faint", move || !is_open.get())
            aria-label=aria_label
            on:click=move |_| {
                navigation
                    .open_terminal(TerminalTarget {
                        name: terminal_to_open.clone(),
                        cwd: None,
                    });
            }
        >
            <TerminalTabAppearance name=name />
            <span class="min-w-0 max-w-[104px] overflow-hidden text-ellipsis whitespace-nowrap py-[9px] pr-1.5 pl-2 text-xs font-semibold">
                {label}
            </span>
        </button>
    }
}

#[component]
fn TerminalTabClose(
    name: SessionName,
    is_open: Memo<bool>,
    is_active: Memo<bool>,
    on_close: Callback<SessionName>,
) -> impl IntoView {
    let terminal_session_state =
        use_context::<TerminalSessionState>().expect("TerminalSessionState");

    view! {
        {move || {
            let name = name.clone();
            if !is_open.get() {
                view! {
                    <TabCloseButton
                        aria_label="Close terminal tab"
                        disabled=true
                        invisible=true
                        on_click=Callback::new(move |()| on_close.run(name.clone()))
                    />
                }
                    .into_any()
            } else if is_active.get() && terminal_session_state.attach_mode.get() == Some(false) {
                // The mode frame arrives after render, so the active tab's close policy stays reactive.
                view! { <ConfirmCloseButton name on_confirm=on_close /> }
                    .into_any()
            } else {
                view! {
                    <TabCloseButton
                        aria_label="Close terminal tab"
                        on_click=Callback::new(move |()| on_close.run(name.clone()))
                    />
                }
                    .into_any()
            }
        }}
    }
    .into_any()
}

#[component]
fn ConfirmCloseButton(name: SessionName, on_confirm: Callback<SessionName>) -> impl IntoView {
    let confirming = RwSignal::new(false);

    view! {
        <>
            <TabCloseButton
                aria_label="Close terminal tab"
                danger=true
                on_click=Callback::new(move |()| confirming.set(true))
            />
            {move || {
                if confirming.get() {
                    let name = name.clone();
                    // Portal to <body>: the tab strip is a composited touch scroller whose WebKit
                    // stacking context pins descendant fixed overlays under the terminal layers.
                    view! {
                        <Portal>
                            <div class="fixed inset-0 bg-[rgba(4,8,20,0.6)] z-20"></div>
                            <div class="fixed inset-0 z-[21] flex items-center justify-center p-5">
                                {
                                    let name = name.clone();
                                    view! {
                                        <DialogCard role="dialog" aria_modal=true>
                                            <DialogIntro
                                                title="Close shell?"
                                                description="Closing this tab ends the shell \u{2014} anything running in it stops."
                                            />
                                            <DialogActions>
                                                <button
                                                    class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-bg border-line text-text"
                                                    on:click=move |_| confirming.set(false)
                                                >
                                                    "Cancel"
                                                </button>
                                                <DialogActionButton
                                                    danger=true
                                                    on_click=Callback::new(move |()| {
                                                        on_confirm.run(name.clone());
                                                    })
                                                >
                                                    "Close"
                                                </DialogActionButton>
                                            </DialogActions>
                                        </DialogCard>
                                    }
                                }
                            </div>
                        </Portal>
                    }
                        .into_any()
                } else {
                    ().into_any()
                }
            }}
        </>
    }
}

#[component]
fn TabCloseButton(
    #[prop(into)] aria_label: String,
    #[prop(optional)] danger: bool,
    #[prop(optional)] disabled: bool,
    #[prop(optional)] invisible: bool,
    on_click: Callback<()>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="grid h-6 w-6 flex-none place-items-center bg-transparent border-0 text-faint cursor-pointer leading-none focus:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:cursor-default"
            class=("hover:text-danger", danger)
            class=("hover:text-text", !danger)
            class=("invisible", invisible)
            aria-label=aria_label
            disabled=disabled
            on:click=move |_| on_click.run(())
        >
            <LucideIcon icon=icondata::LuX size=15 />
        </button>
    }
}
