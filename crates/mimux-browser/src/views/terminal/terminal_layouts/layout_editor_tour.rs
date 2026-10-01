use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const LAYOUT_EDITOR_TOUR: GuidedTour =
    GuidedTour::new("terminal-layout-editor", layout_editor_tour_steps);

pub(super) const TABS_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("terminal-layout-tabs");
pub(super) const FIELDS_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("terminal-layout-fields");
pub(super) const SAVE_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("terminal-layout-save");
pub(super) const DELETE_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("terminal-layout-delete");

fn layout_editor_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(FIELDS_ANCHOR),
            td_string!(locale, terminal_layout_editor_tour.parts_title),
            td_string!(locale, terminal_layout_editor_tour.parts_body),
        ),
        GuidedTourStep::new(
            Some(TABS_ANCHOR),
            td_string!(locale, terminal_layout_editor_tour.appearance_title),
            td_string!(locale, terminal_layout_editor_tour.appearance_body),
        ),
        GuidedTourStep::new(
            Some(SAVE_ANCHOR),
            td_string!(locale, terminal_layout_editor_tour.save_title),
            td_string!(locale, terminal_layout_editor_tour.save_body),
        ),
        GuidedTourStep::new(
            Some(DELETE_ANCHOR),
            td_string!(locale, terminal_layout_editor_tour.delete_title),
            td_string!(locale, terminal_layout_editor_tour.delete_body),
        ),
    ]
}
