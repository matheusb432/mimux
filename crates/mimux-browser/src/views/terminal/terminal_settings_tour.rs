use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const TERMINAL_SETTINGS_TOUR: GuidedTour =
    GuidedTour::new("terminal-settings", terminal_settings_tour_steps);

pub(super) const FONT_SIZE_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("terminal-settings-font-size");
pub(super) const PREVIEW_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("terminal-settings-preview");
pub(super) const THEME_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("terminal-settings-theme");

fn terminal_settings_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(FONT_SIZE_ANCHOR),
            td_string!(locale, terminal_settings_tour.font_size_title),
            td_string!(locale, terminal_settings_tour.font_size_body),
        ),
        GuidedTourStep::new(
            Some(PREVIEW_ANCHOR),
            td_string!(locale, terminal_settings_tour.preview_title),
            td_string!(locale, terminal_settings_tour.preview_body),
        ),
        GuidedTourStep::new(
            Some(THEME_ANCHOR),
            td_string!(locale, terminal_settings_tour.theme_title),
            td_string!(locale, terminal_settings_tour.theme_body),
        ),
        GuidedTourStep::new(
            None,
            td_string!(locale, terminal_settings_tour.layouts_title),
            td_string!(locale, terminal_settings_tour.layouts_body),
        ),
    ]
}
