use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const APPLICATION_SETTINGS_TOUR: GuidedTour =
    GuidedTour::new("application-settings", application_settings_tour_steps);

pub(super) const CONNECTIONS_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("application-settings-connections");
pub(super) const SYSTEM_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("application-settings-system");
pub(super) const TERMINAL_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("application-settings-terminal");

fn application_settings_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(CONNECTIONS_ANCHOR),
            td_string!(locale, application_settings_tour.connections_title),
            td_string!(locale, application_settings_tour.connections_body),
        ),
        GuidedTourStep::new(
            Some(SYSTEM_ANCHOR),
            td_string!(locale, application_settings_tour.system_title),
            td_string!(locale, application_settings_tour.system_body),
        ),
        GuidedTourStep::new(
            Some(TERMINAL_ANCHOR),
            td_string!(locale, application_settings_tour.terminal_title),
            td_string!(locale, application_settings_tour.terminal_body),
        ),
    ]
}
