//! Files route composition.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::{list_profiles_error_message, use_i18n};

use crate::{
    shared::{
        grpc::report_request_error,
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            screen::Screen,
            screen_body::ScreenBody,
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::{
        files::{
            audio_playback::AudioPlaybackProvider,
            files_route::FilesRouteContext,
            files_tour,
            files_view_state::{FilesViewState, active_profile_file_filter},
            ui::{
                file_browser::{FileBrowser, FilesBreadcrumbs},
                file_viewer::FileViewerShelf,
                files_app_bar::{FilesAppBar, ProfileFetchState},
            },
        },
        profiles::api::query::{invalidate_profile_queries, use_get_active_profile},
    },
};

#[component]
pub(crate) fn FilesView(
    navigation: FilesRouteContext,
    #[prop(optional)] on_back: Option<Callback<()>>,
) -> impl IntoView {
    provide_context(navigation);
    let i18n = use_i18n();
    let files_state = expect_context::<FilesViewState>();
    let viewing = files_state.viewing();
    Effect::new(move |_| {
        navigation.current.track();
        viewing.set(None);
        files_state.clear_search();
    });
    let active_profile_query = use_get_active_profile();
    // Tracks only the fetch outcome so a changed profile keeps the mounted browser and its listing.
    let profile_fetch_outcome = Memo::new(move |_| {
        active_profile_query.with(|profile| {
            profile
                .as_ref()
                .map(|result| result.as_ref().map(|_| ()).map_err(Clone::clone))
        })
    });
    let profile_fetch_state = Memo::new(move |_| match profile_fetch_outcome.get() {
        None => ProfileFetchState::Loading,
        Some(Err(_)) => ProfileFetchState::Failed,
        Some(Ok(())) => ProfileFetchState::Ready,
    });

    Effect::new(move |_| {
        let active_profile = active_profile_query.get();
        let Some(Ok(active_profile)) = active_profile else {
            return;
        };
        let profile_filter = active_profile_file_filter(active_profile.as_ref());
        if files_state.observe_profile_filter(profile_filter) {
            files_state.invalidate_listings();
        }
    });

    view! {
        <Screen>
            <FilesAppBar profile_fetch_state on_back />
            <div class="files-breadcrumbs" data-tour=files_tour::BREADCRUMBS_ANCHOR.value()>
                <FilesBreadcrumbs />
            </div>
            {move || match profile_fetch_outcome.get() {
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
                Some(Ok(())) => {
                    view! {
                        <AudioPlaybackProvider>
                            <FileBrowser />
                        </AudioPlaybackProvider>
                    }
                        .into_any()
                }
            }}
            <FileViewerShelf viewing />
        </Screen>
    }
}
