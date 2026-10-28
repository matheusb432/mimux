//! The window's right-side panel slot beside the terminal: it shows at most one panel, opening
//! one replaces the one shown, and closing it gives the terminal its full width again.

/// A panel the slot shows.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SidePanel {
    Agents,
    Appearance,
    RecentFiles,
}

/// Which panel the slot shows, among those the window offers.
#[derive(Clone, Debug)]
pub struct SidePanelSlot {
    offered: &'static [SidePanel],
    shown: Option<SidePanel>,
}

impl SidePanelSlot {
    /// An empty slot offering `offered`.
    #[must_use]
    pub const fn new(offered: &'static [SidePanel]) -> Self {
        Self {
            offered,
            shown: None,
        }
    }

    #[must_use]
    pub const fn shown(&self) -> Option<SidePanel> {
        self.shown
    }

    #[must_use]
    pub fn offers(&self, panel: SidePanel) -> bool {
        self.offered.contains(&panel)
    }

    /// Shows `panel` in place of the shown one; false when the window does not offer it.
    pub fn open(&mut self, panel: SidePanel) -> bool {
        if !self.offers(panel) {
            return false;
        }
        self.shown = Some(panel);
        true
    }

    /// Hides `panel` while it shows, and otherwise shows it in place of the shown one; false
    /// when the window does not offer it.
    pub fn toggle(&mut self, panel: SidePanel) -> bool {
        if self.shown == Some(panel) {
            self.shown = None;
            return true;
        }
        self.open(panel)
    }

    pub const fn close(&mut self) {
        self.shown = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_a_panel_replaces_the_shown_one_and_toggling_it_closes_the_slot() {
        let mut slot = SidePanelSlot::new(&[SidePanel::Agents, SidePanel::Appearance]);
        assert_eq!(slot.shown(), None);
        assert!(slot.toggle(SidePanel::Agents));
        assert_eq!(slot.shown(), Some(SidePanel::Agents));
        assert!(slot.toggle(SidePanel::Appearance));
        assert_eq!(slot.shown(), Some(SidePanel::Appearance));
        assert!(slot.open(SidePanel::Appearance));
        assert_eq!(slot.shown(), Some(SidePanel::Appearance));
        assert!(slot.toggle(SidePanel::Appearance));
        assert_eq!(slot.shown(), None);
        slot.open(SidePanel::Agents);
        slot.close();
        assert_eq!(slot.shown(), None);
    }

    #[test]
    fn a_panel_the_window_does_not_offer_never_shows() {
        let mut slot = SidePanelSlot::new(&[SidePanel::Appearance]);
        slot.open(SidePanel::Appearance);
        assert!(!slot.toggle(SidePanel::Agents));
        assert!(!slot.open(SidePanel::Agents));
        assert_eq!(slot.shown(), Some(SidePanel::Appearance));
        assert!(!slot.offers(SidePanel::Agents));
    }
}
