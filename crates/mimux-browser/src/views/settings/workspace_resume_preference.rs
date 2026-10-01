use leptos::prelude::*;
use leptos_use::storage::UseStorageOptions;

use crate::shared::browser_storage::BrowserStorageKey;

const WORKSPACE_RESUME_PREFERENCE_STORAGE_KEY: BrowserStorageKey<bool> =
    BrowserStorageKey::new("mimux.workspace.resumeLastSessionOnStartup");

#[derive(Clone, Copy)]
pub(crate) struct WorkspaceResumePreference {
    pub(crate) resume_last_session_on_startup: Signal<bool>,
    pub(crate) set_resume_last_session_on_startup: Callback<bool>,
    pub(crate) persistence_failed: RwSignal<bool>,
}

pub(crate) fn provide_workspace_resume_preference() {
    let persistence_failed = RwSignal::new(false);
    let (stored, set_stored) = WORKSPACE_RESUME_PREFERENCE_STORAGE_KEY.use_value_with_options(
        UseStorageOptions::default()
            .initial_value(true)
            .on_error(move |_| persistence_failed.set(true)),
    );
    provide_context(WorkspaceResumePreference {
        resume_last_session_on_startup: stored,
        set_resume_last_session_on_startup: Callback::new(move |enabled: bool| {
            set_stored.set(enabled);
        }),
        persistence_failed,
    });
}
