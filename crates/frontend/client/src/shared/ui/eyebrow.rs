use leptos::prelude::*;

/// Renders an overline label. `eyebrow` is a browser-test selector.
#[component]
pub fn Eyebrow(children: Children) -> impl IntoView {
    view! {
        <div class="eyebrow text-[9.5px] tracking-[0.12em] uppercase text-faint font-bold mt-[9px] mx-1 mb-2">
            {children()}
        </div>
    }
}
