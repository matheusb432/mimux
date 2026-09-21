mod details;
mod terminal_layout;
use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use leptos_router::hooks::use_params_map;
use mimux_i18n::{list_profiles_error_message, update_profile_error_message, use_i18n};
use mimux_models::{Profile, ProfileId};
use mimux_wire::pb::ErrorReason;

use self::details::{ProfileDetailsEditor, ProfileDetailsEditorState, ProfileDetailsSave};
use super::profile_appearance_editor::{
    ProfileAppearanceEditor, ProfileAppearanceEditorState, ProfileAppearanceSave,
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            app_bar::{RoutedAppBarConfig, RoutedAppBarController},
            icon_button::{IconButton, IconButtonVariant},
            lucide_icon::LucideIcon,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            status_state::{StatusState, StatusStateVariant},
            tab_rail::{
                TabRail, TabRailItem, TabRailItemTrigger, TabRailLabel, TabRailPresentation,
            },
        },
        unsaved_changes::use_unsaved_changes,
    },
    views::profiles::{
        api::{query::use_get_profile, update_profile::use_update_profile},
        profile_projects::{ProfileProjectsEditor, ProfileProjectsEditorState},
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProfileEditorTab {
    Terminal,
    Details,
    Projects,
    Appearance,
}

#[component]
pub(crate) fn ProfileDetailView() -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let params = use_params_map();
    let profile_id = params.with(|params| {
        params
            .get("profile_id")
            .and_then(|value| value.parse::<i64>().ok())
            .and_then(|value| ProfileId::try_new(value).ok())
    });
    RoutedAppBarController::expect().configure(RoutedAppBarConfig::new(
        t_string!(i18n, profile_overview.title),
        t_string!(i18n, common.back),
        Callback::new(move |()| app_navigation.settings.back()),
    ));

    match profile_id {
        Some(profile_id) => view! { <ProfileDetail profile_id /> }.into_any(),
        None => view! {
            <StatusState
                message=t_string!(i18n, profile_detail.not_found)
                variant=StatusStateVariant::Error
            />
        }
        .into_any(),
    }
}

#[component]
fn ProfileDetail(profile_id: ProfileId) -> impl IntoView {
    let i18n = use_i18n();
    let profile_resource = use_get_profile(profile_id);
    let active_tab = RwSignal::new(ProfileEditorTab::Terminal);
    let details_state = ProfileDetailsEditorState::new(profile_id);
    let appearance_state = ProfileAppearanceEditorState::new(profile_id);
    let projects_state = ProfileProjectsEditorState::new();
    let terminal_state = terminal_layout::ProfileTerminalLayoutState::new();
    use_unsaved_changes(move || projects_state.dirty() || terminal_state.dirty());
    Effect::new(move |_| {
        let Some(Ok(profile)) = profile_resource.get() else {
            return;
        };
        projects_state.reconcile(&profile);
        details_state.reconcile(&profile);
        appearance_state.reconcile(&profile);
        terminal_state.reconcile(&profile);
    });
    view! {
        <Transition fallback=move || {
            view! {
                <StatusState
                    message=t_string!(i18n, profile_overview.loading)
                    variant=StatusStateVariant::Loading
                />
            }
        }>
            {move || match profile_resource.get() {
                None => ().into_any(),
                Some(Err(error)) if error.has_api_reason(ErrorReason::ProfileNotFound) => {
                    view! {
                        <StatusState
                            message=t_string!(i18n, profile_detail.not_found)
                            variant=StatusStateVariant::Error
                        />
                    }
                        .into_any()
                }
                Some(Err(error)) => {
                    view! {
                        <StatusState
                            message=report_request_error(
                                "loading profile detail failed",
                                i18n.get_locale(),
                                &error,
                                list_profiles_error_message,
                            )
                            variant=StatusStateVariant::Error
                        />
                    }
                        .into_any()
                }
                Some(Ok(profile)) => {
                    view! {
                        <ProfileDetailContent
                            profile
                            active_tab
                            details_state
                            projects_state
                            appearance_state
                            terminal_state
                        />
                    }
                        .into_any()
                }
            }}
        </Transition>
    }
}

#[component]
fn ProfileDetailContent(
    profile: Profile,
    active_tab: RwSignal<ProfileEditorTab>,
    details_state: ProfileDetailsEditorState,
    projects_state: ProfileProjectsEditorState,
    appearance_state: ProfileAppearanceEditorState,
    terminal_state: terminal_layout::ProfileTerminalLayoutState,
) -> impl IntoView {
    let navigation = use_app_navigation();
    let i18n = use_i18n();
    let profile_id = profile.id();
    let profile_name = profile.name().clone();
    let toasts = expect_context::<ToastContext>();
    let saved_name = profile_name.to_string();
    let update = use_update_profile(move |result| match result {
        Ok(()) => {
            projects_state.commit();
            toasts.success(td_string!(
                i18n.get_locale_untracked(),
                profile_detail.projects_saved,
                profile_name = saved_name.as_str()
            ));
        }
        Err(error) => toasts.error(report_request_error(
            "saving profile projects failed",
            i18n.get_locale_untracked(),
            &error,
            update_profile_error_message,
        )),
    });
    let save_projects_disabled =
        Signal::derive(move || !projects_state.dirty() || update.pending().get());
    let save_projects = Callback::new(move |()| {
        if save_projects_disabled.get_untracked() {
            return;
        }
        if let Some(command) = projects_state.update(profile_id) {
            update.dispatch_local(command);
        }
    });
    let action = ViewFn::from(move || match active_tab.get() {
        ProfileEditorTab::Terminal => ().into_any(),
        ProfileEditorTab::Details => {
            view! { <ProfileDetailsSave state=details_state /> }.into_any()
        }
        ProfileEditorTab::Projects => view! {
            <IconButton
                variant=IconButtonVariant::Primary
                aria_label=t_string!(i18n, profile_detail.save_projects)
                disabled=save_projects_disabled
                aria_busy=update.pending()
                on_click=save_projects
            >
                <LucideIcon icon=icondata::LuSave size=18 />
            </IconButton>
        }
        .into_any(),
        ProfileEditorTab::Appearance => {
            view! { <ProfileAppearanceSave profile_id state=appearance_state /> }.into_any()
        }
    });
    RoutedAppBarController::expect().configure(
        RoutedAppBarConfig::new(
            profile_name.to_string(),
            t_string!(i18n, common.back),
            Callback::new(move |()| navigation.settings.back()),
        )
        .with_action(action),
    );
    view! {
        <TabRail
            presentation=TabRailPresentation::Embedded
            aria_label=t_string!(i18n, profile_detail.editor_tabs)
        >
            <ProfileEditorTabItem
                tab=ProfileEditorTab::Terminal
                active_tab
                label=t_string!(i18n, workspace.layout).to_owned()
            />
            <ProfileEditorTabItem
                tab=ProfileEditorTab::Details
                active_tab
                label=t_string!(i18n, project_detail.details_tab).to_owned()
            />
            <ProfileEditorTabItem
                tab=ProfileEditorTab::Projects
                active_tab
                label=t_string!(i18n, profile_detail.projects_tab).to_owned()
            />
            <ProfileEditorTabItem
                tab=ProfileEditorTab::Appearance
                active_tab
                label=t_string!(i18n, project_detail.appearance_tab).to_owned()
            />
        </TabRail>
        <ScreenBody presentation=ScreenBodyPresentation::Settings>
            <div class:hidden=move || active_tab.get() != ProfileEditorTab::Terminal>
                <terminal_layout::ProfileTerminalLayout profile_id state=terminal_state />
            </div>
            <div class:hidden=move || active_tab.get() != ProfileEditorTab::Details>
                <ProfileDetailsEditor
                    profile_id
                    profile_name=profile_name.clone()
                    state=details_state
                    on_deleted=Callback::new(move |()| {
                        details_state.discard();
                        projects_state.discard();
                        appearance_state.discard();
                        terminal_state.discard();
                    })
                />
            </div>
            <div class:hidden=move || active_tab.get() != ProfileEditorTab::Projects>
                <ProfileProjectsEditor
                    profile_name
                    state=projects_state
                    pending=update.pending().into()
                />
            </div>
            <div class:hidden=move || active_tab.get() != ProfileEditorTab::Appearance>
                <ProfileAppearanceEditor profile_id state=appearance_state />
            </div>
        </ScreenBody>
    }
}

#[component]
fn ProfileEditorTabItem(
    tab: ProfileEditorTab,
    active_tab: RwSignal<ProfileEditorTab>,
    label: String,
) -> impl IntoView {
    let active = Signal::derive(move || active_tab.get() == tab);
    view! {
        <TabRailItem active available=true>
            <TabRailItemTrigger
                active
                available=true
                aria_label=label.clone()
                on_click=Callback::new(move |()| active_tab.set(tab))
            >
                <TabRailLabel>{label}</TabRailLabel>
            </TabRailItemTrigger>
        </TabRailItem>
    }
}
