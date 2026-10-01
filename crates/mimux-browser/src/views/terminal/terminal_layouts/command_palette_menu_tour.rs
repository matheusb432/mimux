use leptos_i18n::td_string;
use mimux_i18n::Locale;

use super::{editor_controls, layout_workspace};
use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const COMMAND_PALETTE_MENU_TOUR: GuidedTour =
    GuidedTour::new("command-palette-menu", command_palette_menu_tour_steps);

pub(super) const PATH_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("command-palette-menu-path");
pub(super) const TOOLBAR_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("command-palette-menu-toolbar");
pub(super) const LIST_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("command-palette-menu-list");

fn command_palette_menu_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        layout_workspace::layouts_tour_step(locale),
        GuidedTourStep::new(
            Some(layout_workspace::TABS_TOUR_ANCHOR),
            td_string!(locale, command_palette_menu_tour.parts_title),
            td_string!(locale, command_palette_menu_tour.parts_body),
        ),
        GuidedTourStep::new(
            Some(layout_workspace::SETUP_TOUR_ANCHOR),
            td_string!(locale, command_palette_menu_tour.shared_title),
            td_string!(locale, command_palette_menu_tour.shared_body),
        ),
        GuidedTourStep::new(
            Some(PATH_ANCHOR),
            td_string!(locale, command_palette_menu_tour.path_title),
            td_string!(locale, command_palette_menu_tour.path_body),
        ),
        GuidedTourStep::new(
            Some(TOOLBAR_ANCHOR),
            td_string!(locale, command_palette_menu_tour.add_title),
            td_string!(locale, command_palette_menu_tour.add_body),
        ),
        GuidedTourStep::new(
            Some(LIST_ANCHOR),
            td_string!(locale, command_palette_menu_tour.list_title),
            td_string!(locale, command_palette_menu_tour.list_body),
        ),
        GuidedTourStep::new(
            Some(editor_controls::SAVE_TOUR_ANCHOR),
            td_string!(locale, command_palette_menu_tour.save_title),
            td_string!(locale, command_palette_menu_tour.save_body),
        ),
    ]
}
