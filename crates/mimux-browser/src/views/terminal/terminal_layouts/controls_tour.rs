use leptos_i18n::td_string;
use mimux_i18n::Locale;

use super::{editor_controls, layout_workspace};
use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const CONTROLS_TOUR: GuidedTour =
    GuidedTour::new("floating-controls", controls_tour_steps);

pub(super) const VARIANTS_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("floating-controls-variants");
pub(super) const ARRANGE_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("floating-controls-arrange");

fn controls_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
    vec![
        layout_workspace::layouts_tour_step(locale),
        GuidedTourStep::new(
            Some(layout_workspace::TABS_TOUR_ANCHOR),
            td_string!(locale, floating_controls_tour.parts_title),
            td_string!(locale, floating_controls_tour.parts_body),
        ),
        GuidedTourStep::new(
            Some(layout_workspace::SETUP_TOUR_ANCHOR),
            td_string!(locale, floating_controls_tour.shared_title),
            td_string!(locale, floating_controls_tour.shared_body),
        ),
        GuidedTourStep::new(
            Some(VARIANTS_ANCHOR),
            td_string!(locale, floating_controls_tour.variants_title),
            td_string!(locale, floating_controls_tour.variants_body),
        ),
        GuidedTourStep::new(
            Some(ARRANGE_ANCHOR),
            td_string!(locale, floating_controls_tour.arrange_title),
            td_string!(locale, floating_controls_tour.arrange_body),
        ),
        GuidedTourStep::new(
            Some(editor_controls::SAVE_TOUR_ANCHOR),
            td_string!(locale, floating_controls_tour.save_title),
            td_string!(locale, floating_controls_tour.save_body),
        ),
    ]
}
