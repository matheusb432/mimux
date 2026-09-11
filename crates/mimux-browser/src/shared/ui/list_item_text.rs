use leptos::prelude::*;

/// Selects the typography and overflow policy of [`ListItemText`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ListItemTextPresentation {
    /// Uses standard row label and detail typography.
    #[default]
    Standard,
    /// Truncates both lines in a dense list row.
    Truncated,
    /// Truncates both lines and renders the detail in monospace.
    MonospaceDetail,
    /// Uses the compact typography of a popover menu row.
    CompactMenu,
}

impl ListItemTextPresentation {
    #[inline]
    const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Truncated => "truncated",
            Self::MonospaceDetail => "monospace",
            Self::CompactMenu => "compact",
        }
    }
}

/// Styles a primary span followed by an optional detail span.
#[component]
pub fn ListItemText(
    children: Children,
    #[prop(optional)] presentation: ListItemTextPresentation,
) -> impl IntoView {
    view! {
        <span class="list-item-text" data-presentation=presentation.as_str()>
            {children()}
        </span>
    }
}
