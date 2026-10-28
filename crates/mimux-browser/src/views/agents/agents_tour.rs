use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const AGENTS_TOUR: GuidedTour = GuidedTour::new("agents", agents_tour_steps);

pub(super) const NEEDS_OWNER_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("agents-needs-owner");
pub(super) const ANSWERS_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("agents-answers");
pub(super) const ROW_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("agents-row");

fn agents_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(NEEDS_OWNER_ANCHOR),
            td_string!(locale, agents_tour.needs_owner_title),
            td_string!(locale, agents_tour.needs_owner_body),
        ),
        GuidedTourStep::new(
            Some(ANSWERS_ANCHOR),
            td_string!(locale, agents_tour.answer_title),
            td_string!(locale, agents_tour.answer_body),
        ),
        GuidedTourStep::new(
            Some(ROW_ANCHOR),
            td_string!(locale, agents_tour.open_title),
            td_string!(locale, agents_tour.open_body),
        ),
    ]
}
