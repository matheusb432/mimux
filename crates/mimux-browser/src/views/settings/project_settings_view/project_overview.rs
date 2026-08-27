use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{list_projects_error_message, use_i18n};
use mimux_models::Project;
use mimux_ui_contracts::test_ids;

use super::project_appearance::ProjectAppearanceDialog;
use crate::{
    app::application_navigation::{AppNavigation, use_app_navigation},
    entities::{
        profiles::project_appearance::ProjectAppearanceMark,
        projects::api::query::{invalidate_project_queries, use_list_projects},
    },
    shared::{
        grpc::report_request_error,
        ui::{
            app_bar::AppBar,
            badge::{Badge, BadgeTone},
            button::{Button, ButtonSize, ButtonVariant},
            card::{Card, CardPresentation},
            eyebrow::Eyebrow,
            icon_button::IconButton,
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            settings_row::SettingsRow,
            status_state::{StatusState, StatusStateVariant},
        },
    },
};

#[component]
pub(crate) fn ProjectOverview() -> impl IntoView {
    let app_navigation = use_app_navigation();
    let projects_resource = use_list_projects();
    let i18n = use_i18n();

    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, project_overview.title)
                on_back=Callback::new(move |()| app_navigation.settings.application())
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <div class="mb-3 flex justify-end">
                    <Button
                        size=ButtonSize::Compact
                        variant=ButtonVariant::AccentSubtle
                        on_click=Callback::new(move |()| {
                            app_navigation.settings.project_create();
                        })
                    >
                        <LucideIcon icon=icondata::LuPlus size=16 />
                        {t_string!(i18n, project_overview.new_project)}
                    </Button>
                </div>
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
                        Some(Ok(projects)) if projects.is_empty() => {
                            view! {
                                <StatusState
                                    message=t_string!(i18n, project_overview.empty)
                                    variant=StatusStateVariant::Empty
                                />
                            }
                                .into_any()
                        }
                        Some(Ok(projects)) => {
                            let (enabled, disabled): (Vec<_>, Vec<_>) = projects
                                .into_iter()
                                .partition(Project::is_enabled);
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
                    }}
                </Transition>
            </ScreenBody>
        </Screen>
    }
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
                    let path = project.path().to_string();
                    let enabled = project.is_enabled();
                    let appearance = project.appearance().clone();
                    let appearance_for_dialog = appearance.clone();
                    let project_id_for_appearance = project_id.clone();
                    let project_id_for_navigation = project_id.clone();
                    let open_project_label = td_string!(
                        i18n.get_locale(),
                        project_overview.open_project,
                        project_id = project_id_label.as_str()
                    );
                    view! {
                        <SettingsRow test_id=test_ids::project_row(&project_id_label)>
                            <ProjectAppearanceMark appearance size=20 />
                            <ListItemText>
                                <span>{display_name}</span>
                                <span>{path}</span>
                            </ListItemText>
                            <Badge tone=if enabled {
                                BadgeTone::Accent
                            } else {
                                BadgeTone::Muted
                            }>{project_id_label}</Badge>
                            {enabled
                                .then(|| {
                                    view! {
                                        <ProjectAppearanceDialog
                                            project_id=project_id_for_appearance.clone()
                                            appearance=Signal::derive(move || {
                                                Some(appearance_for_dialog.clone())
                                            })
                                        />
                                    }
                                })}
                            <IconButton
                                aria_label=open_project_label
                                on_click=Callback::new(move |()| {
                                    app_navigation
                                        .settings
                                        .project(project_id_for_navigation.clone());
                                })
                            >
                                <LucideIcon icon=icondata::LuChevronRight size=18 />
                            </IconButton>
                        </SettingsRow>
                    }
                }
            </For>
        </Card>
    }
    .into_any()
}
