use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::{
    shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep},
    views::terminal::ui::action_form,
};

pub(super) const ACTION_EDITOR_TOUR: GuidedTour =
    GuidedTour::new("shared-action-editor", action_editor_tour_steps);

pub(super) const PLACEMENTS_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("shared-action-placements");
pub(super) const DELETE_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("shared-action-delete");

fn action_editor_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(action_form::LABEL_TOUR_ANCHOR),
            td_string!(locale, shared_action_editor_tour.label_title),
            td_string!(locale, shared_action_editor_tour.label_body),
        ),
        GuidedTourStep::new(
            Some(action_form::INPUT_TOUR_ANCHOR),
            td_string!(locale, shared_action_editor_tour.input_title),
            td_string!(locale, shared_action_editor_tour.input_body),
        ),
        GuidedTourStep::new(
            Some(action_form::COLOR_TOUR_ANCHOR),
            td_string!(locale, shared_action_editor_tour.color_title),
            td_string!(locale, shared_action_editor_tour.color_body),
        ),
        GuidedTourStep::new(
            Some(action_form::SAVE_TOUR_ANCHOR),
            td_string!(locale, shared_action_editor_tour.save_title),
            td_string!(locale, shared_action_editor_tour.save_body),
        ),
        GuidedTourStep::new(
            Some(PLACEMENTS_ANCHOR),
            td_string!(locale, shared_action_editor_tour.placements_title),
            td_string!(locale, shared_action_editor_tour.placements_body),
        ),
        GuidedTourStep::new(
            Some(DELETE_ANCHOR),
            td_string!(locale, shared_action_editor_tour.delete_title),
            td_string!(locale, shared_action_editor_tour.delete_body),
        ),
    ]
}
