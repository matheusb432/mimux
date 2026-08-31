//! Files route composition.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::{list_profiles_error_message, use_i18n};

use crate::{
    entities::{
        files::FileViewerShelf,
        profiles::api::query::{invalidate_profile_queries, use_get_active_profile},
    },
    shared::{
        grpc::report_request_error,
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            screen::Screen,
            screen_body::ScreenBody,
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::files::{
        files_view_state::{FilesViewState, active_profile_file_filter},
        ui::{
            file_browser::FileBrowser,
            files_app_bar::{FilesAppBar, ProfileFetchState},
        },
    },
};

#[component]
pub(crate) fn FilesView() -> impl IntoView {
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();
    let viewing = files_state.viewing();
    viewing.set(None);
    let active_profile_query = use_get_active_profile();
    let profile_fetch_state = RwSignal::new(ProfileFetchState::Loading);

    Effect::new(move |_| {
        let active_profile = active_profile_query.get();
        profile_fetch_state.set(match &active_profile {
            None => ProfileFetchState::Loading,
            Some(Err(_)) => ProfileFetchState::Failed,
            Some(Ok(_)) => ProfileFetchState::Ready,
        });
        let Some(Ok(active_profile)) = active_profile else {
            return;
        };
        let profile_filter = active_profile_file_filter(active_profile.as_ref());
        if files_state.observe_profile_filter(profile_filter) {
            reset_file_navigation(files_state);
        }
    });
    on_cleanup(move || files_state.invalidate_listings());

    view! {
        <Screen>
            <FilesAppBar profile_fetch_state />
            {move || match active_profile_query.get() {
                None => ().into_any(),
                Some(Err(error)) => {
                    let action = Box::new(move || {
                        view! {
                            <Button
                                variant=ButtonVariant::AccentSubtle
                                size=ButtonSize::Compact
                                on_click=Callback::new(move |()| invalidate_profile_queries())
                            >
                                {move || t_string!(i18n, common.retry)}
                            </Button>
                        }
                            .into_any()
                    }) as Children;
                    view! {
                        <ScreenBody>
                            <StatusState
                                message=report_request_error(
                                    "loading profiles for Files failed",
                                    i18n.get_locale(),
                                    &error,
                                    list_profiles_error_message,
                                )
                                variant=StatusStateVariant::Error
                                action=Some(action)
                            />
                        </ScreenBody>
                    }
                        .into_any()
                }
                Some(Ok(_)) => view! { <FileBrowser /> }.into_any(),
            }}
            <FileViewerShelf viewing />
        </Screen>
    }
}

fn reset_file_navigation(files_state: FilesViewState) {
    let current_directory = files_state.current_directory();
    let viewing = files_state.viewing();
    if current_directory.get_untracked().is_some() {
        current_directory.set(None);
    }
    if viewing.get_untracked().is_some() {
        viewing.set(None);
    }
    files_state.invalidate_listings();
}
