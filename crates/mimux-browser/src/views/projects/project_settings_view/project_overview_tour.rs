use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const PROJECT_OVERVIEW_TOUR: GuidedTour =
    GuidedTour::new("project-overview", project_overview_tour_steps);

pub(super) const SEARCH_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("project-overview-search");
pub(super) const CREATE_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("project-overview-create");
pub(super) const ACTIVE_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("project-overview-active");
pub(super) const PAUSED_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("project-overview-paused");

fn project_overview_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(SEARCH_ANCHOR),
            td_string!(locale, project_overview_tour.search_title),
            td_string!(locale, project_overview_tour.search_body),
        ),
        GuidedTourStep::new(
            Some(CREATE_ANCHOR),
            td_string!(locale, project_overview_tour.create_title),
            td_string!(locale, project_overview_tour.create_body),
        ),
        GuidedTourStep::new(
            Some(ACTIVE_ANCHOR),
            td_string!(locale, project_overview_tour.active_title),
            td_string!(locale, project_overview_tour.active_body),
        ),
        GuidedTourStep::new(
            Some(PAUSED_ANCHOR),
            td_string!(locale, project_overview_tour.paused_title),
            td_string!(locale, project_overview_tour.paused_body),
        ),
    ]
}
