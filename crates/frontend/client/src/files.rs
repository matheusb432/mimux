//! Read-only file browser and viewer.

pub mod api;
mod browser;
mod compatibility;
mod options;
mod search;
mod viewer;

use leptos::prelude::*;
use models::TabProfiles;

use self::compatibility::CompatibilityState;
use crate::{
    shared::ui::{EmptyState, ScreenBody},
    tab_profiles::TabProfilesCtx,
};

#[derive(Clone, Debug, Eq, PartialEq)]
enum AccessKeyObservation {
    Unobserved,
    Observed(Option<(String, bool)>),
}

/// Stores Files navigation across route changes. `None` selects server home.
#[derive(Clone, Copy)]
pub struct FilesCwd(
    pub RwSignal<Option<String>>,
    RwSignal<AccessKeyObservation>,
    RwSignal<u64>,
);

impl FilesCwd {
    pub(crate) fn new() -> Self {
        Self(
            RwSignal::new(None),
            RwSignal::new(AccessKeyObservation::Unobserved),
            RwSignal::new(0),
        )
    }
}

#[component]
pub fn FilesView() -> impl IntoView {
    let viewing = RwSignal::new(None::<String>);
    let protocol = LocalResource::new(compatibility::check);
    let files_cwd = use_context::<FilesCwd>().expect("FilesCwd ctx");
    let cwd = files_cwd.0;
    let profiles = use_context::<TabProfilesCtx>().expect("TabProfilesCtx");
    let access_key_last = files_cwd.1;
    let navigation_generation = files_cwd.2;

    Effect::new(move |_| {
        let access_key = profiles
            .config
            .with(|config| active_file_access(config.as_ref()));
        if let AccessKeyObservation::Observed(access_key_previous) = access_key_last.get_untracked()
            && access_key_previous != access_key
        {
            if cwd.get_untracked().is_some() {
                cwd.set(None);
            }
            if viewing.get_untracked().is_some() {
                viewing.set(None);
            }
            navigation_generation.update(|generation| {
                *generation = generation.wrapping_add(1);
            });
        }
        access_key_last.set(AccessKeyObservation::Observed(access_key));
    });
    on_cleanup(move || {
        navigation_generation.update(|generation| {
            *generation = generation.wrapping_add(1);
        });
    });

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
                        on_action=Callback::new(move |()| protocol.refetch())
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
                        on_action=Callback::new(move |()| compatibility::retry_reload())
                    />
                }
                    .into_any()
            }
            Some(CompatibilityState::Compatible) => {
                match viewing.get() {
                    Some(path) => {
                        view! { <viewer::FileViewer path=path viewing=viewing /> }.into_any()
                    }
                    None => view! { <browser::FileBrowser viewing=viewing /> }.into_any(),
                }
            }
        }}
    }
}

#[component]
fn FilesStatus(
    message: &'static str,
    #[prop(optional)] guidance: &'static str,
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

fn active_file_access(config: Option<&TabProfiles>) -> Option<(String, bool)> {
    let config = config?;
    let name = config.active()?.as_str();
    let profile = config.profile(name)?;
    Some((name.to_string(), profile.all_files_enabled()))
}
