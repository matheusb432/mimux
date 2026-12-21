use leptos::prelude::*;
use leptos_i18n::td_string;
use mimux_i18n::Locale;
use mimux_models::terminal_controls::{
    TerminalControlTarget, TerminalControlVariant, TerminalControlWidget,
};

use super::terminal_layouts::{api::use_effective_terminal_layout, controls::api::use_controls};
use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

const TOUR_ID: &str = "project-workspace";
const WORKSPACE_TOUR: GuidedTour = GuidedTour::new(TOUR_ID, |locale| {
    workspace_tour_steps(locale, td_string!(locale, workspace_tour.palette_body))
});
const WORKSPACE_JOYSTICKS_TOUR: GuidedTour = GuidedTour::new(TOUR_ID, |locale| {
    workspace_tour_steps(
        locale,
        td_string!(locale, workspace_tour.palette_joysticks_body),
    )
});

pub(super) const TABS_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("workspace-tabs");
pub(super) const DRAWER_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("workspace-drawer");
pub(super) const PROJECT_SETTINGS_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("workspace-project-settings");
pub(super) const TERMINAL_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("workspace-terminal");
pub(super) const KEYBAR_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("workspace-keybar");
pub(super) const COMMAND_PALETTE_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("workspace-command-palette");

/// The workspace's guide, which explains the joysticks when the shown layout has them.
pub(super) fn use_workspace_tour() -> Signal<GuidedTour> {
    let layout = use_effective_terminal_layout();
    let controls = use_controls();
    let joysticks = Memo::new(move |_| {
        let shown = || {
            let id = layout.get()?.configuration().controls_id();
            controls
                .get()?
                .ok()?
                .into_iter()
                .find(|controls| controls.id() == id)
        };
        shown().is_some_and(|controls| has_joystick_pair(controls.variants().variant(false)))
    });
    Signal::derive(move || {
        if joysticks.get() {
            WORKSPACE_JOYSTICKS_TOUR
        } else {
            WORKSPACE_TOUR
        }
    })
}

/// Whether `controls` place the arrow-key joystick to the left of the scroll one.
fn has_joystick_pair(controls: &TerminalControlVariant) -> bool {
    let left_edge_of = |widget| {
        controls
            .placements()
            .iter()
            .find(|placement| placement.target() == TerminalControlTarget::Widget(widget))
            .map(|placement| placement.point().x())
    };
    left_edge_of(TerminalControlWidget::KeyboardJoystick)
        .zip(left_edge_of(TerminalControlWidget::ScrollRoller))
        .is_some_and(|(arrows, scroll)| arrows < scroll)
}

fn workspace_tour_steps(locale: Locale, palette_body: &str) -> Vec<GuidedTourStep> {
    vec![
        GuidedTourStep::new(
            Some(TABS_ANCHOR),
            td_string!(locale, workspace_tour.tabs_title),
            td_string!(locale, workspace_tour.tabs_body),
        ),
        GuidedTourStep::new(
            Some(DRAWER_ANCHOR),
            td_string!(locale, workspace_tour.drawer_title),
            td_string!(locale, workspace_tour.drawer_body),
        ),
        GuidedTourStep::new(
            Some(TERMINAL_ANCHOR),
            td_string!(locale, workspace_tour.terminal_title),
            td_string!(locale, workspace_tour.terminal_body),
        ),
        GuidedTourStep::new(
            Some(KEYBAR_ANCHOR),
            td_string!(locale, workspace_tour.keybar_title),
            td_string!(locale, workspace_tour.keybar_body),
        ),
        GuidedTourStep::new(
            Some(COMMAND_PALETTE_ANCHOR),
            td_string!(locale, workspace_tour.palette_title),
            palette_body,
        ),
        GuidedTourStep::new(
            Some(PROJECT_SETTINGS_ANCHOR),
            td_string!(locale, workspace_tour.customize_title),
            td_string!(locale, workspace_tour.customize_body),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use mimux_models::terminal_controls::{
        TerminalControlTarget, TerminalControlVariants, TerminalControlWidget,
    };

    use super::has_joystick_pair;

    #[test]
    fn the_guide_explains_joysticks_only_when_the_layout_places_both() {
        let mut variants = TerminalControlVariants::default();
        assert!(has_joystick_pair(variants.variant(false)));

        variants
            .variant_mut(false)
            .remove(TerminalControlTarget::Widget(
                TerminalControlWidget::KeyboardJoystick,
            ));
        assert!(!has_joystick_pair(variants.variant(false)));
    }
}
