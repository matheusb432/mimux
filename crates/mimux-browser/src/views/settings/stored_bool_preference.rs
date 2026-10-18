use leptos::prelude::*;
use leptos_use::storage::UseStorageOptions;

use crate::shared::browser_storage::BrowserStorageKey;

#[derive(Clone, Copy)]
pub(super) struct StoredBoolPreference {
    pub(super) value: Signal<bool>,
    pub(super) set_value: Callback<bool>,
    pub(super) persistence_failed: RwSignal<bool>,
}

pub(super) fn use_stored_bool_preference(
    key: &BrowserStorageKey<bool>,
    initial_value: bool,
) -> StoredBoolPreference {
    let persistence_failed = RwSignal::new(false);
    let (value, set_stored) = key.use_value_with_options(
        UseStorageOptions::default()
            .initial_value(initial_value)
            .on_error(move |_| persistence_failed.set(true)),
    );
    StoredBoolPreference {
        value,
        set_value: Callback::new(move |enabled| set_stored.set(enabled)),
        persistence_failed,
    }
}
