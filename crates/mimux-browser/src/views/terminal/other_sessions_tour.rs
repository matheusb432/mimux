use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const OTHER_SESSIONS_TOUR: GuidedTour =
    GuidedTour::new("other-sessions", other_sessions_tour_steps);

pub(super) const LIST_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("other-sessions-list");
pub(super) const SESSION_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("other-sessions-session");

fn other_sessions_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(LIST_ANCHOR),
            td_string!(locale, other_sessions_tour.list_title),
            td_string!(locale, other_sessions_tour.list_body),
        ),
        GuidedTourStep::new(
            Some(SESSION_ANCHOR),
            td_string!(locale, other_sessions_tour.open_title),
            td_string!(locale, other_sessions_tour.open_body),
        ),
        GuidedTourStep::new(
            None,
            td_string!(locale, other_sessions_tour.claim_title),
            td_string!(locale, other_sessions_tour.claim_body),
        ),
    ]
}
