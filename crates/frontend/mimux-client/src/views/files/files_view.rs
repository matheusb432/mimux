//! Files route composition and compatibility states.

use leptos::prelude::*;
use leptos_fetch::QueryClient;

use super::{
    FilesViewState, active_file_access_scope,
    api::{self, CompatibilityState},
    ui::{FileBrowser, FileViewer},
};
use crate::{
    entities::profiles::{invalidate_profile_queries, use_get_profiles},
    shared::ui::{
        Button, ButtonSize, ButtonVariant, Screen, ScreenBody, StatusState, StatusStateVariant,
    },
};

#[component]
pub(crate) fn FilesView() -> impl IntoView {
    let viewing = RwSignal::new(None::<String>);
    let protocol = api::use_check_files_api_compatibility();
    let files_state = expect_context::<FilesViewState>();
    let current_directory = files_state.current_directory();
    let profiles_query = use_get_profiles();
    let query_client = expect_context::<QueryClient>();

    Effect::new(move |_| {
        let Some(Ok(profiles)) = profiles_query.get() else {
            return;
        };
        let access_scope = active_file_access_scope(Some(&profiles));
        if files_state.observe_access_scope(access_scope) {
            if current_directory.get_untracked().is_some() {
                current_directory.set(None);
            }
            if viewing.get_untracked().is_some() {
                viewing.set(None);
            }
            files_state.invalidate_listings();
        }
    });
    on_cleanup(move || files_state.invalidate_listings());

    view! {
        {move || match protocol.get() {
            None | Some(CompatibilityState::Reloading) => {
                view! {
                    <FilesStatus
                        message="updating application..."
                        variant=StatusStateVariant::Loading
                    />
                }
                    .into_any()
            }
            Some(CompatibilityState::Unavailable) => {
                view! {
                    <FilesStatus
                        message="couldn't reach file service"
                        variant=StatusStateVariant::Error
                        action_label="Retry"
                        on_action=Callback::new(move |()| {
                            query_client
                                .invalidate_query(api::check_files_api_compatibility_query(), ());
                        })
                    />
                }
                    .into_any()
            }
            Some(CompatibilityState::Recovery) => {
                view! {
                    <FilesStatus
                        message="Files need a compatible application version."
                        guidance="Reload the app to match this server."
                        variant=StatusStateVariant::Neutral
                        action_label="Reload app"
                        on_action=Callback::new(move |()| api::retry_reload())
                    />
                }
                    .into_any()
            }
            Some(CompatibilityState::Compatible) => {
                view! {
                    <Transition fallback=move || {
                        view! {
                            <FilesStatus
                                message="loading profiles..."
                                variant=StatusStateVariant::Loading
                            />
                        }
                    }>
                        {move || match profiles_query.get() {
                            None => ().into_any(),
                            Some(Err(error)) => {
                                view! {
                                    <FilesStatus
                                        message=error.to_string()
                                        variant=StatusStateVariant::Error
                                        action_label="Retry"
                                        on_action=Callback::new(move |()| {
                                            invalidate_profile_queries();
                                        })
                                    />
                                }
                                    .into_any()
                            }
                            Some(Ok(_)) => {
                                match viewing.get() {
                                    Some(path) => {
                                        view! { <FileViewer path=path viewing=viewing /> }
                                            .into_any()
                                    }
                                    None => view! { <FileBrowser viewing=viewing /> }.into_any(),
                                }
                            }
                        }}
                    </Transition>
                }
                    .into_any()
            }
        }}
    }
}

#[component]
fn FilesStatus(
    #[prop(into)] message: String,
    #[prop(optional, into)] guidance: String,
    #[prop(optional)] variant: StatusStateVariant,
    #[prop(optional)] action_label: &'static str,
    #[prop(optional)] on_action: Option<Callback<()>>,
) -> impl IntoView {
    let detail = (!guidance.is_empty()).then_some(guidance);
    let action = on_action.map(|on_action| {
        Box::new(move || {
            view! {
                <Button
                    variant=ButtonVariant::AccentSubtle
                    size=ButtonSize::Compact
                    on_click=on_action
                >
                    {action_label}
                </Button>
            }
            .into_any()
        }) as Children
    });

    view! {
        <Screen>
            <ScreenBody>
                <StatusState message=message detail=detail action=action variant=variant />
            </ScreenBody>
        </Screen>
    }
}
