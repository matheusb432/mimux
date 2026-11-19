use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{list_projects_error_message, use_i18n};
use mimux_models::Project;
use mimux_ui_contracts::test_ids;

use super::project_overview_tour;
use crate::{
    app::application_navigation::{AppNavigation, use_app_navigation},
    shared::{
        grpc::report_request_error,
        ui::{
            app_bar::AppBar,
            badge::{Badge, BadgeTone},
            button::{Button, ButtonSize, ButtonVariant},
            card::{Card, CardPresentation},
            eyebrow::Eyebrow,
            guided_tour::GuidedTourAnchor,
            header_icon_button::HeaderIconButton,
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            page_title::PageTitle,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            search_input::{SearchInput, SearchInputTrigger, use_search_input},
            settings_row::SettingsRow,
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::projects::{
        api::query::{invalidate_project_queries, use_list_projects},
        project_appearance::ProjectAppearanceMark,
    },
};

#[component]
pub(crate) fn ProjectOverview() -> impl IntoView {
    let app_navigation = use_app_navigation();
    let i18n = use_i18n();
    let search = use_search_input();
    let query = RwSignal::new(String::new());

    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, project_overview.title)
                title_visually_hidden=true
                on_back=Callback::new(move |()| app_navigation.terminal.picker())
            >
                <div class="project-overview-toolbar">
                    <div
                        class="project-overview-search-content"
                        data-search-open=move || search.is_open().to_string()
                        attr:aria-hidden=move || search.is_open().then_some("true")
                        inert=move || search.is_open()
                    >
                        <PageTitle
                            title=t_string!(i18n, project_overview.title)
                            guide=project_overview_tour::PROJECT_OVERVIEW_TOUR
                        />
                        <SearchInputTrigger
                            attr:data-tour=project_overview_tour::SEARCH_ANCHOR.value()
                            controller=search
                            test_id=test_ids::PROJECT_SEARCH_BUTTON.value()
                            aria_label=t_string!(i18n, project_overview.search)
                        />
                        <HeaderIconButton
                            attr:data-tour=project_overview_tour::CREATE_ANCHOR.value()
                            test_id=test_ids::PROJECT_CREATE_TRIGGER.value()
                            aria_label=t_string!(i18n, project_overview.new_project)
                            on_click=Callback::new(move |()| {
                                app_navigation.settings.project_create();
                            })
                        >
                            <LucideIcon icon=icondata::LuPlus size=22 />
                        </HeaderIconButton>
                    </div>
                    <SearchInput
                        controller=search
                        query
                        input_test_id=test_ids::PROJECT_SEARCH_INPUT.value()
                        close_test_id=test_ids::PROJECT_SEARCH_CLOSE.value()
                        aria_label=t_string!(i18n, project_overview.filter_label)
                        placeholder=t_string!(i18n, project_overview.search_placeholder)
                        close_aria_label=t_string!(i18n, project_overview.close_search)
                    />
                </div>
            </AppBar>
            <ProjectOverviewContent query app_navigation />
        </Screen>
    }
}

#[component]
fn ProjectOverviewContent(query: RwSignal<String>, app_navigation: AppNavigation) -> impl IntoView {
    let i18n = use_i18n();
    let projects_resource = use_list_projects();

    view! {
        <ScreenBody presentation=ScreenBodyPresentation::Settings>
            <Transition fallback=move || {
                view! {
                    <StatusState
                        message=t_string!(i18n, project_overview.loading)
                        variant=StatusStateVariant::Loading
                    />
                }
            }>
                {move || match projects_resource.get() {
                    None => ().into_any(),
                    Some(Err(error)) => {
                        let message = report_request_error(
                            "loading projects failed",
                            i18n.get_locale(),
                            &error,
                            list_projects_error_message,
                        );
                        let action: Children = Box::new(move || {
                            view! {
                                <Button
                                    variant=ButtonVariant::AccentSubtle
                                    size=ButtonSize::Compact
                                    on_click=Callback::new(move |()| {
                                        invalidate_project_queries();
                                    })
                                >
                                    {t_string!(i18n, project_overview.retry)}
                                </Button>
                            }
                                .into_any()
                        });
                        view! {
                            <StatusState
                                message
                                action=Some(action)
                                variant=StatusStateVariant::Error
                            />
                        }
                            .into_any()
                    }
                    Some(Ok(projects)) => {
                        view! {
                            <ProjectGroups
                                app_navigation
                                projects=filter_projects(projects, &query.get())
                                query_is_empty=query.get_untracked().trim().is_empty()
                            />
                        }
                            .into_any()
                    }
                }}
            </Transition>
        </ScreenBody>
    }
}

#[component]
fn ProjectGroups(
    app_navigation: AppNavigation,
    projects: Vec<Project>,
    query_is_empty: bool,
) -> impl IntoView {
    let i18n = use_i18n();
    if projects.is_empty() {
        let message = if query_is_empty {
            t_string!(i18n, project_overview.empty).to_owned()
        } else {
            t_string!(i18n, project_overview.no_matches).to_owned()
        };
        return view! { <StatusState message variant=StatusStateVariant::Empty /> }.into_any();
    }
    let (active, inactive): (Vec<_>, Vec<_>) = projects.into_iter().partition(Project::is_active);
    let (paused, unmanaged): (Vec<_>, Vec<_>) = inactive
        .into_iter()
        .partition(|project| project.status().is_managed());
    view! {
        <ProjectGroup
            title=t_string!(i18n, project_overview.active)
            tour_anchor=project_overview_tour::ACTIVE_ANCHOR
            projects=active
            app_navigation
        />
        <ProjectGroup
            title=t_string!(i18n, project_overview.paused)
            tour_anchor=project_overview_tour::PAUSED_ANCHOR
            projects=paused
            app_navigation
        />
        <ProjectGroup
            title=t_string!(i18n, project_overview.unmanaged)
            projects=unmanaged
            app_navigation
        />
    }
    .into_any()
}

fn filter_projects(projects: Vec<Project>, query: &str) -> Vec<Project> {
    let terms = query
        .split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>();
    if terms.is_empty() {
        return projects;
    }

    projects
        .into_iter()
        .filter(|project| {
            let searchable = format!("{} {}", project.id(), project.display_name()).to_lowercase();
            terms.iter().all(|term| searchable.contains(term))
        })
        .collect()
}

#[component]
fn ProjectGroup(
    #[prop(into)] title: String,
    #[prop(optional)] tour_anchor: Option<GuidedTourAnchor>,
    projects: Vec<Project>,
    app_navigation: AppNavigation,
) -> impl IntoView {
    if projects.is_empty() {
        return ().into_any();
    }
    let i18n = use_i18n();

    view! {
        <Eyebrow>{title}</Eyebrow>
        <Card
            attr:data-tour=tour_anchor.map(GuidedTourAnchor::value)
            presentation=CardPresentation::List
        >
            <For each=move || projects.clone() key=|project| project.id().clone() let:project>
                {
                    let project_id = project.id().clone();
                    let project_id_label = project_id.to_string();
                    let display_name = project.display_name().to_string();
                    let active = project.is_active();
                    let appearance = project.appearance().clone();
                    let project_id_for_navigation = project_id.clone();
                    let open_project_label = td_string!(
                        i18n.get_locale(),
                        project_overview.open_project,
                        project_id = project_id_label.as_str()
                    );
                    view! {
                        <SettingsRow
                            test_id=test_ids::project_row(&project_id_label)
                            aria_label=open_project_label
                            on_click=Callback::new(move |()| {
                                app_navigation.settings.project(&project_id_for_navigation);
                            })
                        >
                            <ProjectAppearanceMark appearance size=20 />
                            <ListItemText>
                                <span>{display_name}</span>
                            </ListItemText>
                            <Badge tone=if active {
                                BadgeTone::Accent
                            } else {
                                BadgeTone::Muted
                            }>{project_id_label}</Badge>
                        </SettingsRow>
                    }
                }
            </For>
        </Card>
    }
    .into_any()
}
