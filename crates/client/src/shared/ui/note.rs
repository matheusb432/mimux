use leptos::prelude::*;

/// Small muted caption paragraph.
#[component]
pub fn Note(children: Children) -> impl IntoView {
    view! { <p class="text-[11.5px] text-faint mx-1 my-2.5">{children()}</p> }
}
