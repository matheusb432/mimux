use leptos_i18n::td_string;
use mimux_i18n::Locale;

use super::{
    app_item_row::ITEM_ANCHOR, details_app_buttons::APPS_ANCHOR, details_project::PROJECT_ANCHOR,
};
use crate::{
    shared::ui::guided_tour::{GuidedTour, GuidedTourStep},
    views::agents::agent_row::{ANSWERS_ANCHOR, NEEDS_OWNER_ANCHOR},
};

pub(super) const DETAILS_TOUR: GuidedTour = GuidedTour::new("details", details_tour_steps);

fn details_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(PROJECT_ANCHOR),
            td_string!(locale, details_tour.projects_title),
            td_string!(locale, details_tour.projects_body),
        ),
        GuidedTourStep::new(
            Some(NEEDS_OWNER_ANCHOR),
            td_string!(locale, details_tour.needs_owner_title),
            td_string!(locale, details_tour.needs_owner_body),
        ),
        GuidedTourStep::new(
            Some(ANSWERS_ANCHOR),
            td_string!(locale, details_tour.answer_title),
            td_string!(locale, details_tour.answer_body),
        ),
        GuidedTourStep::new(
            Some(ITEM_ANCHOR),
            td_string!(locale, details_tour.open_title),
            td_string!(locale, details_tour.open_body),
        ),
        GuidedTourStep::new(
            Some(APPS_ANCHOR),
            td_string!(locale, details_tour.apps_title),
            td_string!(locale, details_tour.apps_body),
        ),
    ]
}
