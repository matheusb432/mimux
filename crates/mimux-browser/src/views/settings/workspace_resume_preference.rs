use leptos::prelude::*;

use super::stored_bool_preference::use_stored_bool_preference;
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
    let preference = use_stored_bool_preference(&WORKSPACE_RESUME_PREFERENCE_STORAGE_KEY, true);
    provide_context(WorkspaceResumePreference {
        resume_last_session_on_startup: preference.value,
        set_resume_last_session_on_startup: preference.set_value,
        persistence_failed: preference.persistence_failed,
    });
}
