use leptos::prelude::*;
use mimux_models::profiles::appearance::{ProfileAppearance, ProfileIcon};
use mimux_ui_contracts::test_ids;

use crate::{
    shared::ui::lucide_icon::LucideIcon,
    views::projects::project_icon_catalog::{PROJECT_ICON_OPTIONS, ProjectIconOption},
};

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(crate) enum ProfileAppearancePresentation {
    #[default]
    Framed,
    Glyph,
}

#[component]
pub(crate) fn ProfileAppearanceMark(
    appearance: ProfileAppearance,
    #[prop(optional)] presentation: ProfileAppearancePresentation,
) -> impl IntoView {
    let color = appearance.color().rgb().to_string();
    let icon = profile_icon_option(appearance.icon()).data;
    view! {
        <span
            class:profile-appearance-mark=presentation == ProfileAppearancePresentation::Framed
            class:profile-appearance-glyph=presentation == ProfileAppearancePresentation::Glyph
            style=format!("color:{color};border-color:{color}")
            data-testid=test_ids::profile_appearance_mark(appearance.icon().as_str(), &color)
            aria-hidden="true"
        >
            <LucideIcon icon size=24 />
        </span>
    }
}

// The validated index and renderer are expanded from the same ordered catalog.
pub(crate) fn profile_icon_option(icon: ProfileIcon) -> &'static ProjectIconOption {
    &PROJECT_ICON_OPTIONS[icon.catalog_index()]
}
