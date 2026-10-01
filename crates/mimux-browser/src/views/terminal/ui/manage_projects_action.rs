use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use crate::{
    app::application_navigation::use_app_navigation,
    shared::ui::{
        dialog::{DialogRoot, use_dialog_control},
        header_icon_button::HeaderIconButton,
        lucide_icon::LucideIcon,
    },
    views::profiles::{
        api::query::{ActiveProfileMemo, use_get_active_profile},
        profile_projects::ManageProfileProjectsDialogContent,
    },
};

#[component]
pub(in crate::views::terminal) fn ManageProjectsAction() -> impl IntoView {
    let active_profile_resource = use_get_active_profile();

    view! {
        <DialogRoot>
            <ManageProjectsTrigger active_profile_resource />
            {move || {
                active_profile_resource
                    .get()
                    .and_then(Result::ok)
                    .flatten()
                    .map(|profile| view! { <ManageProfileProjectsDialogContent profile /> })
            }}
        </DialogRoot>
    }
}

#[component]
fn ManageProjectsTrigger(active_profile_resource: ActiveProfileMemo) -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let dialog = use_dialog_control();
    let test_id = test_ids::PROFILE_MANAGE_PROJECTS_TRIGGER.value().to_owned();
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
            app_navigation.terminal.picker();
        }
    });

    view! {
        <HeaderIconButton
            attr:data-tour=super::super::home_tour::CHOOSE_PROJECTS_ANCHOR.value()
            aria_label=t_string!(i18n, profile_projects.trigger)
            test_id
            disabled
            on_click
        >
            <LucideIcon icon=icondata::LuListStart size=22 />
        </HeaderIconButton>
    }
}
