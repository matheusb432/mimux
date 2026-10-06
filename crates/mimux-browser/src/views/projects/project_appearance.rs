use leptos::prelude::*;
use mimux_models::{ProjectAppearance, ProjectIcon};
use mimux_ui_contracts::test_ids;

use crate::{
    shared::ui::{
        icon_tile::{IconTile, IconTileSize, IconTileTone},
        lucide_icon::LucideIcon,
    },
    views::projects::project_icon_catalog::project_icon_option,
};

/// Selects the visual footprint of a [`ProjectAppearanceMark`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ProjectAppearanceMarkPresentation {
    /// Places the project icon on its standard raised tile.
    #[default]
    Tile,
    /// Renders only the colored icon for compact chrome.
    Bare,
}

#[must_use]
pub fn project_icon_label(icon: &ProjectIcon) -> Option<&'static str> {
    project_icon_option(icon.as_str()).map(|option| option.label)
}

#[must_use]
pub fn project_icon_data(icon: &ProjectIcon) -> icondata::Icon {
    project_icon_option(icon.as_str()).map_or(icondata::LuCircleHelp, |option| option.data)
}

#[component]
pub fn ProjectAppearanceMark(
    #[prop(into)] appearance: Signal<ProjectAppearance>,
    #[prop(default = 20)] size: u8,
    #[prop(optional)] presentation: ProjectAppearanceMarkPresentation,
) -> impl IntoView {
    let icon = Memo::new(move |_| appearance.with(|appearance| appearance.icon().clone()));
    let test_id = move || {
        appearance.with(|appearance| {
            test_ids::project_appearance_mark(
                appearance.icon().as_str(),
                &appearance.color().to_string(),
            )
        })
    };
    let color_css = move || appearance.with(|appearance| appearance.color().to_string());
    let tile_size = if size <= 16 {
        IconTileSize::Compact
    } else {
        IconTileSize::Standard
    };
    view! {
        <span data-testid=test_id aria-hidden="true">
            {match presentation {
                ProjectAppearanceMarkPresentation::Tile => {
                    view! {
                        <IconTile size=tile_size tone=IconTileTone::Neutral>
                            <span class="project-appearance-glyph" style:color=color_css>
                                {move || {
                                    view! {
                                        <LucideIcon icon=project_icon_data(&icon.get()) size=size />
                                    }
                                }}
                            </span>
                        </IconTile>
                    }
                        .into_any()
                }
                ProjectAppearanceMarkPresentation::Bare => {
                    view! {
                        <span class="project-appearance-icon" style:color=color_css>
                            {move || {
                                view! {
                                    <LucideIcon icon=project_icon_data(&icon.get()) size=size />
                                }
                            }}
                        </span>
                    }
                        .into_any()
                }
            }}
        </span>
    }
}
