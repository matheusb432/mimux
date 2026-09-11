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

impl IconTileSize {
    #[inline]
    const fn as_str(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Standard => "standard",
        }
    }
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

impl IconTileTone {
    #[inline]
    const fn as_str(self) -> &'static str {
        match self {
            Self::Accent => "accent",
            Self::Neutral => "neutral",
        }
    }
}

/// Renders an icon on a consistently sized raised tile.
#[component]
pub fn IconTile(
    children: Children,
    #[prop(optional)] size: IconTileSize,
    #[prop(optional)] tone: IconTileTone,
) -> impl IntoView {
    view! {
        <span class="icon-tile" data-size=size.as_str() data-tone=tone.as_str() aria-hidden="true">
            {children()}
        </span>
    }
}
