use leptos_i18n::td_string;
use mimux_i18n::Locale;

use super::project_form;
use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourStep};

pub(super) const PROJECT_CREATE_TOUR: GuidedTour =
    GuidedTour::new("project-create", project_create_tour_steps);

fn project_create_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(project_form::DIRECTORY_TOUR_ANCHOR),
            td_string!(locale, project_create_tour.directory_title),
            td_string!(locale, project_create_tour.directory_body),
        ),
        GuidedTourStep::new(
            Some(project_form::DISPLAY_NAME_TOUR_ANCHOR),
            td_string!(locale, project_create_tour.name_title),
            td_string!(locale, project_create_tour.name_body),
        ),
        GuidedTourStep::new(
            Some(project_form::ADVANCED_TOUR_ANCHOR),
            td_string!(locale, project_create_tour.advanced_title),
            td_string!(locale, project_create_tour.advanced_body),
        ),
        GuidedTourStep::new(
            Some(project_form::CREATE_TOUR_ANCHOR),
            td_string!(locale, project_create_tour.create_title),
            td_string!(locale, project_create_tour.create_body),
        ),
    ]
}
