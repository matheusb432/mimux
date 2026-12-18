use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{list_projects_error_message, use_i18n};
use mimux_models::{PROFILE_PROJECTS_MAX, ProfileName, Project, ProjectAppearance, ProjectId};

use super::{
    ProfileProjectsEditorState, project_gesture::ReorderPreview, project_row::ProfileProjectRow,
    use_project_gesture::ProjectReorder,
};
use crate::{
    shared::{
        grpc::report_request_error,
        ui::{
            badge::{Badge, BadgeTone},
            disclosure::{use_disclosure_with_initial, use_presence},
            eyebrow::Eyebrow,
            icon_button::IconButton,
            lucide_icon::LucideIcon,
            notice_panel::NoticePanel,
            search_input::{SearchInput, SearchInputTrigger, use_search_input},
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::{
        profiles::api::query::invalidate_profile_queries,
        projects::api::query::{invalidate_project_queries, use_list_projects},
    },
};

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(crate) enum ProfileProjectsEditorPresentation {
    #[default]
    Embedded,
    Dialog,
}

impl ProfileProjectsEditorPresentation {
    const fn value(self) -> &'static str {
        match self {
            Self::Embedded => "embedded",
            Self::Dialog => "dialog",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ProfileProjectEntry {
    project_id: ProjectId,
    display_name: String,
    path: Option<String>,
    appearance: Option<ProjectAppearance>,
}

#[component]
#[expect(
    clippy::too_many_lines,
    reason = "the editor keeps one reactive catalog-state rendering boundary"
)]
pub(crate) fn ProfileProjectsEditor(
    profile_name: ProfileName,
    state: ProfileProjectsEditorState,
    pending: Signal<bool>,
    #[prop(optional)] presentation: ProfileProjectsEditorPresentation,
) -> impl IntoView {
    let i18n = use_i18n();
    let catalog = use_list_projects();
    let filter = RwSignal::new(String::new());
    let search = use_search_input();
    Effect::new(move |_| {
        state.reset_revision();
        filter.set(String::new());
        search.dismiss();
    });

    view! {
        <fieldset
            class="profile-projects-editor"
            data-presentation=presentation.value()
            disabled=move || pending.get()
            aria-busy=move || pending.get().to_string()
        >
            <div
                class="profile-projects-toolbar"
                on:keydown=move |event| {
                    if event.key() == "Escape" && search.is_open_untracked() {
                        event.prevent_default();
                        event.stop_propagation();
                        filter.set(String::new());
                        search.close();
                    }
                }
            >
                <Eyebrow>{t_string!(i18n, profile_detail.projects_eyebrow)}</Eyebrow>
                <span class="profile-projects-capacity">
                    {move || {
                        td_string!(
                            i18n.get_locale(),
                            profile_projects.capacity,
                            count = state.project_ids().len(),
                            max = PROFILE_PROJECTS_MAX
                        )
                    }}
                </span>
                <Show when=move || state.dirty()>
                    <Badge tone=BadgeTone::Accent>
                        {t_string!(i18n, profile_detail.projects_unsaved)}
                    </Badge>
                </Show>
                <SearchInputTrigger
                    controller=search
                    aria_label=t_string!(i18n, profile_projects.search)
                    test_id="profile-projects-search-trigger"
                    disabled=pending
                />
                <ProfileProjectsHelp />
                <div class="profile-projects-search">
                    <SearchInput
                        controller=search
                        query=filter
                        submitting=pending
                        placeholder=t_string!(i18n, profile_projects.filter)
                        aria_label=t_string!(i18n, profile_projects.filter)
                        close_aria_label=t_string!(i18n, profile_projects.close_search)
                        input_test_id="profile-projects-search-input"
                        close_test_id="profile-projects-search-close"
                    />
                </div>
            </div>
            <div class="profile-projects-results">
                <Transition fallback=move || {
                    view! {
                        <StatusState
                            message=t_string!(i18n, profile_projects.loading)
                            variant=StatusStateVariant::Loading
                        />
                    }
                }>
                    {move || match catalog.get() {
                        None => ().into_any(),
                        Some(Err(error)) => {
                            view! {
                                <div class="profile-projects-message">
                                    <NoticePanel>
                                        <p>{t_string!(i18n, profile_projects.load_failed)}</p>
                                        <p class="profile-projects-message-detail">
                                            {report_request_error(
                                                "loading tracked projects failed",
                                                i18n.get_locale(),
                                                &error,
                                                list_projects_error_message,
                                            )}
                                        </p>
                                    </NoticePanel>
                                    <IconButton
                                        aria_label=t_string!(i18n, common.retry)
                                        on_click=Callback::new(move |()| {
                                            invalidate_project_queries();
                                            invalidate_profile_queries();
                                        })
                                    >
                                        <LucideIcon icon=icondata::LuRotateCw size=20 />
                                    </IconButton>
                                </div>
                            }
                                .into_any()
                        }
                        Some(Ok(projects)) => {
                            let projects = StoredValue::new(projects);
                            let profile_name = StoredValue::new(profile_name.clone());
                            let entries = Memo::new(move |_| {
                                projects
                                    .with_value(|projects| project_entries(
                                        projects,
                                        &state.project_ids(),
                                        &filter.get(),
                                    ))
                            });
                            view! {
                                <Show when=move || {
                                    entries
                                        .with(|(selected, available)| {
                                            selected.is_empty() && available.is_empty()
                                        })
                                }>
                                    {move || {
                                        let no_matches = !filter.get().trim().is_empty();
                                        view! {
                                            <StatusState
                                                message=if no_matches {
                                                    t_string!(i18n, profile_projects.no_matches).to_owned()
                                                } else {
                                                    t_string!(i18n, profile_projects.no_tracked).to_owned()
                                                }
                                                detail=(!no_matches)
                                                    .then(|| {
                                                        t_string!(i18n, profile_projects.no_tracked_detail)
                                                            .to_owned()
                                                    })
                                                variant=StatusStateVariant::Empty
                                            />
                                        }
                                    }}
                                </Show>
                                <Show when=move || {
                                    entries
                                        .with(|(selected, available)| {
                                            !selected.is_empty() || !available.is_empty()
                                        })
                                }>
                                    <ProjectSection
                                        label=t_string!(i18n, profile_projects.in_profile)
                                            .to_owned()
                                        empty_message=t_string!(
                                            i18n,
                                                profile_projects.profile_empty
                                        )
                                            .to_owned()
                                        entries=Memo::new(move |_| {
                                                entries.with(|entries| entries.0.clone())
                                            })
                                            .into()
                                        selected=true
                                        state
                                        profile_name=profile_name.get_value()
                                        pending
                                    />
                                    <ProjectSection
                                        label=t_string!(i18n, profile_projects.available).to_owned()
                                        empty_message=t_string!(
                                            i18n,
                                                profile_projects.available_empty
                                        )
                                            .to_owned()
                                        entries=Memo::new(move |_| {
                                                entries.with(|entries| entries.1.clone())
                                            })
                                            .into()
                                        selected=false
                                        state
                                        profile_name=profile_name.get_value()
                                        pending
                                    />
                                </Show>
                            }
                                .into_any()
                        }
                    }}
                </Transition>
            </div>
        </fieldset>
    }
}

#[component]
fn ProjectSection(
    label: String,
    empty_message: String,
    entries: Signal<Vec<ProfileProjectEntry>>,
    selected: bool,
    state: ProfileProjectsEditorState,
    profile_name: ProfileName,
    pending: Signal<bool>,
) -> impl IntoView {
    let preview = RwSignal::new(None::<ReorderPreview>);
    let order = Signal::derive(move || {
        entries.with(|entries| {
            entries
                .iter()
                .map(|entry| entry.project_id.clone())
                .collect()
        })
    });
    let reorder = ProjectReorder { order, preview };
    let label_for_aria = label.clone();
    let profile_name = StoredValue::new(profile_name);
    view! {
        <section class="profile-projects-section">
            <h3 class="profile-projects-section-label">{label}</h3>
            <Show when=move || entries.with(Vec::is_empty)>
                <p class="profile-projects-section-empty">{empty_message.clone()}</p>
            </Show>
            <div class="profile-projects-list" role="list" aria-label=label_for_aria>
                <For each=move || entries.get() key=|entry| entry.project_id.clone() let:entry>
                    <ProfileProjectRow
                        reorder
                        state
                        profile_name=profile_name.get_value()
                        project_id=entry.project_id
                        display_name=entry.display_name
                        path=entry.path.unwrap_or_default()
                        appearance=entry.appearance
                        selected
                        pending
                    />
                </For>
            </div>
        </section>
    }
}

#[component]
fn ProfileProjectsHelp() -> impl IntoView {
    let i18n = use_i18n();
    let disclosure = use_disclosure_with_initial(false);
    let menu_open = move || disclosure.is_open();
    let menu_present = use_presence(menu_open);
    view! {
        <div
            node_ref=disclosure.container_ref()
            class="profile-projects-help"
            on:keydown=move |event| disclosure.close_on_escape(&event)
        >
            <button
                node_ref=disclosure.trigger_ref()
                type="button"
                class="profile-projects-help-trigger"
                aria-label=t_string!(i18n, profile_projects.help_label)
                aria-expanded=move || disclosure.is_open().to_string()
                on:click=move |_| disclosure.toggle()
            >
                <LucideIcon icon=icondata::LuCircleHelp size=18 />
            </button>
            <Show when=move || menu_present.get()>
                <div inert=move || !menu_open() class="profile-projects-help-content">
                    {t_string!(i18n, profile_projects.help)}
                </div>
            </Show>
        </div>
    }
}

fn project_entries(
    projects: &[Project],
    selected_ids: &[ProjectId],
    filter: &str,
) -> (Vec<ProfileProjectEntry>, Vec<ProfileProjectEntry>) {
    let filter = filter.trim().to_lowercase();
    let selected = selected_ids
        .iter()
        .map(|project_id| {
            projects
                .iter()
                .find(|project| project.id() == project_id)
                .map_or_else(
                    || ProfileProjectEntry {
                        project_id: project_id.clone(),
                        display_name: project_id.to_string(),
                        path: None,
                        appearance: None,
                    },
                    entry_from_project,
                )
        })
        .filter(|entry| entry_matches_filter(entry, &filter))
        .collect();
    let available = projects
        .iter()
        .filter(|project| project.is_active() && !selected_ids.contains(project.id()))
        .map(entry_from_project)
        .filter(|entry| entry_matches_filter(entry, &filter))
        .collect();
    (selected, available)
}

fn entry_from_project(project: &Project) -> ProfileProjectEntry {
    ProfileProjectEntry {
        project_id: project.id().clone(),
        display_name: project.display_name().to_string(),
        path: Some(project.path().to_string()),
        appearance: Some(project.appearance().clone()),
    }
}

fn entry_matches_filter(entry: &ProfileProjectEntry, filter_normalized: &str) -> bool {
    filter_normalized.is_empty()
        || entry
            .display_name
            .to_lowercase()
            .contains(filter_normalized)
        || entry
            .project_id
            .as_ref()
            .to_lowercase()
            .contains(filter_normalized)
        || entry
            .path
            .as_ref()
            .is_some_and(|path| path.to_lowercase().contains(filter_normalized))
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectColor, ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus,
    };

    use super::*;

    fn project(project_id: &str, path: &str, status: ProjectStatus) -> Project {
        Project::new(
            ProjectId::try_new(project_id.to_owned()).unwrap(),
            ProjectName::try_new(project_id.to_lowercase()).unwrap(),
            ProjectMuxSessionName::try_new(project_id.to_lowercase()).unwrap(),
            ProjectPath::try_new(path.into()).unwrap(),
            Some(ProjectColor::default()),
            status,
        )
    }

    #[test]
    fn entries_keep_profile_order_and_separate_active_available_projects() {
        let projects = [
            project("ONE", "/one", ProjectStatus::Active),
            project("TWO", "/two", ProjectStatus::Active),
            project("OFF", "/off", ProjectStatus::PAUSED),
        ];
        let selected = [
            ProjectId::try_new("TWO".to_owned()).unwrap(),
            ProjectId::try_new("OFF".to_owned()).unwrap(),
        ];

        let (in_profile, available) = project_entries(&projects, &selected, "");

        assert_eq!(
            in_profile
                .iter()
                .map(|entry| entry.project_id.as_ref())
                .collect::<Vec<_>>(),
            ["TWO", "OFF"]
        );
        assert_eq!(
            available
                .iter()
                .map(|entry| entry.project_id.as_ref())
                .collect::<Vec<_>>(),
            ["ONE"]
        );
    }

    #[test]
    fn filter_matches_names_identifiers_and_paths_without_case_sensitivity() {
        let projects = [Project::new(
            ProjectId::try_new("MUX".to_owned()).unwrap(),
            ProjectName::try_new("Mobile workspace".to_owned()).unwrap(),
            ProjectMuxSessionName::try_new("mimux".to_owned()).unwrap(),
            ProjectPath::try_new("/home/user/projects/mimux".into()).unwrap(),
            Some(ProjectColor::default()),
            ProjectStatus::Active,
        )];

        assert_eq!(project_entries(&projects, &[], "MOBILE").1.len(), 1);
        assert_eq!(project_entries(&projects, &[], "mux").1.len(), 1);
        assert_eq!(project_entries(&projects, &[], "PROJECTS").1.len(), 1);
        assert_eq!(
            project_entries(&projects, &[], "notes").1,
            Vec::<ProfileProjectEntry>::new()
        );
    }
}
