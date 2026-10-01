use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const CONNECTIONS_TOUR: GuidedTour =
    GuidedTour::new("connections", connections_tour_steps);

pub(super) const PAIR_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("connections-pair");
pub(super) const NETWORK_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("connections-network");
pub(super) const DEVICES_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("connections-devices");

fn connections_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(PAIR_ANCHOR),
            td_string!(locale, connections_tour.pair_title),
            td_string!(locale, connections_tour.pair_body),
        ),
        GuidedTourStep::new(
            Some(NETWORK_ANCHOR),
            td_string!(locale, connections_tour.network_title),
            td_string!(locale, connections_tour.network_body),
        ),
        GuidedTourStep::new(
            Some(DEVICES_ANCHOR),
            td_string!(locale, connections_tour.devices_title),
            td_string!(locale, connections_tour.devices_body),
        ),
    ]
}
