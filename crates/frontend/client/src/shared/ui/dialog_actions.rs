use leptos::prelude::*;

/// Renders a dialog's trailing action row.
#[component]
pub fn DialogActions(children: Children) -> impl IntoView {
    view! { <div class="flex gap-2 justify-end">{children()}</div> }
}
