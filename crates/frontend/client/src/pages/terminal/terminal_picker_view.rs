use leptos::prelude::*;
use models::SessionName;

use super::{
    OpenTerminalSessions, TerminalNavigation, TerminalSessionLabels, TerminalTarget,
    terminal_model::visible_tabs,
};
use crate::{
    entities::profiles::{
        ProjectAppearanceMark, invalidate_profile_queries, use_get_profiles, use_get_projects,
    },
    shared::ui::{AppBar, EmptyState, Eyebrow, HeaderIconButton, LucideIcon, ScreenBody},
};

/// Lists profile and ad-hoc tabs and offers a new home-directory shell.
#[component]
#[expect(
    clippy::too_many_lines,
    reason = "the picker keeps its one list-row rendering boundary next to the reactive resources it reads"
)]
pub fn TerminalPickerView() -> impl IntoView {
    let navigation = use_context::<TerminalNavigation>().expect("TerminalNavigation ctx");
    let profiles_resource = use_get_profiles();
    let open_terminals = use_context::<OpenTerminalSessions>()
        .expect("OpenTerminalSessions")
        .0;
    let terminal_labels = use_context::<TerminalSessionLabels>()
        .expect("TerminalSessionLabels")
        .0;
    let projects_resource = use_get_projects();

    let visible = move || {
        let profiles = profiles_resource.get().and_then(Result::ok);
        let active_profile = profiles.as_ref().and_then(models::Profiles::active_profile);
        let open_tabs = open_terminals.get();
        visible_tabs(active_profile.map(models::Profile::projects), &open_tabs)
    };
    let label_for = move |id: SessionName| {
        terminal_labels
            .get()
            .get(&id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    };
    // Display home until the server reports the shell's first working directory.
    let on_new_shell = move |()| {
        let id = new_shell_name();
        terminal_labels.update(|labels| {
            labels.insert(id.clone(), "~".to_string());
        });
        navigation.open_terminal(TerminalTarget {
            name: id,
            cwd: None,
        });
    };

    view! {
        <div class="screen">
            <AppBar title="Terminal">
                <div class="ml-auto flex items-center gap-1">
                    <HeaderIconButton
                        aria_label="New shell"
                        on_click=Callback::new(move |()| on_new_shell(()))
                    >
                        <LucideIcon icon=icondata::LuPlus size=22 />
                    </HeaderIconButton>
                    <HeaderIconButton
                        aria_label="Settings"
                        on_click=Callback::new(move |()| navigation.open_settings())
                    >
                        <LucideIcon icon=icondata::LuSettings size=21 />
                    </HeaderIconButton>
                </div>
            </AppBar>
            <ScreenBody class="flex-1 overflow-auto min-h-0 flex flex-col px-3 pb-3.5 [&>*]:shrink-0">
                <Eyebrow>"projects & shells"</Eyebrow>
                {move || {
                    profiles_resource
                        .get()
                        .and_then(Result::err)
                        .map(|error| {
                            view! {
                                <EmptyState>
                                    <span class="block">{error.to_string()}</span>
                                    <button
                                        type="button"
                                        class="mt-3 rounded-[9px] border border-line bg-surface px-4 py-[9px] text-xs font-semibold text-accent [font:inherit] cursor-pointer"
                                        on:click=move |_| {
                                            invalidate_profile_queries();
                                        }
                                    >
                                        "Retry"
                                    </button>
                                </EmptyState>
                            }
                        })
                }}
                {move || {
                    if visible().is_empty() {
                        view! {
                            <EmptyState>"No tabs yet — open a shell from the header."</EmptyState>
                        }
                            .into_any()
                    } else {
                        view! {
                            <div class="overflow-hidden border-y border-line">
                                <For each=visible key=|tab| (tab.name.clone(), tab.is_open) let:tab>
                                    {
                                        let target = tab.name.clone();
                                        let id = tab.name.clone();
                                        let appearance_name = id.clone();
                                        let path_name = id.clone();
                                        let tab_name_attribute = id.clone();
                                        view! {
                                            <button
                                                class="sess-row group flex w-full min-h-[56px] items-center gap-3 text-left cursor-pointer text-inherit [font:inherit] border-0 border-b last:border-b-0 border-line bg-transparent py-1.5 px-1 hover:bg-surface/60 focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent"
                                                data-tab-name=tab_name_attribute.to_string()
                                                on:click=move |_| {
                                                    navigation
                                                        .open_terminal(TerminalTarget {
                                                            name: target.clone(),
                                                            cwd: None,
                                                        });
                                                }
                                            >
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
                                                                    **project_session_name == appearance_name
                                                                })?;
                                                            profile.project_appearance(project_session_name)
                                                        })
                                                        .map_or_else(
                                                            || {
                                                                view! {
                                                                    <span
                                                                        class="grid h-[38px] w-[38px] place-items-center rounded-[10px] bg-surface2 text-accent"
                                                                        aria-hidden="true"
                                                                    >
                                                                        <LucideIcon icon=icondata::LuSquareTerminal size=20 />
                                                                    </span>
                                                                }
                                                                    .into_any()
                                                            },
                                                            |appearance| {
                                                                view! {
                                                                    <ProjectAppearanceMark appearance=appearance size=20 />
                                                                }
                                                                    .into_any()
                                                            },
                                                        )
                                                }}
                                                <span class="min-w-0 flex-1">
                                                    <span class="block truncate text-[13.5px] font-semibold tracking-[-0.01em]">
                                                        {
                                                            let id = id.clone();
                                                            move || label_for(id.clone())
                                                        }
                                                    </span>
                                                    <span class="mt-0.5 block truncate font-mono text-[11px] text-faint">
                                                        {move || {
                                                            projects_resource
                                                                .get()
                                                                .and_then(Result::ok)
                                                                .and_then(|projects| {
                                                                    projects
                                                                        .iter()
                                                                        .find(|project| { project.session_name() == &path_name })
                                                                        .map(|project| { project.path().display().to_string() })
                                                                })
                                                                .unwrap_or_else(|| {
                                                                    if tab.is_open {
                                                                        "Open shell".to_string()
                                                                    } else {
                                                                        "Project".to_string()
                                                                    }
                                                                })
                                                        }}
                                                    </span>
                                                </span>
                                                <span
                                                    class="h-2 w-2 shrink-0 rounded-full"
                                                    class:bg-accent=tab.is_open
                                                    class:bg-faint=!tab.is_open
                                                    aria-label=if tab.is_open { "Open" } else { "Ready" }
                                                ></span>
                                                <LucideIcon icon=icondata::LuChevronRight size=18 />
                                            </button>
                                        }
                                    }
                                </For>
                            </div>
                        }
                            .into_any()
                    }
                }}
            </ScreenBody>
        </div>
    }
}

fn new_shell_name() -> SessionName {
    SessionName::try_new(format!("shell-{:016x}", js_sys::Math::random().to_bits()))
        .expect("formatted shell identity is valid")
}
