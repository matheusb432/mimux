use leptos::prelude::*;

/// Selects the semantic state announced by [`StatusState`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum StatusStateVariant {
    /// Announces that content is being loaded.
    Loading,
    /// Announces a recoverable failure.
    Error,
    /// Announces that the current query has no content.
    Empty,
    /// Presents neutral unavailable or informational content.
    #[default]
    Neutral,
}

/// Renders a centered status message with optional detail and action content.
#[component]
pub fn StatusState(
    #[prop(into)] message: String,
    #[prop(optional_no_strip)] detail: Option<String>,
    #[prop(optional_no_strip)] action: Option<Children>,
    #[prop(optional)] variant: StatusStateVariant,
) -> impl IntoView {
    let error = variant == StatusStateVariant::Error;
    let (role, aria_live) = match variant {
        StatusStateVariant::Error => (Some("alert"), Some("assertive")),
        StatusStateVariant::Loading | StatusStateVariant::Empty | StatusStateVariant::Neutral => {
            (Some("status"), Some("polite"))
        }
    };

    view! {
        <div class="px-3 py-10 text-center text-[13px]" role=role aria-live=aria_live>
            <p class:text-danger=error class:text-faint=!error>
                {message}
            </p>
            {detail.map(|detail| view! { <p class="mt-1.5 text-[11.5px] text-faint">{detail}</p> })}
            {action.map(|action| view! { <div class="mx-auto mt-3 w-fit">{action()}</div> })}
        </div>
    }
}
