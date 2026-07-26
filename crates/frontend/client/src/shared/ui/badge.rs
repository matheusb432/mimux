use leptos::prelude::*;

/// Renders inline badge content.
#[component]
pub fn Badge(children: Children) -> impl IntoView {
    view! {
        <span class="flex-none text-[10.5px] font-bold text-faint bg-bg border border-line rounded-full py-0.5 px-2">
            {children()}
        </span>
    }
}
