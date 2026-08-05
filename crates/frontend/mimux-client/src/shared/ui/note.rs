use leptos::prelude::*;

/// Renders compact supporting copy below a control or group.
#[component]
pub fn Note(children: Children) -> impl IntoView {
    view! { <p class="text-[11.5px] text-faint mx-1 my-2.5">{children()}</p> }
}
