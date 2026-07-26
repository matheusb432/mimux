//! Shared state and commands for server-persisted terminal profiles.

pub mod api;
mod writer;

use std::sync::{Arc, Mutex};

use leptos::{prelude::*, task::spawn_local};
use models::TabProfiles;
use wire::MoveTabProfileTabRequest;
use writer::{Admission, MutationWriter};

use crate::toasts::ToastsCtx;

enum ConfigMutation {
    SetActiveProfile(String),
    SetFileAccess {
        profile: String,
        all_files_enabled: bool,
    },
    CreateProfile(String),
    DeleteProfile(String),
    DeleteTab {
        profile: String,
        tab: String,
    },
    AddTabs {
        profile: String,
        tabs: Vec<String>,
    },
    MoveTab(MoveTabProfileTabRequest),
}

impl ConfigMutation {
    fn file_access_profile(&self) -> Option<&str> {
        match self {
            Self::SetFileAccess { profile, .. } => Some(profile),
            _ => None,
        }
    }

    async fn execute(self) -> Result<(TabProfiles, String), api::ApiError> {
        match self {
            Self::SetActiveProfile(profile) => {
                let config = api::set_active_profile(&profile).await?;
                Ok((config, format!("Switched to \"{profile}\"")))
            }
            Self::SetFileAccess {
                profile,
                all_files_enabled,
            } => {
                let config = api::set_file_access(&profile, all_files_enabled).await?;
                Ok((config, format!("Updated file access for \"{profile}\"")))
            }
            Self::CreateProfile(name) => {
                let config = api::create_tab_profile(&name).await?;
                Ok((config, format!("Added \"{name}\"")))
            }
            Self::DeleteProfile(profile) => {
                let config = api::delete_tab_profile(&profile).await?;
                Ok((config, format!("Deleted \"{profile}\"")))
            }
            Self::DeleteTab { profile, tab } => {
                let config = api::delete_tab(&profile, &tab).await?;
                Ok((config, format!("Removed \"{tab}\"")))
            }
            Self::AddTabs { profile, tabs } => {
                let count = tabs.len();
                let config = api::add_profile_tabs(&profile, tabs).await?;
                let noun = if count == 1 { "tab" } else { "tabs" };
                Ok((config, format!("Added {count} {noun} to \"{profile}\"")))
            }
            Self::MoveTab(command) => {
                let config = api::move_tab(&command).await?;
                Ok((config, format!("Moved \"{}\"", command.tab)))
            }
        }
    }
}

async fn run_config_writer(
    writer: Arc<Mutex<MutationWriter<ConfigMutation>>>,
    confirmed_config: RwSignal<Option<TabProfiles>>,
    file_access_update_profile: RwSignal<Option<String>>,
    toasts: ToastsCtx,
) {
    loop {
        let mutation = writer
            .lock()
            .expect("tab-profile mutation writer lock poisoned")
            .start_next()
            .expect("scheduled tab-profile mutation writer has pending work");
        let file_access_profile = mutation.file_access_profile().map(str::to_owned);

        match mutation.execute().await {
            Ok((config, message)) => {
                confirmed_config.set(Some(config));
                toasts.success(message);
            }
            Err(error) => {
                toasts.error(error.to_string());
                if let Some(config) = api::fetch_tab_profiles().await {
                    confirmed_config.set(Some(config));
                }
            }
        }
        if file_access_profile.is_some() {
            file_access_update_profile.set(None);
        }

        let has_next = writer
            .lock()
            .expect("tab-profile mutation writer lock poisoned")
            .complete();
        if !has_next {
            break;
        }
    }
}

/// Server-backed terminal-profile state and write operations.
#[derive(Clone, Copy)]
pub struct TabProfilesCtx {
    pub config: Signal<Option<TabProfiles>>,
    pub file_access_update_profile: Signal<Option<String>>,
    pub set_active_profile: Callback<String>,
    pub set_file_access: Callback<(String, bool)>,
    pub create_profile: Callback<String>,
    pub delete_profile: Callback<String>,
    pub delete_tab: Callback<(String, String)>,
    pub add_tabs: Callback<(String, Vec<String>)>,
    pub move_tab: Callback<MoveTabProfileTabRequest>,
}

/// Fetches terminal profiles and provides their shared context.
#[allow(clippy::too_many_lines)]
pub fn provide_tab_profiles() -> TabProfilesCtx {
    let confirmed_config = RwSignal::new(None::<TabProfiles>);
    let file_access_update_profile = RwSignal::new(None::<String>);
    let toasts = use_context::<ToastsCtx>().expect("ToastsCtx");
    let fetched = LocalResource::new(api::fetch_tab_profiles);
    Effect::new(move |_| {
        if let Some(config) = fetched.get().flatten() {
            confirmed_config.set(Some(config));
        }
    });

    let writer = Arc::new(Mutex::new(MutationWriter::new()));
    let enqueue_mutation = Callback::new(move |mutation: ConfigMutation| {
        if mutation.file_access_profile().is_some()
            && file_access_update_profile.get_untracked().is_some()
        {
            return;
        }

        let file_access_profile = mutation.file_access_profile().map(str::to_owned);
        let admission = writer
            .lock()
            .expect("tab-profile mutation writer lock poisoned")
            .enqueue(mutation);
        if admission == Admission::Full {
            toasts.warning("Too many profile updates are pending");
            return;
        }

        if let Some(profile) = file_access_profile {
            file_access_update_profile.set(Some(profile));
        }
        if admission == Admission::Start {
            spawn_local(run_config_writer(
                Arc::clone(&writer),
                confirmed_config,
                file_access_update_profile,
                toasts,
            ));
        }
    });

    let ctx = TabProfilesCtx {
        config: confirmed_config.into(),
        file_access_update_profile: file_access_update_profile.into(),
        set_active_profile: Callback::new(move |profile: String| {
            enqueue_mutation.run(ConfigMutation::SetActiveProfile(profile));
        }),
        set_file_access: Callback::new(move |(profile, all_files_enabled): (String, bool)| {
            enqueue_mutation.run(ConfigMutation::SetFileAccess {
                profile,
                all_files_enabled,
            });
        }),
        create_profile: Callback::new(move |name: String| {
            enqueue_mutation.run(ConfigMutation::CreateProfile(name));
        }),
        delete_profile: Callback::new(move |profile: String| {
            enqueue_mutation.run(ConfigMutation::DeleteProfile(profile));
        }),
        delete_tab: Callback::new(move |(profile, tab): (String, String)| {
            enqueue_mutation.run(ConfigMutation::DeleteTab { profile, tab });
        }),
        add_tabs: Callback::new(move |(profile, tabs): (String, Vec<String>)| {
            enqueue_mutation.run(ConfigMutation::AddTabs { profile, tabs });
        }),
        move_tab: Callback::new(move |command: MoveTabProfileTabRequest| {
            enqueue_mutation.run(ConfigMutation::MoveTab(command));
        }),
    };
    provide_context(ctx);
    ctx
}
