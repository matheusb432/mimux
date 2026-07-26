use biji_ui::components::dialog;
use leptos::prelude::*;
use wire::ProjectDto;

use crate::{
    shared::ui::{Badge, DialogActionButton, DialogActions, DialogCard, DialogIntro, EmptyState},
    tab_profiles::{TabProfilesCtx, api},
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProjectChoice {
    tab: String,
    path: String,
    already_added: bool,
}

fn project_choices(projects: &[ProjectDto], profile_tabs: &[String]) -> Vec<ProjectChoice> {
    projects
        .iter()
        .map(|project| ProjectChoice {
            tab: project.tab.clone(),
            path: project.path.clone(),
            already_added: profile_tabs.contains(&project.tab),
        })
        .collect()
}

fn choice_matches_filter(choice: &ProjectChoice, filter: &str) -> bool {
    let filter = filter.trim().to_lowercase();
    filter.is_empty()
        || choice.tab.to_lowercase().contains(&filter)
        || choice.path.to_lowercase().contains(&filter)
}

#[component]
pub(super) fn AddTabDialog(profile: String, profile_tabs: Signal<Vec<String>>) -> impl IntoView {
    let profile = RwSignal::new(profile);

    view! {
        <dialog::Root class="flex-1">
            <dialog::Trigger class="w-full text-center bg-transparent border border-dashed border-line rounded-[7px] text-accent cursor-pointer text-[11px] font-semibold py-1.5 px-2.5 hover:border-accent">
                "+ Add tab"
            </dialog::Trigger>
            <dialog::Overlay class="fixed inset-0 bg-[rgba(4,8,20,0.6)] z-20" />
            <dialog::Content class="fixed inset-0 z-[21] flex items-center justify-center p-5">
                <DialogCard>
                    <AddTabForm profile=profile profile_tabs=profile_tabs />
                </DialogCard>
            </dialog::Content>
        </dialog::Root>
    }
}

#[component]
fn AddTabForm(profile: RwSignal<String>, profile_tabs: Signal<Vec<String>>) -> impl IntoView {
    let profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
    let dialog = dialog::use_dialog();
    let projects = LocalResource::new(|| async { api::fetch_projects().await });
    let filter = RwSignal::new(String::new());
    let selection = RwSignal::new(Vec::<String>::new());
    let selection_empty = Signal::derive(move || selection.with(Vec::is_empty));

    let submit = Callback::new(move |()| {
        let tabs = selection.get_untracked();
        if tabs.is_empty() {
            return;
        }
        profiles.add_tabs.run((profile.get_untracked(), tabs));
        selection.set(Vec::new());
        dialog.close();
    });

    view! {
        <DialogIntro
            title=format!("Add tabs to \"{}\"", profile.get_untracked())
            description="Pick tracked projects. Each becomes a tab that opens in that project."
        />
        {move || match projects.get() {
            None => view! { <EmptyState>"loading..."</EmptyState> }.into_any(),
            Some(None) => {
                view! {
                    <PickerMessage
                        title="Couldn't load tracked projects"
                        detail="Close this dialog and try again."
                    />
                    <CloseActions />
                }
                    .into_any()
            }
            Some(Some(projects)) if projects.is_empty() => {
                view! {
                    <PickerMessage
                        title="No tracked projects"
                        detail="Projects come from the project tracker on the host. Ad-hoc shells stay available from \"+ new shell\" on the terminal page."
                    />
                    <CloseActions />
                }
                    .into_any()
            }
            Some(Some(projects)) => {
                let choices = project_choices(&projects, &profile_tabs.get());
                view! {
                    <label class="block mb-2.5">
                        <span class="sr-only">"Filter projects"</span>
                        <input
                            class="w-full bg-bg border border-line rounded-[9px] text-text text-[15px] py-[11px] px-3 focus:outline-none focus:border-accent"
                            placeholder="Filter projects"
                            autofocus
                            prop:value=move || filter.get()
                            on:input=move |event| filter.set(event_target_value(&event))
                        />
                    </label>
                    <div class="max-h-72 overflow-auto mb-3.5">
                        {move || {
                            let filter = filter.get();
                            let choices_filtered = choices
                                .iter()
                                .filter(|choice| choice_matches_filter(choice, &filter))
                                .cloned()
                                .collect::<Vec<_>>();
                            if choices_filtered.is_empty() {
                                view! {
                                    <div class="text-center text-faint text-[13px] py-7 px-3 border border-dashed border-line rounded-[9px]">
                                        "No projects match this filter."
                                    </div>
                                }
                                    .into_any()
                            } else {
                                view! {
                                    <div class="flex flex-col gap-1.5">
                                        <For
                                            each=move || choices_filtered.clone()
                                            key=|choice| choice.tab.clone()
                                            let:choice
                                        >
                                            <ProjectChoiceRow choice=choice selection=selection />
                                        </For>
                                    </div>
                                }
                                    .into_any()
                            }
                        }}
                    </div>
                    <DialogActions>
                        <dialog::Close class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-bg border-line text-text">
                            "Cancel"
                        </dialog::Close>
                        <DialogActionButton disabled=selection_empty on_click=submit>
                            {move || {
                                let count = selection.with(Vec::len);
                                match count {
                                    0 => "Add".to_string(),
                                    1 => "Add 1 tab".to_string(),
                                    _ => format!("Add {count} tabs"),
                                }
                            }}
                        </DialogActionButton>
                    </DialogActions>
                }
                    .into_any()
            }
        }}
    }
}

#[component]
fn ProjectChoiceRow(choice: ProjectChoice, selection: RwSignal<Vec<String>>) -> impl IntoView {
    let already_added = choice.already_added;
    let tab_for_selected = choice.tab.clone();
    let selected = Signal::derive(move || selection.with(|tabs| tabs.contains(&tab_for_selected)));
    let tab_for_toggle = choice.tab.clone();

    view! {
        <button
            type="button"
            class="flex items-center gap-2.5 w-full text-left border border-line bg-bg rounded-[9px] py-[9px] px-2.5 enabled:cursor-pointer disabled:opacity-55 disabled:cursor-default"
            class:border-accent=move || selected.get()
            prop:disabled=already_added
            aria-pressed=move || selected.get().to_string()
            on:click=move |_| {
                selection
                    .update(|tabs| {
                        if let Some(position) = tabs.iter().position(|tab| tab == &tab_for_toggle) {
                            tabs.remove(position);
                        } else {
                            tabs.push(tab_for_toggle.clone());
                        }
                    });
            }
        >
            <span class="flex-1 min-w-0">
                <span class="block font-mono text-[12.5px] font-semibold">{choice.tab}</span>
                <span class="block text-[11px] text-faint overflow-hidden text-ellipsis whitespace-nowrap">
                    {choice.path}
                </span>
            </span>
            {if already_added {
                view! { <Badge>"added"</Badge> }.into_any()
            } else {
                view! {
                    <span class=move || {
                        if selected.get() {
                            "w-5 h-5 flex-none grid place-items-center rounded-full border-2 border-accent bg-accent text-bg text-xs font-bold"
                        } else {
                            "w-5 h-5 flex-none grid place-items-center rounded-full border-2 border-faint bg-transparent text-transparent text-xs font-bold"
                        }
                    }>"\u{2713}"</span>
                }
                    .into_any()
            }}
        </button>
    }
}

#[component]
fn PickerMessage(#[prop(into)] title: String, #[prop(into)] detail: String) -> impl IntoView {
    view! {
        <div class="text-center text-faint text-[13px] py-7 px-3 border border-dashed border-line rounded-[9px] mb-3.5">
            <p>{title}</p>
            <p class="text-[11.5px] mt-1.5">{detail}</p>
        </div>
    }
}

#[component]
fn CloseActions() -> impl IntoView {
    view! {
        <DialogActions>
            <dialog::Close class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-bg border-line text-text">
                "Close"
            </dialog::Close>
        </DialogActions>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(tab: &str, path: &str) -> ProjectChoice {
        ProjectChoice {
            tab: tab.into(),
            path: path.into(),
            already_added: false,
        }
    }

    #[test]
    fn project_choices_mark_tabs_already_in_the_profile() {
        let projects = vec![
            ProjectDto {
                tab: "loom".into(),
                path: "/home/user/projects/loom".into(),
            },
            ProjectDto {
                tab: "sapp".into(),
                path: "/home/user/projects/mimux".into(),
            },
        ];

        assert_eq!(
            project_choices(&projects, &["sapp".into()]),
            vec![
                ProjectChoice {
                    tab: "loom".into(),
                    path: "/home/user/projects/loom".into(),
                    already_added: false,
                },
                ProjectChoice {
                    tab: "sapp".into(),
                    path: "/home/user/projects/mimux".into(),
                    already_added: true,
                },
            ]
        );
    }

    #[test]
    fn project_filter_matches_tab_or_path_without_case_sensitivity() {
        let project = choice("SAPP", "/home/user/projects/mimux");

        assert!(choice_matches_filter(&project, ""));
        assert!(choice_matches_filter(&project, "sapp"));
        assert!(choice_matches_filter(&project, "SSH-AGENT"));
        assert!(!choice_matches_filter(&project, "notes"));
    }
}
