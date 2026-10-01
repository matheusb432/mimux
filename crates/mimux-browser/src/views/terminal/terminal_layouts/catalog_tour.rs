use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const LAYOUTS_TOUR: GuidedTour = GuidedTour::new("terminal-layouts", layouts_tour_steps);
pub(super) const KEYBARS_TOUR: GuidedTour = GuidedTour::new("terminal-keybars", keybars_tour_steps);
pub(super) const MENUS_TOUR: GuidedTour =
    GuidedTour::new("command-palette-menus", menus_tour_steps);

pub(super) const LIST_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("terminal-setup-list");
pub(super) const CREATE_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("terminal-setup-create");

fn layouts_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(LIST_ANCHOR),
            td_string!(locale, terminal_setup_catalog_tour.layouts_title),
            td_string!(locale, terminal_setup_catalog_tour.layouts_body),
        ),
        GuidedTourStep::new(
            Some(CREATE_ANCHOR),
            td_string!(locale, terminal_setup_catalog_tour.new_layout_title),
            td_string!(locale, terminal_setup_catalog_tour.new_layout_body),
        ),
    ]
}

fn keybars_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(LIST_ANCHOR),
            td_string!(locale, terminal_setup_catalog_tour.keybars_title),
            td_string!(locale, terminal_setup_catalog_tour.keybars_body),
        ),
        GuidedTourStep::new(
            Some(CREATE_ANCHOR),
            td_string!(locale, terminal_setup_catalog_tour.new_keybar_title),
            td_string!(locale, terminal_setup_catalog_tour.new_keybar_body),
        ),
    ]
}

fn menus_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(LIST_ANCHOR),
            td_string!(locale, terminal_setup_catalog_tour.menus_title),
            td_string!(locale, terminal_setup_catalog_tour.menus_body),
        ),
        GuidedTourStep::new(
            Some(CREATE_ANCHOR),
            td_string!(locale, terminal_setup_catalog_tour.new_menu_title),
            td_string!(locale, terminal_setup_catalog_tour.new_menu_body),
        ),
    ]
}
