use leptos::prelude::*;

/// Overline / caption label. `eyebrow` is a style-free test marker (see
/// `tests/browser/support/selectors.ts`) kept alongside the inlined utilities.
#[component]
pub fn Eyebrow(children: Children) -> impl IntoView {
    view! {
        <div class="eyebrow text-[9.5px] tracking-[0.12em] uppercase text-faint font-bold mt-[9px] mx-1 mb-2">
            {children()}
        </div>
    }
}
