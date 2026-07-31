use leptos::prelude::*;

/// Renders a dialog's heading and description.
#[component]
pub fn DialogIntro(
    #[prop(into)] title: String,
    #[prop(into)] description: String,
    #[prop(optional, into)] title_id: Option<String>,
    #[prop(optional, into)] description_id: Option<String>,
) -> impl IntoView {
    view! {
        <h3 id=title_id class="text-[15px] font-bold m-0 mb-1">
            {title}
        </h3>
        <p id=description_id class="text-[12.5px] text-dim m-0 mb-3.5">
            {description}
        </p>
    }
}
