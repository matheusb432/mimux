use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(crate) const FILES_TOUR: GuidedTour = GuidedTour::new("files", files_tour_steps);

pub(super) const BREADCRUMBS_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("files-breadcrumbs");
pub(super) const LISTING_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("files-listing");
pub(super) const SEARCH_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("files-search");
pub(super) const UPLOAD_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("files-upload");
pub(super) const OPTIONS_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("files-options");

fn files_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(BREADCRUMBS_ANCHOR),
            td_string!(locale, files_tour.path_title),
            td_string!(locale, files_tour.path_body),
        ),
        GuidedTourStep::new(
            Some(LISTING_ANCHOR),
            td_string!(locale, files_tour.listing_title),
            td_string!(locale, files_tour.listing_body),
        ),
        GuidedTourStep::new(
            Some(SEARCH_ANCHOR),
            td_string!(locale, files_tour.search_title),
            td_string!(locale, files_tour.search_body),
        ),
        GuidedTourStep::new(
            Some(UPLOAD_ANCHOR),
            td_string!(locale, files_tour.upload_title),
            td_string!(locale, files_tour.upload_body),
        ),
        GuidedTourStep::new(
            Some(OPTIONS_ANCHOR),
            td_string!(locale, files_tour.options_title),
            td_string!(locale, files_tour.options_body),
        ),
    ]
}
