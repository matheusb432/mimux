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

/// Styles a primary span followed by an optional detail span.
#[component]
pub fn ListItemText(
    children: Children,
    #[prop(optional)] presentation: ListItemTextPresentation,
) -> impl IntoView {
    let standard = presentation == ListItemTextPresentation::Standard;
    let truncated = presentation == ListItemTextPresentation::Truncated;
    let monospace_detail = presentation == ListItemTextPresentation::MonospaceDetail;
    let compact_menu = presentation == ListItemTextPresentation::CompactMenu;

    view! {
        <span
            class="min-w-0 flex-1 [&>span:first-child]:block [&>span:first-child]:truncate [&>span:first-child]:font-semibold [&>span:nth-child(2)]:mt-0.5 [&>span:nth-child(2)]:block [&>span:nth-child(2)]:text-faint"
            class=("[&>span:first-child]:text-sm", standard || compact_menu)
            class=("[&>span:first-child]:text-[13.5px]", truncated || monospace_detail)
            class=("[&>span:first-child]:tracking-[-0.01em]", truncated)
            class=("[&>span:nth-child(2)]:truncate", truncated || monospace_detail || compact_menu)
            class=("[&>span:nth-child(2)]:text-xs", standard)
            class=("[&>span:nth-child(2)]:text-[11.5px]", truncated)
            class=("[&>span:nth-child(2)]:font-mono", monospace_detail)
            class=("[&>span:nth-child(2)]:text-[11px]", monospace_detail || compact_menu)
        >
            {children()}
        </span>
    }
}
