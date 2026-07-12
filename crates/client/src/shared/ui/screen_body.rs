use leptos::prelude::*;

/// The scrollable content region of a screen (below the app bar).
#[component]
pub fn ScreenBody(
    children: Children,
    #[prop(optional, into)] class: Option<String>,
) -> impl IntoView {
    let class = class.unwrap_or_else(|| {
        "flex-1 overflow-auto min-h-0 flex flex-col pt-1.5 px-3 pb-3.5 [&>*]:shrink-0".to_string()
    });

    view! { <div class=class>{children()}</div> }
}
