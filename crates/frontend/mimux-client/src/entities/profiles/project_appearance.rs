use leptos::prelude::*;
use mimux_models::{ProjectAppearance, ProjectColor, ProjectIcon};
use mimux_ui_contracts::test_ids;

use super::project_icon_catalog::PROJECT_ICON_OPTIONS;
use crate::shared::ui::{IconTile, IconTileSize, IconTileTone, LucideIcon};

#[must_use]
pub fn project_icon_label(icon: &ProjectIcon) -> &'static str {
    PROJECT_ICON_OPTIONS
        .iter()
        .find(|option| option.id == icon.as_str())
        .map_or("Custom icon", |option| option.label)
}

#[must_use]
pub const fn project_color_label(color: ProjectColor) -> &'static str {
    match color {
        ProjectColor::Orange => "Mimux orange",
        ProjectColor::Pink => "Pink",
        ProjectColor::Red => "Red",
        ProjectColor::Amber => "Amber",
        ProjectColor::Lime => "Lime",
        ProjectColor::Green => "Green",
        ProjectColor::Teal => "Teal",
        ProjectColor::Cyan => "Cyan",
        ProjectColor::Blue => "Blue",
        ProjectColor::Violet => "Violet",
    }
}

#[must_use]
pub const fn project_color_css(color: ProjectColor) -> &'static str {
    match color {
        ProjectColor::Orange => "#f47700",
        ProjectColor::Pink => "#ef72a8",
        ProjectColor::Red => "#ef625c",
        ProjectColor::Amber => "#e6a23c",
        ProjectColor::Lime => "#9ac53f",
        ProjectColor::Green => "#49ae68",
        ProjectColor::Teal => "#39a89f",
        ProjectColor::Cyan => "#47b7cf",
        ProjectColor::Blue => "#628ee8",
        ProjectColor::Violet => "#9a7be8",
    }
}

#[must_use]
pub fn project_icon_data(icon: &ProjectIcon) -> icondata::Icon {
    PROJECT_ICON_OPTIONS
        .iter()
        .find(|option| option.id == icon.as_str())
        .map_or(icondata::LuCircleHelp, |option| option.data)
}

#[component]
pub fn ProjectAppearanceMark(
    appearance: ProjectAppearance,
    #[prop(default = 20)] size: u8,
) -> impl IntoView {
    let (icon, color) = appearance.into_parts();
    let icon_id = icon.as_str().to_owned();
    let color_css = project_color_css(color);
    let tile_size = if size <= 16 {
        IconTileSize::Compact
    } else {
        IconTileSize::Standard
    };
    view! {
        <span
            data-testid=test_ids::PROJECT_APPEARANCE_MARK.value()
            data-project-icon=icon_id
            data-project-color=color.as_str()
            aria-hidden="true"
        >
            <IconTile size=tile_size tone=IconTileTone::Neutral>
                <span class="contents" style=format!("color:{color_css}")>
                    <LucideIcon icon=project_icon_data(&icon) size=size />
                </span>
            </IconTile>
        </span>
    }
}
