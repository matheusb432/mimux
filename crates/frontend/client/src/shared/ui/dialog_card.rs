use leptos::prelude::*;

/// Renders the bordered surface a confirmation or form dialog sits on.
#[component]
pub fn DialogCard(
    children: Children,
    #[prop(optional, into)] role: Option<String>,
    #[prop(optional)] aria_modal: bool,
    #[prop(optional, into)] aria_labelledby: Option<String>,
    #[prop(optional, into)] aria_describedby: Option<String>,
) -> impl IntoView {
    view! {
        <div
            class="w-full max-w-[320px] bg-surface border border-line rounded-[14px] p-[18px] shadow-[0_20px_48px_rgba(0,0,0,0.4)]"
            role=role
            aria-modal=aria_modal.then_some("true")
            aria-labelledby=aria_labelledby
            aria-describedby=aria_describedby
        >
            {children()}
        </div>
    }
}
