use leptos::prelude::*;

/// Renders a viewport-sized column that contains one route screen.
#[component]
pub fn Screen(children: Children) -> impl IntoView {
    view! {
        <div class="flex h-dvh [min-height:-webkit-fill-available] flex-col overflow-hidden pb-[calc(var(--spacing-tab-bar)+var(--spacing-safe-area-bottom))]">
            {children()}
        </div>
    }
}

/// Renders a viewport-sized terminal screen that follows the software keyboard boundary.
#[component]
pub fn TerminalScreen(children: Children) -> impl IntoView {
    view! {
        <div class="flex h-[var(--visual-viewport-height)] flex-col overflow-hidden pb-visible-safe-area-bottom">
            {children()}
        </div>
    }
}
