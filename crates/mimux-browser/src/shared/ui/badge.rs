use leptos::prelude::*;

/// Selects the semantic emphasis of a [`Badge`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum BadgeTone {
    /// Presents status without drawing attention from the row label.
    #[default]
    Neutral,
    /// Highlights the current or selected status.
    Accent,
    /// Presents low-emphasis metadata.
    Muted,
}

impl BadgeTone {
    #[inline]
    const fn as_str(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Accent => "accent",
            Self::Muted => "muted",
        }
    }
}

/// Renders compact inline status content.
#[component]
pub fn Badge(children: Children, #[prop(optional)] tone: BadgeTone) -> impl IntoView {
    view! {
        <span class="ui-badge" data-tone=tone.as_str()>
            {children()}
        </span>
    }
}
