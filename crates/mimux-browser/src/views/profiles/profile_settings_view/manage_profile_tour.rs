use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const MANAGE_PROFILE_TOUR: GuidedTour =
    GuidedTour::new("manage-profile", manage_profile_tour_steps);

pub(super) const LAYOUT_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("manage-profile-layout");
pub(super) const PROJECTS_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("manage-profile-projects");
pub(super) const SAVE_PROJECTS_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("manage-profile-save-projects");
pub(super) const APPEARANCE_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("manage-profile-appearance");
pub(super) const DETAILS_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("manage-profile-details");

fn manage_profile_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(LAYOUT_ANCHOR),
            td_string!(locale, manage_profile_tour.layout_title),
            td_string!(locale, manage_profile_tour.layout_body),
        ),
        GuidedTourStep::new(
            Some(PROJECTS_ANCHOR),
            td_string!(locale, manage_profile_tour.projects_title),
            td_string!(locale, manage_profile_tour.projects_body),
        ),
        GuidedTourStep::new(
            Some(SAVE_PROJECTS_ANCHOR),
            td_string!(locale, manage_profile_tour.save_title),
            td_string!(locale, manage_profile_tour.save_body),
        ),
        GuidedTourStep::new(
            Some(APPEARANCE_ANCHOR),
            td_string!(locale, manage_profile_tour.appearance_title),
            td_string!(locale, manage_profile_tour.appearance_body),
        ),
        GuidedTourStep::new(
            Some(DETAILS_ANCHOR),
            td_string!(locale, manage_profile_tour.details_title),
            td_string!(locale, manage_profile_tour.details_body),
        ),
    ]
}
