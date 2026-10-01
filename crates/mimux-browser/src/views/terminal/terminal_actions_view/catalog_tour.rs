use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const ACTION_CATALOG_TOUR: GuidedTour =
    GuidedTour::new("shared-action-catalog", action_catalog_tour_steps);

pub(super) const SEARCH_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("shared-action-search");
pub(super) const CREATE_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("shared-action-create");
pub(super) const LIST_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("shared-action-list");

fn action_catalog_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(LIST_ANCHOR),
            td_string!(locale, shared_action_catalog_tour.list_title),
            td_string!(locale, shared_action_catalog_tour.list_body),
        ),
        GuidedTourStep::new(
            Some(SEARCH_ANCHOR),
            td_string!(locale, shared_action_catalog_tour.search_title),
            td_string!(locale, shared_action_catalog_tour.search_body),
        ),
        GuidedTourStep::new(
            Some(CREATE_ANCHOR),
            td_string!(locale, shared_action_catalog_tour.create_title),
            td_string!(locale, shared_action_catalog_tour.create_body),
        ),
    ]
}
