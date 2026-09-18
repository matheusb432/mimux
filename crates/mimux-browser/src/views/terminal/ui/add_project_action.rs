use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{Profile, ProjectId};
use mimux_ui_contracts::test_ids;

use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::RequestError,
        ui::{
            dialog::{DialogRoot, use_dialog_control},
            header_icon_button::HeaderIconButton,
            lucide_icon::LucideIcon,
            tab_rail::TabRailAction,
        },
    },
    views::{
        profiles::{
            api::query::{ActiveProfileResource, use_get_active_profile},
            profile_projects::AddProjectDialogContent,
        },
        projects::api::query::use_list_projects,
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) enum AddProjectActionPresentation {
    Header,
    TabRail,
}

fn active_profile_project_ids(
    profile: Option<Result<Option<Profile>, RequestError>>,
) -> Vec<ProjectId> {
    let Some(Ok(Some(profile))) = profile else {
        return Vec::new();
    };
    profile
        .projects()
        .iter()
        .map(|project| project.id().clone())
        .collect()
}

#[component]
pub(in crate::views::terminal) fn AddProjectAction(
    presentation: AddProjectActionPresentation,
) -> impl IntoView {
    let active_profile_resource = use_get_active_profile();
    let projects_resource = use_list_projects();
    let profile_project_ids =
        Signal::derive(move || active_profile_project_ids(active_profile_resource.get()));

    view! {
        <DialogRoot>
            <AddProjectTrigger active_profile_resource presentation />
            {move || {
                active_profile_resource
                    .get()
                    .and_then(Result::ok)
                    .flatten()
                    .map(|profile| {
                        view! {
                            <AddProjectDialogContent
                                profile_id=profile.id()
                                profile_name=profile.name().clone()
                                appearance=profile.appearance()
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
    active_profile_resource: ActiveProfileResource,
    presentation: AddProjectActionPresentation,
) -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let dialog = use_dialog_control();
    let test_id = test_ids::DIALOG_TRIGGER.value().to_owned();
    let disabled = Signal::derive(move || {
        !active_profile_resource.with(|result| matches!(result, Some(Ok(_))))
    });
    let trigger_test_id = test_id.clone();
    let on_click = Callback::new(move |()| {
        let active_profile_exists = active_profile_resource.with_untracked(|result| {
            result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(Option::as_ref)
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
