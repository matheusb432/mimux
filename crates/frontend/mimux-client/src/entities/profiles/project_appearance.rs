use leptos::prelude::*;
use mimux_models::{ProjectAppearance, ProjectColor, ProjectIcon};
use mimux_ui_contracts::test_ids;

use super::project_icon_catalog::PROJECT_ICON_OPTIONS;
use crate::shared::ui::{
    icon_tile::{IconTile, IconTileSize, IconTileTone},
    lucide_icon::LucideIcon,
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ProjectColorOption {
    pub color: ProjectColor,
    pub name: ProjectColorName,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ProjectColorName {
    MimuxOrange,
    Pink,
    Red,
    Amber,
    Lime,
    Green,
    Teal,
    Cyan,
    Blue,
    Violet,
}

pub(crate) const PROJECT_COLOR_OPTIONS: [ProjectColorOption; 10] = [
    ProjectColorOption {
        color: ProjectColor::from_rgb(0xf4, 0x77, 0x00),
        name: ProjectColorName::MimuxOrange,
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0xef, 0x72, 0xa8),
        name: ProjectColorName::Pink,
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0xef, 0x62, 0x5c),
        name: ProjectColorName::Red,
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0xe6, 0xa2, 0x3c),
        name: ProjectColorName::Amber,
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0x9a, 0xc5, 0x3f),
        name: ProjectColorName::Lime,
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0x49, 0xae, 0x68),
        name: ProjectColorName::Green,
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0x39, 0xa8, 0x9f),
        name: ProjectColorName::Teal,
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0x47, 0xb7, 0xcf),
        name: ProjectColorName::Cyan,
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0x62, 0x8e, 0xe8),
        name: ProjectColorName::Blue,
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0x9a, 0x7b, 0xe8),
        name: ProjectColorName::Violet,
    },
];

#[must_use]
pub fn project_icon_label(icon: &ProjectIcon) -> Option<&'static str> {
    PROJECT_ICON_OPTIONS
        .iter()
        .find(|option| option.id == icon.as_str())
        .map(|option| option.label)
}

fn project_color_css(color: ProjectColor) -> String {
    color.to_string()
}

/// Renders a compact project-color sample and label.
#[component]
pub fn ProjectColorSample(color: ProjectColor, #[prop(into)] label: String) -> impl IntoView {
    view! {
        <span
            class="h-5 w-5 rounded-full border-2 border-text/30"
            style=("background-color", project_color_css(color))
            aria-hidden="true"
        ></span>
        <span class="max-w-full truncate px-1 text-xs font-semibold text-dim">{label}</span>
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
    #[prop(optional)] presentation: ProjectAppearanceMarkPresentation,
) -> impl IntoView {
    let (icon, color) = appearance.into_parts();
    let icon_id = icon.as_str().to_owned();
    let color_css = project_color_css(color);
    let tile_size = if size <= 16 {
        IconTileSize::Compact
    } else {
        IconTileSize::Standard
    };
    let icon = StoredValue::new(icon);
    view! {
        <span
            data-testid=test_ids::PROJECT_APPEARANCE_MARK.value()
            data-project-icon=icon_id
            data-project-color=color.to_string()
            aria-hidden="true"
        >
            {match presentation {
                ProjectAppearanceMarkPresentation::Tile => {
                    view! {
                        <IconTile size=tile_size tone=IconTileTone::Neutral>
                            <span class="contents" style=format!("color:{color_css}")>
                                <LucideIcon icon=project_icon_data(&icon.get_value()) size=size />
                            </span>
                        </IconTile>
                    }
                        .into_any()
                }
                ProjectAppearanceMarkPresentation::Bare => {
                    view! {
                        <span
                            class="grid shrink-0 place-items-center"
                            style=format!("color:{color_css}")
                        >
                            <LucideIcon icon=project_icon_data(&icon.get_value()) size=size />
                        </span>
                    }
                        .into_any()
                }
            }}
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_options_preserve_the_existing_visual_palette() {
        assert_eq!(
            PROJECT_COLOR_OPTIONS
                .iter()
                .map(|option| (option.color.to_string(), option.name))
                .collect::<Vec<_>>(),
            [
                ("#f47700".into(), ProjectColorName::MimuxOrange),
                ("#ef72a8".into(), ProjectColorName::Pink),
                ("#ef625c".into(), ProjectColorName::Red),
                ("#e6a23c".into(), ProjectColorName::Amber),
                ("#9ac53f".into(), ProjectColorName::Lime),
                ("#49ae68".into(), ProjectColorName::Green),
                ("#39a89f".into(), ProjectColorName::Teal),
                ("#47b7cf".into(), ProjectColorName::Cyan),
                ("#628ee8".into(), ProjectColorName::Blue),
                ("#9a7be8".into(), ProjectColorName::Violet),
            ]
        );
    }
}
