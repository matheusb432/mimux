//! A small turning ring for work that is running now.

use leptos::prelude::*;

/// A ring in the current text color, shown at once while `active`, and hidden from assistive
/// technology; its control announces the work through `aria-busy`.
#[component]
pub fn Spinner(#[prop(default = true.into(), into)] active: Signal<bool>) -> impl IntoView {
    view! {
        <Show when=move || active.get()>
            <span class="ui-spinner" aria-hidden="true"></span>
        </Show>
    }
}
