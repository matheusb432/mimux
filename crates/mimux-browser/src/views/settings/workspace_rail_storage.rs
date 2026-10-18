use leptos::prelude::*;

use super::stored_bool_preference::use_stored_bool_preference;
use crate::shared::browser_storage::BrowserStorageKey;

const WORKSPACE_RAIL_PREVIEW_STORAGE_KEY: BrowserStorageKey<bool> =
    BrowserStorageKey::new("mimux.workspace.swipeRailPreview");

#[derive(Clone, Copy)]
pub(crate) struct WorkspaceRailPreference {
    pub(crate) swipe_preview_enabled: Signal<bool>,
    pub(crate) set_swipe_preview_enabled: Callback<bool>,
    pub(crate) persistence_failed: RwSignal<bool>,
}

pub(crate) fn provide_workspace_rail_preference() {
    let preference = use_stored_bool_preference(&WORKSPACE_RAIL_PREVIEW_STORAGE_KEY, true);
    provide_context(WorkspaceRailPreference {
        swipe_preview_enabled: preference.value,
        set_swipe_preview_enabled: preference.set_value,
        persistence_failed: preference.persistence_failed,
    });
}
