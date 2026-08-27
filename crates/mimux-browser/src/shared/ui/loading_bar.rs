use leptos::prelude::*;

/// Renders a zero-height indeterminate loading rail over the following content.
#[component]
pub fn LoadingBar() -> impl IntoView {
    view! {
        <div class="relative h-0 shrink-0" aria-hidden="true">
            <div class="pointer-events-none absolute inset-x-0 top-0 h-0.5 overflow-hidden">
                <span class="block h-full w-1/4 bg-accent opacity-0 motion-safe:animate-pending-rail"></span>
            </div>
        </div>
    }
}
