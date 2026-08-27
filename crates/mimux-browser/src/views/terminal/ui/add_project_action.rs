use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{Profiles, ProjectId};
use mimux_ui_contracts::test_ids;

use crate::{
    app::application_navigation::use_app_navigation,
    entities::{
        profiles::{
            add_project_dialog::AddProjectDialogContent,
            api::query::{GetProfilesRequestError, use_get_profiles},
        },
        projects::api::query::use_list_projects,
    },
    shared::ui::{
        dialog::{DialogRoot, use_dialog_control},
        header_icon_button::HeaderIconButton,
        lucide_icon::LucideIcon,
        tab_rail::TabRailAction,
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum AddProjectActionPresentation {
    Header,
    TabRail,
}

#[component]
pub(in crate::views::terminal) fn AddProjectAction(
    presentation: AddProjectActionPresentation,
) -> impl IntoView {
    let profiles_resource = use_get_profiles();
    let projects_resource = use_list_projects();
    let profile_project_ids = Signal::derive(move || {
        profiles_resource
            .get()
            .and_then(Result::ok)
            .and_then(|profiles| {
                profiles.active_profile().map(|profile| {
                    profile
                        .projects()
                        .iter()
                        .map(|project| project.id().clone())
                        .collect::<Vec<ProjectId>>()
                })
            })
            .unwrap_or_default()
    });

    view! {
        <DialogRoot>
            <AddProjectTrigger profiles_resource presentation />
            {move || {
                profiles_resource
                    .get()
                    .and_then(Result::ok)
                    .and_then(|profiles| {
                        profiles.active_profile().map(|profile| profile.name().clone())
                    })
                    .map(|profile_name| {
                        view! {
                            <AddProjectDialogContent
                                profile_name
                                profile_project_ids
                                projects_resource
                            />
                        }
                    })
            }}
        </DialogRoot>
    }
}

#[component]
fn AddProjectTrigger(
    profiles_resource: LocalResource<Result<Profiles, GetProfilesRequestError>>,
    presentation: AddProjectActionPresentation,
) -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let dialog = use_dialog_control();
    let test_id = test_ids::DIALOG_TRIGGER.value().to_owned();
    let disabled =
        Signal::derive(move || !profiles_resource.with(|result| matches!(result, Some(Ok(_)))));
    let trigger_test_id = test_id.clone();
    let on_click = Callback::new(move |()| {
        let active_profile_exists = profiles_resource.with_untracked(|result| {
            result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(Profiles::active_profile)
                .is_some()
        });
        if active_profile_exists {
            dialog.open_from_trigger(trigger_test_id.clone());
        } else {
            app_navigation.settings.profiles();
        }
    });

    match presentation {
        AddProjectActionPresentation::Header => view! {
            <HeaderIconButton
                aria_label=t_string!(i18n, add_project.trigger)
                test_id=test_id
                disabled
                on_click
            >
                <LucideIcon icon=icondata::LuPlus size=22 />
            </HeaderIconButton>
        }
        .into_any(),
        AddProjectActionPresentation::TabRail => view! {
            <TabRailAction
                aria_label=t_string!(i18n, add_project.trigger)
                test_id=test_id
                disabled
                on_click
            >
                <LucideIcon icon=icondata::LuPlus size=18 />
            </TabRailAction>
        }
        .into_any(),
    }
}
