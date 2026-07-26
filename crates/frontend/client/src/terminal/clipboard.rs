//! Terminal-owned clipboard hook facade.

use leptos::prelude::*;
use leptos_use::UseClipboardReturn;

pub(super) struct Clipboard {
    pub(super) copied: Signal<bool>,
    pub(super) copy: Callback<String>,
}

pub(super) fn use_clipboard() -> Clipboard {
    let UseClipboardReturn { copied, copy, .. } = leptos_use::use_clipboard();

    Clipboard {
        copied,
        copy: Callback::new(move |text: String| copy(&text)),
    }
}
