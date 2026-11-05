use leptos_i18n::td_string;
use mimux_i18n::Locale;

use crate::shared::ui::guided_tour::{GuidedTour, GuidedTourAnchor, GuidedTourStep};

pub(super) const WORKSPACE_TOUR: GuidedTour =
    GuidedTour::new("project-workspace", workspace_tour_steps);

pub(super) const TABS_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("workspace-tabs");
pub(super) const DRAWER_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("workspace-drawer");
pub(super) const PROJECT_SETTINGS_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("workspace-project-settings");
pub(super) const TERMINAL_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("workspace-terminal");
pub(super) const KEYBAR_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("workspace-keybar");
pub(super) const COMMAND_PALETTE_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("workspace-command-palette");

fn workspace_tour_steps(locale: Locale) -> Vec<GuidedTourStep> {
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
            td_string!(locale, workspace_tour.palette_body),
        ),
        GuidedTourStep::new(
            Some(PROJECT_SETTINGS_ANCHOR),
            td_string!(locale, workspace_tour.customize_title),
            td_string!(locale, workspace_tour.customize_body),
        ),
    ]
}
