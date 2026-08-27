use leptos::prelude::*;

/// Renders a viewport-sized column that contains one route screen.
#[component]
pub fn Screen(children: Children) -> impl IntoView {
    view! {
        <div class="flex h-dvh [min-height:-webkit-fill-available] flex-col overflow-hidden pb-screen-bottom">
            {children()}
        </div>
    }
}

/// Renders a viewport-sized terminal screen that follows the software keyboard boundary.
#[component]
pub fn TerminalScreen(children: Children) -> impl IntoView {
    view! { <div class="relative flex h-visual-viewport flex-col overflow-hidden">{children()}</div> }
}
