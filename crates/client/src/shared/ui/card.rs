use leptos::prelude::*;

/// Bordered surface that groups rows. `settings-tgroup` is a style-free test
/// marker kept alongside the inlined utilities.
#[component]
pub fn Card(
    children: Children,
    #[prop(optional, into)] role: Option<String>,
    #[prop(optional, into)] aria_label: Option<String>,
) -> impl IntoView {
    view! {
        <div
            class="settings-tgroup bg-surface border border-line rounded-lg overflow-hidden mb-1.5"
            role=role
            aria-label=aria_label
        >
            {children()}
        </div>
    }
}
