//! Which side panels each window offers and opens.

use super::*;
use crate::window_shell::side_panel::SidePanelSide;

#[test]
fn the_palettes_appearance_row_shows_the_panel_beside_agents_and_hides_itself() {
    let mut window = window(None, WindowCapabilities::MAIN);
    window.update(&[], &["alpha"], &["alpha"]);
    assert!(window.shell.open_side_panel(SidePanel::Agents));
    window.shell.request_picker();
    window.render(RenderRequest::CreatePickerTab);
    assert!(window.shell.palette_shown());

    window
        .shell
        .apply_palette_effect(Some(PaletteEffect::ToggleAppearance));
    assert_eq!(
        window.shell.side_panel(SidePanelSide::End),
        Some(SidePanel::Appearance)
    );
    assert!(window.shell.shows_side_panel(SidePanel::Agents));
    assert!(!window.shell.palette_shown());
    assert_eq!(window.row(), ["*alpha"]);
    assert!(window.shell.open_side_panel(SidePanel::Appearance));
    assert_eq!(
        window.shell.palette_context().appearance,
        AppearanceOffer::Open
    );

    window
        .shell
        .apply_palette_effect(Some(PaletteEffect::ToggleAppearance));
    assert_eq!(window.shell.side_panel(SidePanelSide::End), None);
    assert_eq!(
        window.shell.palette_context().appearance,
        AppearanceOffer::Closed
    );
}

#[test]
fn a_window_keeping_its_own_sessions_offers_only_the_appearance_panel() {
    let mut window = window(None, WindowCapabilities::QUAKE);
    assert!(!window.shell.toggle_side_panel(SidePanel::Agents));
    assert_eq!(window.shell.side_panel(SidePanelSide::End), None);
    assert!(window.shell.toggle_side_panel(SidePanel::Appearance));
    assert_eq!(
        window.shell.side_panel(SidePanelSide::End),
        Some(SidePanel::Appearance)
    );
    assert!(!window.shell.open_side_panel(SidePanel::Agents));
    assert_eq!(
        window.shell.side_panel(SidePanelSide::End),
        Some(SidePanel::Appearance)
    );
    window.shell.close_side_panel(SidePanel::Appearance);
    assert_eq!(window.shell.side_panel(SidePanelSide::End), None);
}

#[test]
fn the_ask_window_offers_the_appearance_panel_alone() {
    let mut window = window(None, WindowCapabilities::ASK);
    assert!(!window.shell.open_side_panel(SidePanel::Agents));
    assert_eq!(window.shell.side_panel(SidePanelSide::Start), None);
    assert!(window.shell.toggle_side_panel(SidePanel::Appearance));
    assert_eq!(
        window.shell.side_panel(SidePanelSide::End),
        Some(SidePanel::Appearance)
    );
}

#[test]
fn opening_the_branches_panel_asks_for_fresh_counts_once_per_opening() {
    let mut window = window(None, WindowCapabilities::MAIN);
    let mut branches_openings = || {
        std::iter::from_fn(|| window.events.try_recv().ok())
            .filter(|event| matches!(event, ShellEvent::BranchesOpened))
            .count()
    };
    let _ = branches_openings();

    assert!(window.shell.toggle_side_panel(SidePanel::Branches));
    assert!(window.shell.open_side_panel(SidePanel::Branches));
    assert!(window.shell.open_side_panel(SidePanel::Agents));
    assert_eq!(branches_openings(), 1);

    assert!(window.shell.toggle_side_panel(SidePanel::Appearance));
    assert!(window.shell.open_side_panel(SidePanel::Branches));
    assert_eq!(branches_openings(), 1);

    assert!(window.shell.toggle_side_panel(SidePanel::Branches));
    assert_eq!(branches_openings(), 0);
}

#[test]
fn a_closing_window_opens_no_panel() {
    let mut window = window(None, WindowCapabilities::MAIN);
    window.shell.teardown();
    assert!(!window.shell.toggle_side_panel(SidePanel::Appearance));
    assert!(!window.shell.open_side_panel(SidePanel::Agents));
    assert_eq!(window.shell.side_panel(SidePanelSide::End), None);
    assert_eq!(window.shell.side_panel(SidePanelSide::Start), None);
}
