use leptos::prelude::*;

/// Renders compact supporting copy below a control or group.
#[component]
pub fn Note(children: Children) -> impl IntoView {
    view! { <p class="ui-note">{children()}</p> }
}
