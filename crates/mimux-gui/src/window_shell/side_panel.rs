//! The window's side panels: the Agents sidebar along the window's start, beside the header and
//! tab row, and the slot beside the terminal at its end, which holds the Branches and Appearance
//! panels. Each side shows at most one panel,
//! opening one replaces the one shown on its side, and closing it gives the terminal its width
//! again.

use super::{ShellEvent, WindowShell};

/// A panel a side shows.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SidePanel {
    Agents,
    Branches,
    Appearance,
}

/// Where a panel shows.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SidePanelSide {
    /// The sidebar that runs the window's full height at its start.
    Start,
    /// The slot beside the terminal at the window's end.
    End,
}

impl SidePanel {
    #[must_use]
    pub const fn side(self) -> SidePanelSide {
        match self {
            Self::Agents => SidePanelSide::Start,
            Self::Branches | Self::Appearance => SidePanelSide::End,
        }
    }
}

/// Which panel each side shows, among those the window offers.
#[derive(Clone, Debug)]
pub struct SidePanelSlot {
    offered: &'static [SidePanel],
    start: Option<SidePanel>,
    end: Option<SidePanel>,
}

impl SidePanelSlot {
    /// Both sides empty, offering `offered`.
    #[must_use]
    pub const fn new(offered: &'static [SidePanel]) -> Self {
        Self {
            offered,
            start: None,
            end: None,
        }
    }

    #[must_use]
    pub const fn shown(&self, side: SidePanelSide) -> Option<SidePanel> {
        match side {
            SidePanelSide::Start => self.start,
            SidePanelSide::End => self.end,
        }
    }

    #[must_use]
    pub fn is_shown(&self, panel: SidePanel) -> bool {
        self.shown(panel.side()) == Some(panel)
    }

    #[must_use]
    pub fn offers(&self, panel: SidePanel) -> bool {
        self.offered.contains(&panel)
    }

    const fn side_mut(&mut self, side: SidePanelSide) -> &mut Option<SidePanel> {
        match side {
            SidePanelSide::Start => &mut self.start,
            SidePanelSide::End => &mut self.end,
        }
    }

    /// Shows `panel` in place of the one shown on its side; false when the window does not offer
    /// it.
    pub fn open(&mut self, panel: SidePanel) -> bool {
        if !self.offers(panel) {
            return false;
        }
        *self.side_mut(panel.side()) = Some(panel);
        true
    }

    /// Hides `panel` while it shows, and otherwise shows it in place of the one shown on its side;
    /// false when the window does not offer it.
    pub fn toggle(&mut self, panel: SidePanel) -> bool {
        if self.is_shown(panel) {
            self.close(panel);
            return true;
        }
        self.open(panel)
    }

    /// Hides `panel` while it shows.
    pub fn close(&mut self, panel: SidePanel) {
        let shown = self.side_mut(panel.side());
        if *shown == Some(panel) {
            *shown = None;
        }
    }
}

impl WindowShell {
    /// The panel `side` shows.
    #[must_use]
    pub const fn side_panel(&self, side: SidePanelSide) -> Option<SidePanel> {
        self.side_panel.shown(side)
    }

    #[must_use]
    pub fn shows_side_panel(&self, panel: SidePanel) -> bool {
        self.side_panel.is_shown(panel)
    }

    /// Shows `panel` in place of the one shown on its side; false when the window does not offer
    /// it or is closing.
    pub fn open_side_panel(&mut self, panel: SidePanel) -> bool {
        let branches_shown = self.shows_side_panel(SidePanel::Branches);
        let opened = !self.closing && self.side_panel.open(panel);
        self.announce_branches_opened(branches_shown);
        opened
    }

    /// Hides `panel` while it shows, and otherwise shows it on its side; false when the window
    /// does not offer it or is closing.
    pub fn toggle_side_panel(&mut self, panel: SidePanel) -> bool {
        let branches_shown = self.shows_side_panel(SidePanel::Branches);
        let toggled = !self.closing && self.side_panel.toggle(panel);
        self.announce_branches_opened(branches_shown);
        toggled
    }

    /// Tells the desktop the Branches panel opened, so the server asks GitHub for its counts.
    fn announce_branches_opened(&self, branches_shown_before: bool) {
        if !branches_shown_before && self.shows_side_panel(SidePanel::Branches) {
            self.send(ShellEvent::BranchesOpened);
        }
    }

    /// Hides `panel` while it shows, giving the terminal its side's width.
    pub fn close_side_panel(&mut self, panel: SidePanel) {
        self.side_panel.close(panel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &[SidePanel] = &[
        SidePanel::Agents,
        SidePanel::Branches,
        SidePanel::Appearance,
    ];

    #[test]
    fn toggling_a_panel_opens_and_closes_its_side() {
        let mut slot = SidePanelSlot::new(ALL);
        assert_eq!(slot.shown(SidePanelSide::End), None);
        assert!(slot.toggle(SidePanel::Appearance));
        assert_eq!(slot.shown(SidePanelSide::End), Some(SidePanel::Appearance));
        assert!(slot.open(SidePanel::Appearance));
        assert_eq!(slot.shown(SidePanelSide::End), Some(SidePanel::Appearance));
        assert!(slot.toggle(SidePanel::Appearance));
        assert_eq!(slot.shown(SidePanelSide::End), None);
        slot.open(SidePanel::Appearance);
        slot.close(SidePanel::Appearance);
        assert_eq!(slot.shown(SidePanelSide::End), None);
    }

    #[test]
    fn the_agents_sidebar_shows_beside_the_end_panel() {
        let mut slot = SidePanelSlot::new(ALL);
        assert!(slot.open(SidePanel::Appearance));
        assert!(slot.toggle(SidePanel::Agents));
        assert_eq!(slot.shown(SidePanelSide::Start), Some(SidePanel::Agents));
        assert_eq!(slot.shown(SidePanelSide::End), Some(SidePanel::Appearance));
        assert!(slot.toggle(SidePanel::Agents));
        assert_eq!(slot.shown(SidePanelSide::Start), None);
        assert!(slot.is_shown(SidePanel::Appearance));
    }

    #[test]
    fn the_branches_panel_shows_beside_the_agents_sidebar_in_place_of_appearance() {
        let mut slot = SidePanelSlot::new(ALL);
        assert!(slot.open(SidePanel::Agents));
        assert!(slot.open(SidePanel::Appearance));
        assert!(slot.toggle(SidePanel::Branches));
        assert_eq!(slot.shown(SidePanelSide::Start), Some(SidePanel::Agents));
        assert_eq!(slot.shown(SidePanelSide::End), Some(SidePanel::Branches));
        assert!(slot.toggle(SidePanel::Branches));
        assert_eq!(slot.shown(SidePanelSide::End), None);
        assert!(slot.is_shown(SidePanel::Agents));
    }

    #[test]
    fn a_panel_the_window_does_not_offer_never_shows() {
        let mut slot = SidePanelSlot::new(&[SidePanel::Appearance]);
        slot.open(SidePanel::Appearance);
        assert!(!slot.toggle(SidePanel::Agents));
        assert!(!slot.open(SidePanel::Agents));
        assert_eq!(slot.shown(SidePanelSide::Start), None);
        assert_eq!(slot.shown(SidePanelSide::End), Some(SidePanel::Appearance));
        assert!(!slot.offers(SidePanel::Agents));
    }
}
