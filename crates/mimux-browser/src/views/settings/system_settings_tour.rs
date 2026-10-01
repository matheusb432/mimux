use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const SYSTEM_SETTINGS_TOUR: GuidedTour =
    GuidedTour::new("system-settings", system_settings_tour_steps);

pub(super) const DEVICE_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("system-settings-device");
pub(super) const WORKSPACE_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("system-settings-workspace");
pub(super) const NOTIFICATIONS_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("system-settings-notifications");
pub(super) const COMPUTER_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("system-settings-computer");
pub(super) const SHELL_LIFECYCLE_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("system-settings-shell-lifecycle");

fn system_settings_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(DEVICE_ANCHOR),
            td_string!(locale, system_settings_tour.device_title),
            td_string!(locale, system_settings_tour.device_body),
        ),
        GuidedTourStep::new(
            Some(WORKSPACE_ANCHOR),
            td_string!(locale, system_settings_tour.workspace_title),
            td_string!(locale, system_settings_tour.workspace_body),
        ),
        GuidedTourStep::new(
            Some(NOTIFICATIONS_ANCHOR),
            td_string!(locale, system_settings_tour.notifications_title),
            td_string!(locale, system_settings_tour.notifications_body),
        ),
        GuidedTourStep::new(
            Some(COMPUTER_ANCHOR),
            td_string!(locale, system_settings_tour.computer_title),
            td_string!(locale, system_settings_tour.computer_body),
        ),
        GuidedTourStep::new(
            Some(SHELL_LIFECYCLE_ANCHOR),
            td_string!(locale, system_settings_tour.shell_title),
            td_string!(locale, system_settings_tour.shell_body),
        ),
    ]
}
