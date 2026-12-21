use leptos::{ev, html, prelude::*};
use leptos_i18n::{t_string, td_string};
use leptos_use_element_size::use_element_size;
use leptos_use_event_listener::use_event_listener;
use leptos_use_timeout_fn::{UseTimeoutFnReturn, use_timeout_fn};
use mimux_i18n::{list_projects_error_message, use_i18n};
use mimux_models::{
    PROFILE_PROJECTS_MAX, Profile, ProfileProjectsDraft, Project, ProjectId,
    profiles::ProfileProjectMembership,
};

use super::home_membership::HomeMembership;
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        ui::{
            chevron::Chevron,
            dialog::{DialogBackdrop, DialogPresentation, DialogRoot},
            highlighted_text::HighlightedText,
            icon_button::IconButton,
            icon_tile::{IconTile, IconTileSize},
            list_item_text::{ListItemText, ListItemTextPresentation},
            list_row::ListRow,
            lucide_icon::LucideIcon,
            status_state::{StatusState, StatusStateVariant},
            text_input::{TextInput, TextInputType},
        },
    },
    views::projects::{
        api::query::{invalidate_project_queries, use_list_projects},
        project_appearance::ProjectAppearanceMark,
    },
};

const ADD_TRIGGER: &str = "home-add-project";
const ADDED_DURATION_MS: f64 = 750.0;

#[component]
pub(super) fn HomeAddProject() -> impl IntoView {
    let i18n = use_i18n();
    let membership = expect_context::<HomeMembership>();
    let profile = Memo::new(move |_| membership.profile());
    let open = RwSignal::new(false);
    let viewport = NodeRef::<html::Div>::new();
    let show_results = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    let added = RwSignal::new(None);
    let UseTimeoutFnReturn { start, .. } =
        use_timeout_fn(move |()| added.set(None), ADDED_DURATION_MS);
    let on_added = Callback::new(move |id| {
        added.set(Some(id));
        start(());
    });
    let add = Callback::new(move |id: ProjectId| {
        membership.add(id, on_added);
    });
    let full = Memo::new(move |_| {
        profile.with(|profile| {
            profile
                .as_ref()
                .is_some_and(|profile| profile.project_count() >= PROFILE_PROJECTS_MAX)
        })
    });
    let disabled = Signal::derive(move || full.get() || membership.pending());
    let navigation = use_app_navigation();
    let projects = use_list_projects();
    let catalog_empty = Memo::new(move |_| {
        projects
            .get()
            .is_some_and(|projects| projects.is_ok_and(|projects| projects.is_empty()))
    });

    view! {
        <DialogRoot open trigger_test_id=ADD_TRIGGER>
            <ListRow
                attr:data-home-add-project=""
                attr:data-tour=super::home_tour::CHOOSE_PROJECTS_ANCHOR.value()
                attr:aria-haspopup=move || (!catalog_empty.get()).then_some("dialog")
                test_id=ADD_TRIGGER
                disabled=Signal::derive(move || profile.with(Option::is_none))
                on_click=Callback::new(move |()| {
                    if catalog_empty.get_untracked() {
                        navigation.settings.project_create();
                        return;
                    }
                    query.set(String::new());
                    added.set(None);
                    show_results.set(true);
                    open.set(true);
                })
            >
                <IconTile>
                    <LucideIcon icon=icondata::LuPlus size=20 />
                </IconTile>
                {t_string!(i18n, profile_projects.add_project)}
            </ListRow>
            <DialogBackdrop
                aria_label=t_string!(i18n, profile_projects.add_project)
                presentation=DialogPresentation::KeyboardDocked
                on_close=Some(Callback::new(move |()| show_results.set(false)))
            >
                <section class="ui-dialog-surface home-add-sheet">
                    <SheetHeader profile full open query />
                    <div
                        node_ref=viewport
                        class="ui-dialog-body"
                        aria-busy=move || membership.pending().to_string()
                    >
                        <Show when=move || show_results.get()>
                            <CatalogResults viewport profile query added disabled add />
                        </Show>
                    </div>
                    <footer class="ui-dialog-actions">
                        <ListRow on_click=Callback::new(move |()| {
                            open.set(false);
                            navigation.settings.project_create();
                        })>
                            <IconTile size=IconTileSize::Compact>
                                <LucideIcon icon=icondata::LuFolderPlus size=18 />
                            </IconTile>
                            <ListItemText>
                                <span>{t_string!(i18n, profile_projects.new_project)}</span>
                            </ListItemText>
                            <Chevron />
                        </ListRow>
                    </footer>
                </section>
            </DialogBackdrop>
        </DialogRoot>
    }
}

#[component]
fn SheetHeader(
    profile: Memo<Option<Profile>>,
    full: Memo<bool>,
    open: RwSignal<bool>,
    query: RwSignal<String>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <header class="ui-dialog-header">
            <h2 class="ui-dialog-title">{t_string!(i18n, profile_projects.add_project)}</h2>
            <span class="home-add-count" data-full=move || full.get().to_string() role="status">
                {move || {
                    profile
                        .with(|profile| {
                            let count = profile.as_ref()?.project_count();
                            Some(
                                td_string!(
                                    i18n.get_locale(), profile_projects.capacity, count = count,
                        max = PROFILE_PROJECTS_MAX
                                ),
                            )
                        })
                }}
            </span>
            <IconButton
                aria_label=t_string!(i18n, common.close)
                on_click=Callback::new(move |()| open.set(false))
            >
                <LucideIcon icon=icondata::LuX size=20 />
            </IconButton>
        </header>
        <div class="home-add-search">
            <TextInput
                value=query
                input_type=TextInputType::Search
                placeholder=t_string!(i18n, profile_projects.search)
                aria_label=t_string!(i18n, profile_projects.search)
                on_input=Callback::new(move |value| query.set(value))
                leading=Box::new(|| {
                    view! { <LucideIcon icon=icondata::LuSearch size=18 /> }.into_any()
                })
            />
            <Show when=move || full.get()>
                <p role="status">
                    <LucideIcon icon=icondata::LuCircleAlert size=14 />
                    {t_string!(i18n, profile_projects.full)}
                </p>
            </Show>
        </div>
    }
}

#[component]
fn CatalogResults(
    viewport: NodeRef<html::Div>,
    profile: Memo<Option<Profile>>,
    query: RwSignal<String>,
    added: RwSignal<Option<ProjectId>>,
    disabled: Signal<bool>,
    add: Callback<ProjectId>,
) -> impl IntoView {
    let i18n = use_i18n();
    let catalog = use_list_projects();
    move || match catalog.get() {
        None => view! {
            <StatusState
                message=t_string!(i18n, profile_projects.loading)
                variant=StatusStateVariant::Loading
            />
        }
        .into_any(),
        Some(Err(error)) => {
            let message = report_request_error(
                "loading projects failed",
                i18n.get_locale(),
                &error,
                list_projects_error_message,
            );
            let retry: Children = Box::new(move || {
                view! {
                    <IconButton
                        aria_label=t_string!(i18n, common.retry)
                        on_click=Callback::new(move |()| invalidate_project_queries())
                    >
                        <LucideIcon icon=icondata::LuRotateCw size=20 />
                    </IconButton>
                }
                .into_any()
            });
            view! { <StatusState message action=Some(retry) variant=StatusStateVariant::Error /> }
                .into_any()
        }
        Some(Ok(projects)) => {
            let choices = Memo::new(move |_| {
                profile.with(|profile| {
                    let Some(profile) = profile else {
                        return Vec::new();
                    };
                    project_choices(&projects, profile, &query.get(), added.get().as_ref())
                })
            });
            let list = NodeRef::<html::Div>::new();
            let visible = use_catalog_rows(viewport, list, choices, query);
            view! {
                <Show when=move || {
                    choices.with(Vec::is_empty)
                }>
                    {move || {
                        let message = if query.get().trim().is_empty() {
                            t_string!(i18n, profile_projects.home_available_empty).to_owned()
                        } else {
                            t_string!(i18n, profile_projects.no_matches).to_owned()
                        };
                        view! { <StatusState variant=StatusStateVariant::Empty message /> }
                    }}
                </Show>
                <div node_ref=list class="home-add-choices">
                    <For
                        each=visible
                        key=|project| project.id().clone()
                        children=move |project| {
                            project_choice(&project, profile, query, added, disabled, add)
                        }
                    />
                </div>
            }
            .into_any()
        }
    }
}

/// Append ahead of scrolling without replacing rows that may hold keyboard focus.
fn use_catalog_rows(
    viewport: NodeRef<html::Div>,
    list: NodeRef<html::Div>,
    choices: Memo<Vec<Project>>,
    query: RwSignal<String>,
) -> impl Fn() -> Vec<Project> + Copy {
    const BATCH: usize = 16;
    let limit = RwSignal::new(BATCH);
    let viewport_height = use_element_size(viewport).height;
    let list_height = use_element_size(list).height;
    Effect::watch(
        move || query.get(),
        move |_, _, _| {
            limit.set(BATCH);
            if let Some(element) = viewport.get_untracked() {
                element.set_scroll_top(0);
            }
        },
        false,
    );
    let scroll_top = RwSignal::new(0);
    let _ = use_event_listener(viewport, ev::scroll, move |_| {
        if let Some(element) = viewport.get_untracked() {
            scroll_top.set(element.scroll_top());
        }
    });
    Effect::new(move |_| {
        let height = viewport_height.get();
        let content = list_height.get();
        let end = limit.get_untracked();
        if height > 0.0
            && content > 0.0
            && end < choices.with(Vec::len)
            && content - f64::from(scroll_top.get()) <= height * 1.5
        {
            limit.set(end + BATCH);
        }
    });
    move || choices.with(|rows| rows[..limit.get().min(rows.len())].to_vec())
}

fn project_choices(
    projects: &[Project],
    profile: &Profile,
    query: &str,
    added: Option<&ProjectId>,
) -> Vec<Project> {
    let mut draft = ProfileProjectsDraft::from_profile(profile);
    // Keep the checkmark in catalog order until its timer expires.
    if let Some(id) = added {
        let _ = draft.remove(id);
    }
    draft
        .choices(projects, query)
        .into_iter()
        .filter(|choice| choice.membership == ProfileProjectMembership::Available)
        .filter_map(|choice| choice.project.cloned())
        .collect()
}

fn project_choice(
    project: &Project,
    profile: Memo<Option<Profile>>,
    query: RwSignal<String>,
    added: RwSignal<Option<ProjectId>>,
    disabled: Signal<bool>,
    add: Callback<ProjectId>,
) -> impl IntoView + use<> {
    let i18n = use_i18n();
    let id = StoredValue::new(project.id().clone());
    let appearance = project.appearance().clone();
    let name = project.display_name().to_string();
    let label_name = name.clone();
    let confirmed = move || added.with(|added| id.with_value(|id| added.as_ref() == Some(id)));
    let label = move || {
        if confirmed() {
            td_string!(
                i18n.get_locale(),
                profile_projects.added,
                project_name = label_name.as_str()
            )
        } else {
            profile.with(|profile| {
                let profile_name = profile
                    .as_ref()
                    .map_or("", |profile| profile.name().as_str());
                td_string!(
                    i18n.get_locale(),
                    profile_projects.add_to,
                    project_name = label_name.as_str(),
                    profile_name = profile_name
                )
            })
        }
    };
    let path = project.path().to_string();
    view! {
        <ListRow
            attr:aria-label=label
            attr:data-added=move || confirmed().to_string()
            disabled=Signal::derive(move || confirmed() || disabled.get())
            on_click=Callback::new(move |()| add.run(id.get_value()))
        >
            <ProjectAppearanceMark appearance size=16 />
            <ListItemText presentation=ListItemTextPresentation::MonospaceDetail>
                <span>{move || highlighted(&name, &query.get())}</span>
                <span>{move || highlighted(&path, &query.get())}</span>
            </ListItemText>
            <span class="home-add-symbol" aria-hidden="true">
                {move || {
                    let icon = if confirmed() { icondata::LuCheck } else { icondata::LuPlus };
                    view! { <LucideIcon icon size=20 /> }
                }}
            </span>
        </ListRow>
    }
}

fn highlighted(text: &str, query: &str) -> impl IntoView + use<> {
    let indices = match_indices(text, &query.trim().to_lowercase());
    view! { <HighlightedText text=text.to_owned() indices /> }
}

fn match_indices(text: &str, query: &str) -> Vec<usize> {
    if query.is_empty() {
        return Vec::new();
    }
    let Some(start) = text.to_lowercase().find(query) else {
        return Vec::new();
    };
    let mut offset = 0;
    text.chars()
        .enumerate()
        .filter_map(|(index, character)| {
            let before = offset;
            offset += character.to_lowercase().map(char::len_utf8).sum::<usize>();
            (before < start + query.len() && offset > start).then_some(index)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProfileFileFilter, ProfileId, ProfileName, ProjectMuxSessionName, ProjectName, ProjectPath,
        ProjectStatus, profiles::appearance::ProfileAppearance,
    };

    use super::*;

    #[test]
    fn confirmation_keeps_the_added_project_in_place_until_it_leaves_the_results() {
        let catalog = ["INK", "PEN", "PAD"].map(|id| {
            Project::new(
                ProjectId::try_new(id.to_owned()).unwrap(),
                ProjectName::try_new(id.to_lowercase()).unwrap(),
                ProjectMuxSessionName::try_new(id.to_lowercase()).unwrap(),
                ProjectPath::try_new(format!("/studio/{id}").into()).unwrap(),
                None,
                ProjectStatus::Active,
            )
        });
        let [ink, pen, pad] = catalog.each_ref().map(Project::id);
        let profile = Profile::try_new(
            ProfileId::try_new(1).unwrap(),
            ProfileName::try_new("Studio".to_owned()).unwrap(),
            [pad.clone(), pen.clone()],
            ProfileFileFilter::ProfileProjects,
            ProfileAppearance::try_new("folder-git-2", "#f47700").unwrap(),
        )
        .unwrap();
        let visible = |added| {
            project_choices(&catalog, &profile, "/STUDIO", added)
                .into_iter()
                .map(|project| project.id().clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(visible(Some(pen)), [ink.clone(), pen.clone()]);
        assert_eq!(visible(None), std::slice::from_ref(ink));
    }

    #[test]
    fn highlighting_maps_expanded_lowercase_letters_back_to_the_original_text() {
        assert_eq!(match_indices("İris/Água", "água"), [5, 6, 7, 8]);
        assert_eq!(match_indices("Ink", ""), [] as [usize; 0]);
    }
}
