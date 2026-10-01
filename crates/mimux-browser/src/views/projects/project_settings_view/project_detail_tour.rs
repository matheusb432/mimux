use leptos_i18n::td_string;
use mimux_i18n::Locale;

use super::project_form;
use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(crate) const PROJECT_DETAIL_TOUR: GuidedTour =
    GuidedTour::new("project-detail", project_detail_tour_steps);

pub(super) const SECTIONS_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("project-detail-sections");
pub(super) const SAVE_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("project-detail-save");
pub(super) const AVAILABILITY_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("project-detail-availability");
pub(super) const DELETE_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("project-detail-delete");

fn project_detail_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(SECTIONS_ANCHOR),
            td_string!(locale, project_detail_tour.sections_title),
            td_string!(locale, project_detail_tour.sections_body),
        ),
        GuidedTourStep::new(
            Some(project_form::DIRECTORY_TOUR_ANCHOR),
            td_string!(locale, project_detail_tour.directory_title),
            td_string!(locale, project_detail_tour.directory_body),
        ),
        GuidedTourStep::new(
            Some(project_form::ADVANCED_TOUR_ANCHOR),
            td_string!(locale, project_detail_tour.advanced_title),
            td_string!(locale, project_detail_tour.advanced_body),
        ),
        GuidedTourStep::new(
            Some(SAVE_ANCHOR),
            td_string!(locale, project_detail_tour.save_title),
            td_string!(locale, project_detail_tour.save_body),
        ),
        GuidedTourStep::new(
            Some(AVAILABILITY_ANCHOR),
            td_string!(locale, project_detail_tour.availability_title),
            td_string!(locale, project_detail_tour.availability_body),
        ),
        GuidedTourStep::new(
            Some(DELETE_ANCHOR),
            td_string!(locale, project_detail_tour.delete_title),
            td_string!(locale, project_detail_tour.delete_body),
        ),
    ]
}
