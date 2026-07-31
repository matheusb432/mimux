//! Files route composition and compatibility states.

use leptos::prelude::*;
use leptos_fetch::QueryClient;

use super::{
    FilesPageState, active_file_access_scope,
    api::{self, CompatibilityState},
    ui::{FileBrowser, FileViewer},
};
use crate::{
    entities::profiles::{invalidate_profile_queries, use_get_profiles},
    shared::ui::{EmptyState, ScreenBody},
};

#[component]
pub(crate) fn FilesView() -> impl IntoView {
    let viewing = RwSignal::new(None::<String>);
    let protocol = api::use_check_files_api_compatibility();
    let files_state = use_context::<FilesPageState>().expect("FilesPageState ctx");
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
                view! { <FilesStatus message="updating application..." /> }.into_any()
            }
            Some(CompatibilityState::Unavailable) => {
                view! {
                    <FilesStatus
                        message="couldn't reach file service"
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
                        action_label="Reload app"
                        on_action=Callback::new(move |()| api::retry_reload())
                    />
                }
                    .into_any()
            }
            Some(CompatibilityState::Compatible) => {
                view! {
                    <Transition fallback=move || {
                        view! { <FilesStatus message="loading profiles..." /> }
                    }>
                        {move || match profiles_query.get() {
                            None => ().into_any(),
                            Some(Err(error)) => {
                                view! {
                                    <FilesStatus
                                        message=error.to_string()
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
    #[prop(optional)] action_label: &'static str,
    #[prop(optional)] on_action: Option<Callback<()>>,
) -> impl IntoView {
    view! {
        <div class="screen">
            <ScreenBody>
                <EmptyState>
                    <span class="block">{message}</span>
                    {(!guidance.is_empty())
                        .then(|| view! { <span class="mt-2 block">{guidance}</span> })}
                </EmptyState>
                {on_action
                    .map(|on_action| {
                        view! {
                            <button
                                type="button"
                                class="self-center rounded-[9px] border border-line bg-surface px-4 py-[9px] text-xs font-semibold text-accent [font:inherit] cursor-pointer hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                                on:click=move |_| on_action.run(())
                            >
                                {action_label}
                            </button>
                        }
                    })}
            </ScreenBody>
        </div>
    }
}
