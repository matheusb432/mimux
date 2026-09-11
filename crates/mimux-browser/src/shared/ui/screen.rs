use leptos::prelude::*;

/// Renders a viewport-sized column that contains one route screen.
#[component]
pub fn Screen(children: Children) -> impl IntoView {
    view! { <div class="ui-screen">{children()}</div> }
}

/// Renders a viewport-sized terminal screen that follows the software keyboard boundary.
#[component]
pub fn TerminalScreen(children: Children) -> impl IntoView {
    view! { <div class="ui-terminal-screen">{children()}</div> }
}
