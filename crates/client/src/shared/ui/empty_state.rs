use leptos::prelude::*;

/// Placeholder text for an empty list/screen.
#[component]
pub fn EmptyState(children: Children) -> impl IntoView {
    view! { <div class="text-faint text-[13px] text-center py-10">{children()}</div> }
}
