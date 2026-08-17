//! Files route composition.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, get_profiles_error_message, use_i18n};

use crate::{
    entities::profiles::api::query::{
        GetProfilesRequestError, invalidate_profile_queries, use_get_profiles,
    },
    shared::{
        http::client_api_error::{ClientApiError, EndpointApiError, log_request_error},
        ui::{
            bottom_shelf::BottomShelf,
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
            file_viewer::{FileViewer, file_name},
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
    let profiles_query = use_get_profiles();
    let profile_fetch_state = RwSignal::new(ProfileFetchState::Loading);

    Effect::new(move |_| {
        let profiles = profiles_query.get();
        profile_fetch_state.set(match &profiles {
            None => ProfileFetchState::Loading,
            Some(Err(_)) => ProfileFetchState::Failed,
            Some(Ok(_)) => ProfileFetchState::Ready,
        });
        let Some(Ok(profiles)) = profiles else {
            return;
        };
        let profile_filter = active_profile_file_filter(Some(&profiles));
        if files_state.observe_profile_filter(profile_filter) {
            reset_file_navigation(files_state);
        }
    });
    on_cleanup(move || files_state.invalidate_listings());

    view! {
        <Screen>
            <FilesAppBar profile_fetch_state />
            {move || match profiles_query.get() {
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
                                message=get_profiles_request_error_message(
                                    i18n.get_locale(),
                                    &error,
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
            <SelectedFileShelf />
        </Screen>
    }
}

#[component]
fn SelectedFileShelf() -> impl IntoView {
    let i18n = use_i18n();
    let viewing = expect_context::<FilesViewState>().viewing();
    let open = Signal::derive(move || viewing.with(Option::is_some));
    let title = Signal::derive(move || {
        viewing.with(|path| path.as_deref().map(file_name).unwrap_or_default())
    });
    let close_label = Signal::derive(move || {
        let title = title.get();
        format!("{}: {title}", t_string!(i18n, common.close))
    });

    view! {
        <BottomShelf open title close_label on_dismiss=Callback::new(move |()| viewing.set(None))>
            {move || viewing.get().map(|path| view! { <FileViewer path /> })}
        </BottomShelf>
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

fn get_profiles_request_error_message(locale: Locale, error: &GetProfilesRequestError) -> String {
    log_request_error("loading profiles for Files failed", error);
    match error {
        EndpointApiError::Api { error, .. } => get_profiles_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn client_error_message(locale: Locale, error: &ClientApiError) -> String {
    match error {
        ClientApiError::InvalidRequest { .. } => {
            td_string!(locale, errors.client.invalid_request).to_owned()
        }
        ClientApiError::Timeout => td_string!(locale, errors.client.timeout).to_owned(),
        ClientApiError::Transport => td_string!(locale, errors.client.transport).to_owned(),
        ClientApiError::InvalidResponse => {
            td_string!(locale, errors.client.invalid_response).to_owned()
        }
    }
}
