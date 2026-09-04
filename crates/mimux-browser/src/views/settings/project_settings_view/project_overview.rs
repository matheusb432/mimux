use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{list_projects_error_message, use_i18n};
use mimux_models::Project;
use mimux_ui_contracts::test_ids;

use crate::{
    app::application_navigation::{AppNavigation, use_app_navigation},
    entities::projects::api::query::{invalidate_project_queries, use_list_projects},
    shared::{
        grpc::report_request_error,
        ui::{
            app_bar::AppBar,
            badge::{Badge, BadgeTone},
            button::{Button, ButtonSize, ButtonVariant},
            card::{Card, CardPresentation},
            eyebrow::Eyebrow,
            header_icon_button::HeaderIconButton,
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            search_input::{SearchInput, SearchInputTrigger, use_search_input},
            settings_row::SettingsRow,
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::project_appearance::ProjectAppearanceMark,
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
                on_back=Callback::new(move |()| app_navigation.settings.application())
            >
                <div class="relative h-11 w-full">
                    <div
                        class="flex h-full min-w-0 origin-left items-center gap-1 motion-safe:transition-[opacity,scale] motion-safe:duration-200 motion-safe:ease-out"
                        class:pointer-events-none=move || search.is_open()
                        class:opacity-0=move || search.is_open()
                        class:opacity-100=move || !search.is_open()
                        class:scale-95=move || search.is_open()
                        class:scale-100=move || !search.is_open()
                        attr:aria-hidden=move || search.is_open().then_some("true")
                        inert=move || search.is_open()
                    >
                        <h1 class="min-w-0 flex-1 truncate text-xl font-bold tracking-tight">
                            {t_string!(i18n, project_overview.title)}
                        </h1>
                        <SearchInputTrigger
                            controller=search
                            test_id=test_ids::PROJECT_SEARCH_BUTTON.value()
                            aria_label=t_string!(i18n, project_overview.search)
                        />
                        <HeaderIconButton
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
    let (enabled, disabled): (Vec<_>, Vec<_>) = projects.into_iter().partition(Project::is_enabled);
    view! {
        <ProjectGroup
            title=t_string!(i18n, project_overview.enabled)
            projects=enabled
            app_navigation
        />
        <ProjectGroup
            title=t_string!(i18n, project_overview.disabled)
            projects=disabled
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
    projects: Vec<Project>,
    app_navigation: AppNavigation,
) -> impl IntoView {
    if projects.is_empty() {
        return ().into_any();
    }
    let i18n = use_i18n();

    view! {
        <Eyebrow>{title}</Eyebrow>
        <Card presentation=CardPresentation::List>
            <For each=move || projects.clone() key=|project| project.id().clone() let:project>
                {
                    let project_id = project.id().clone();
                    let project_id_label = project_id.to_string();
                    let display_name = project.display_name().to_string();
                    let enabled = project.is_enabled();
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
                                app_navigation.settings.project(project_id_for_navigation.clone());
                            })
                        >
                            <ProjectAppearanceMark appearance size=20 />
                            <ListItemText>
                                <span>{display_name}</span>
                            </ListItemText>
                            <Badge tone=if enabled {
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
