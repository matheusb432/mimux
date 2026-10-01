use leptos_i18n::td_string;
use mimux_i18n::Locale;

use super::{editor_controls, layout_workspace};
use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const TERMINAL_KEYBAR_TOUR: GuidedTour =
    GuidedTour::new("terminal-keybar", terminal_keybar_tour_steps);

pub(super) const PREVIEW_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("terminal-keybar-preview");
pub(super) const TOOLBAR_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("terminal-keybar-toolbar");
pub(super) const LIST_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("terminal-keybar-list");

fn terminal_keybar_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        layout_workspace::layouts_tour_step(locale),
        GuidedTourStep::new(
            Some(layout_workspace::TABS_TOUR_ANCHOR),
            td_string!(locale, terminal_keybar_tour.parts_title),
            td_string!(locale, terminal_keybar_tour.parts_body),
        ),
        GuidedTourStep::new(
            Some(layout_workspace::SETUP_TOUR_ANCHOR),
            td_string!(locale, terminal_keybar_tour.shared_title),
            td_string!(locale, terminal_keybar_tour.shared_body),
        ),
        GuidedTourStep::new(
            Some(PREVIEW_ANCHOR),
            td_string!(locale, terminal_keybar_tour.preview_title),
            td_string!(locale, terminal_keybar_tour.preview_body),
        ),
        GuidedTourStep::new(
            Some(TOOLBAR_ANCHOR),
            td_string!(locale, terminal_keybar_tour.add_title),
            td_string!(locale, terminal_keybar_tour.add_body),
        ),
        GuidedTourStep::new(
            Some(LIST_ANCHOR),
            td_string!(locale, terminal_keybar_tour.list_title),
            td_string!(locale, terminal_keybar_tour.list_body),
        ),
        GuidedTourStep::new(
            Some(editor_controls::SAVE_TOUR_ANCHOR),
            td_string!(locale, terminal_keybar_tour.save_title),
            td_string!(locale, terminal_keybar_tour.save_body),
        ),
    ]
}
