use leptos::prelude::*;
use mimux_models::{ProjectAppearance, ProjectColor, ProjectIcon};
use mimux_ui_contracts::test_ids;

use super::project_icon_catalog::PROJECT_ICON_OPTIONS;
use crate::shared::ui::{IconTile, IconTileSize, IconTileTone, LucideIcon};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ProjectColorOption {
    pub color: ProjectColor,
    pub label: &'static str,
}

pub(crate) const PROJECT_COLOR_OPTIONS: [ProjectColorOption; 10] = [
    ProjectColorOption {
        color: ProjectColor::from_rgb(0xf4, 0x77, 0x00),
        label: "Mimux orange",
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0xef, 0x72, 0xa8),
        label: "Pink",
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0xef, 0x62, 0x5c),
        label: "Red",
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0xe6, 0xa2, 0x3c),
        label: "Amber",
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0x9a, 0xc5, 0x3f),
        label: "Lime",
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0x49, 0xae, 0x68),
        label: "Green",
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0x39, 0xa8, 0x9f),
        label: "Teal",
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0x47, 0xb7, 0xcf),
        label: "Cyan",
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0x62, 0x8e, 0xe8),
        label: "Blue",
    },
    ProjectColorOption {
        color: ProjectColor::from_rgb(0x9a, 0x7b, 0xe8),
        label: "Violet",
    },
];

#[must_use]
pub fn project_icon_label(icon: &ProjectIcon) -> &'static str {
    PROJECT_ICON_OPTIONS
        .iter()
        .find(|option| option.id == icon.as_str())
        .map_or("Custom icon", |option| option.label)
}

#[must_use]
pub fn project_color_css(color: ProjectColor) -> String {
    color.to_string()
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
            data-project-color=color.to_string()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_options_preserve_the_existing_visual_palette() {
        assert_eq!(
            PROJECT_COLOR_OPTIONS
                .iter()
                .map(|option| (option.color.to_string(), option.label))
                .collect::<Vec<_>>(),
            [
                ("#f47700".into(), "Mimux orange"),
                ("#ef72a8".into(), "Pink"),
                ("#ef625c".into(), "Red"),
                ("#e6a23c".into(), "Amber"),
                ("#9ac53f".into(), "Lime"),
                ("#49ae68".into(), "Green"),
                ("#39a89f".into(), "Teal"),
                ("#47b7cf".into(), "Cyan"),
                ("#628ee8".into(), "Blue"),
                ("#9a7be8".into(), "Violet"),
            ]
        );
    }
}
