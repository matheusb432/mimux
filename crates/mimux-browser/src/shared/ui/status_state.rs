use leptos::prelude::*;

use super::loading_ping::LoadingPing;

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

/// Renders a delayed loading ping or a centered status message with optional detail and actions.
#[component]
pub fn StatusState(
    #[prop(into)] message: String,
    #[prop(optional_no_strip)] detail: Option<String>,
    #[prop(optional_no_strip)] action: Option<Children>,
    #[prop(optional)] variant: StatusStateVariant,
) -> impl IntoView {
    if variant == StatusStateVariant::Loading {
        return view! { <LoadingPing label=message class="flex justify-center p-6" /> }.into_any();
    }
    let error = variant == StatusStateVariant::Error;
    let (role, aria_live) = match variant {
        StatusStateVariant::Error => (Some("alert"), Some("assertive")),
        StatusStateVariant::Loading | StatusStateVariant::Empty | StatusStateVariant::Neutral => {
            (Some("status"), Some("polite"))
        }
    };

    view! {
        <div class="ui-status-state" role=role aria-live=aria_live>
            <p class:text-danger=error class:text-faint=!error>
                {message}
            </p>
            {detail.map(|detail| view! { <p class="mt-1.5 text-xs text-faint">{detail}</p> })}
            {action.map(|action| view! { <div class="mx-auto mt-3 w-fit">{action()}</div> })}
        </div>
    }
    .into_any()
}
