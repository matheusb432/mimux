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

/// Renders compact inline status content.
#[component]
pub fn Badge(children: Children, #[prop(optional)] tone: BadgeTone) -> impl IntoView {
    let neutral = tone == BadgeTone::Neutral;
    let accent = tone == BadgeTone::Accent;
    let muted = tone == BadgeTone::Muted;

    view! {
        <span
            class="flex-none rounded-full border px-2 py-0.5 text-[10.5px] font-bold"
            class:border-line=neutral
            class:bg-bg=neutral
            class:text-faint=neutral
            class=("border-accent/30", accent)
            class=("bg-accent/15", accent)
            class:text-accent=accent
            class:border-transparent=muted
            class:bg-surface2=muted
            class:text-dim=muted
        >
            {children()}
        </span>
    }
}
