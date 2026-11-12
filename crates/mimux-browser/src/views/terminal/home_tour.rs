use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const HOME_TOUR: GuidedTour = GuidedTour::new("home", home_tour_steps);

pub(super) const PROFILE_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("home-profile");
use crate::views::details::details_project::PROJECT_ANCHOR;
pub(super) const CHOOSE_PROJECTS_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("home-choose-projects");
pub(super) const MANAGE_PROFILE_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("home-manage-profile");
pub(super) const MORE_PLACES_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("home-more-places");
pub(super) const GUIDE_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("home-guide");

fn home_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(PROFILE_ANCHOR),
            td_string!(locale, home_tour.profile_title),
            td_string!(locale, home_tour.profile_body),
        ),
        GuidedTourStep::new(
            Some(PROJECT_ANCHOR),
            td_string!(locale, home_tour.projects_title),
            td_string!(locale, home_tour.projects_body),
        ),
        GuidedTourStep::new(
            Some(crate::views::agents::agent_row::ANSWERS_ANCHOR),
            td_string!(locale, details_tour.answer_title),
            td_string!(locale, details_tour.answer_body),
        ),
        GuidedTourStep::new(
            Some(crate::views::details::app_item_row::ITEM_ANCHOR),
            td_string!(locale, details_tour.open_title),
            td_string!(locale, details_tour.open_body),
        ),
        GuidedTourStep::new(
            None,
            td_string!(locale, details.review_title),
            td_string!(locale, details.review_body),
        ),
        GuidedTourStep::new(
            Some(crate::views::details::details_app_buttons::APPS_ANCHOR),
            td_string!(locale, details_tour.apps_title),
            td_string!(locale, details_tour.apps_body),
        ),
        GuidedTourStep::new(
            Some(CHOOSE_PROJECTS_ANCHOR),
            td_string!(locale, home_tour.choose_title),
            td_string!(locale, home_tour.choose_body),
        ),
        GuidedTourStep::new(
            Some(MANAGE_PROFILE_ANCHOR),
            td_string!(locale, home_tour.manage_title),
            td_string!(locale, home_tour.manage_body),
        ),
        GuidedTourStep::new(
            Some(MORE_PLACES_ANCHOR),
            td_string!(locale, home_tour.more_title),
            td_string!(locale, home_tour.more_body),
        ),
        GuidedTourStep::new(
            Some(GUIDE_ANCHOR),
            td_string!(locale, home_tour.guides_title),
            td_string!(locale, home_tour.guides_body),
        ),
    ]
}
