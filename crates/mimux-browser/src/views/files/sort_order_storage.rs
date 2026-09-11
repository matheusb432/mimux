use codee::string::FromToStringCodec;
use leptos::prelude::*;
use leptos_use::storage::{UseStorageOptions, use_local_storage_with_options};

use super::sort_order::FileSortOrder;

#[derive(Clone, Copy)]
pub(crate) struct FileSortOrderContext {
    pub(crate) order: Signal<FileSortOrder>,
    pub(crate) save: Callback<FileSortOrder>,
    pub(crate) persistence_failed: RwSignal<bool>,
}

pub(crate) fn provide_file_sort_order() {
    let persistence_failed = RwSignal::new(false);
    let (stored, set_stored, _) = use_local_storage_with_options::<String, FromToStringCodec>(
        "mimux.files.sortOrder",
        UseStorageOptions::default().on_error(move |_| persistence_failed.set(true)),
    );
    provide_context(FileSortOrderContext {
        order: Signal::derive(move || FileSortOrder::from_storage(&stored.get())),
        save: Callback::new(move |order: FileSortOrder| {
            set_stored.set(order.storage_value().to_owned());
        }),
        persistence_failed,
    });
}
