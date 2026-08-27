use leptos::prelude::*;

/// Selects the footprint of an [`IconTile`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum IconTileSize {
    /// Uses a compact icon footprint for dense lists.
    Compact,
    /// Uses the standard list-row icon footprint.
    #[default]
    Standard,
}

/// Selects the semantic color of an [`IconTile`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum IconTileTone {
    /// Highlights the icon with the application accent.
    #[default]
    Accent,
    /// Uses the normal text color on a raised surface.
    Neutral,
}

/// Renders an icon on a consistently sized raised tile.
#[component]
pub fn IconTile(
    children: Children,
    #[prop(optional)] size: IconTileSize,
    #[prop(optional)] tone: IconTileTone,
) -> impl IntoView {
    let compact = size == IconTileSize::Compact;
    let standard = size == IconTileSize::Standard;
    let accent = tone == IconTileTone::Accent;
    let neutral = tone == IconTileTone::Neutral;

    view! {
        <span
            class="grid shrink-0 place-items-center bg-surface2"
            class:h-9=compact
            class:w-9=compact
            class:rounded-lg=compact
            class:h-10=standard
            class:w-10=standard
            class:rounded-xl=standard
            class:text-accent=accent
            class:text-text=neutral
            aria-hidden="true"
        >
            {children()}
        </span>
    }
}
