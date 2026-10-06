use leptos::prelude::*;

/// Groups compact floating actions on a raised application surface.
#[component]
pub fn FloatingToolbar(children: Children) -> impl IntoView {
    view! { <div class="ui-floating-toolbar">{children()}</div> }
}
