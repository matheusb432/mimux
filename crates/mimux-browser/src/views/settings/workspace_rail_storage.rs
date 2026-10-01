use leptos::prelude::*;
use leptos_use::storage::UseStorageOptions;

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
    let persistence_failed = RwSignal::new(false);
    let (stored, set_stored) = WORKSPACE_RAIL_PREVIEW_STORAGE_KEY.use_value_with_options(
        UseStorageOptions::default()
            .initial_value(true)
            .on_error(move |_| persistence_failed.set(true)),
    );
    provide_context(WorkspaceRailPreference {
        swipe_preview_enabled: stored,
        set_swipe_preview_enabled: Callback::new(move |enabled: bool| {
            set_stored.set(enabled);
        }),
        persistence_failed,
    });
}
