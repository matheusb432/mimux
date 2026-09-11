use leptos::prelude::*;

#[component]
pub(crate) fn LoadingPing() -> impl IntoView {
    view! {
        <span class="ui-loading-ping" aria-hidden="true">
            <span class="ui-loading-ping-pulse"></span>
            <span class="ui-loading-ping-dot"></span>
        </span>
    }
}
