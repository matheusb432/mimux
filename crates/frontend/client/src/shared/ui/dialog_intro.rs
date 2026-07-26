use leptos::prelude::*;

/// Renders a dialog's heading and description.
#[component]
pub fn DialogIntro(
    #[prop(into)] title: String,
    #[prop(into)] description: String,
) -> impl IntoView {
    view! {
        <h3 class="text-[15px] font-bold m-0 mb-1">{title}</h3>
        <p class="text-[12.5px] text-dim m-0 mb-3.5">{description}</p>
    }
}
