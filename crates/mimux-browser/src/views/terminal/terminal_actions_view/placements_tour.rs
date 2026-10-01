use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const ACTION_PLACEMENTS_TOUR: GuidedTour =
    GuidedTour::new("shared-action-placements", action_placements_tour_steps);

pub(super) const MENUS_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("shared-action-placement-menus");
pub(super) const KEYBARS_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("shared-action-placement-keybars");
pub(super) const SAVE_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("shared-action-placement-save");

fn action_placements_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(MENUS_ANCHOR),
            td_string!(locale, shared_action_placements_tour.menus_title),
            td_string!(locale, shared_action_placements_tour.menus_body),
        ),
        GuidedTourStep::new(
            Some(KEYBARS_ANCHOR),
            td_string!(locale, shared_action_placements_tour.keybars_title),
            td_string!(locale, shared_action_placements_tour.keybars_body),
        ),
        GuidedTourStep::new(
            Some(SAVE_ANCHOR),
            td_string!(locale, shared_action_placements_tour.save_title),
            td_string!(locale, shared_action_placements_tour.save_body),
        ),
    ]
}
