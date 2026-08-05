use leptos::prelude::*;

/// Renders a viewport-sized column that contains one route screen.
#[component]
pub fn Screen(children: Children) -> impl IntoView {
    screen_frame(children, false)
}

/// Renders a viewport-sized terminal screen that follows the software keyboard boundary.
#[component]
pub fn TerminalScreen(children: Children) -> impl IntoView {
    screen_frame(children, true)
}

fn screen_frame(children: Children, terminal: bool) -> impl IntoView {
    let navigation = !terminal;

    view! {
        <div
            class="flex h-dvh [min-height:-webkit-fill-available] flex-col overflow-hidden"
            class=("pb-[calc(var(--spacing-tab-bar)+var(--spacing-safe-area-bottom))]", navigation)
            class=("pb-safe-area-bottom", terminal)
            class=(
                "in-[html[data-keyboard=open]]:pb-[calc(var(--kb)+var(--spacing-safe-area-bottom))]",
                terminal,
            )
        >
            {children()}
        </div>
    }
}
