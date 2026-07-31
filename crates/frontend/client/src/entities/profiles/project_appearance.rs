use leptos::prelude::*;
use models::{ProjectAppearance, ProjectColor, ProjectIcon};

use super::project_icon_catalog::PROJECT_ICON_OPTIONS;
use crate::shared::ui::LucideIcon;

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
    view! {
        <span
            class="grid place-items-center rounded-[10px] bg-surface2"
            data-project-icon=icon_id
            data-project-color=color.as_str()
            style=format!(
                "width:{}px;height:{}px;color:{color_css}",
                size.saturating_add(18),
                size.saturating_add(18),
            )
            aria-hidden="true"
        >
            <LucideIcon icon=project_icon_data(&icon) size=size />
        </span>
    }
}
