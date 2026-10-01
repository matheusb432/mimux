use leptos::prelude::*;
use leptos_use::storage::UseStorageOptions;

use super::sort_order::FileSortOrder;
use crate::shared::browser_storage::BrowserStorageKey;

const FILE_SORT_ORDER_STORAGE_KEY: BrowserStorageKey<FileSortOrder> =
    BrowserStorageKey::new("mimux.files.sortOrder");

#[derive(Clone, Copy)]
pub(crate) struct FileSortOrderContext {
    pub(crate) order: Signal<FileSortOrder>,
    pub(crate) save: Callback<FileSortOrder>,
    pub(crate) persistence_failed: RwSignal<bool>,
}

pub(crate) fn provide_file_sort_order() {
    let persistence_failed = RwSignal::new(false);
    let (stored, set_stored) = FILE_SORT_ORDER_STORAGE_KEY.use_value_with_options(
        UseStorageOptions::default().on_error(move |_| persistence_failed.set(true)),
    );
    provide_context(FileSortOrderContext {
        order: stored,
        save: Callback::new(move |order: FileSortOrder| {
            set_stored.set(order);
        }),
        persistence_failed,
    });
}
