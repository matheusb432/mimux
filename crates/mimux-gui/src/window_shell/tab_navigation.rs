//! Ghostty's tab keys over the tab row: stepping to the adjacent tab, going to a position, and
//! closing this tab, the others, or those to its right. They count the tabs the row shows, so
//! tabs [tucked away](super::host_shelf) keep out of their way.

use mimux_models::ghostty::config::keybind::CloseTabMode;

use super::{WindowShell, tabs::Selection};

impl WindowShell {
    /// Ghostty's `previous_tab` and `next_tab`, which wrap around the tab row; returns whether the
    /// selected tab changed, so with one tab the key reaches the program.
    pub fn step_tab(&mut self, step: TabStep) -> bool {
        self.select_adjacent_tab(step, RowEnds::Wrap)
    }

    /// Ghostty's horizontal tab scroll, which steps to the adjacent tab and stops at the tab row's
    /// ends, as libadwaita's `select_next_page` and `select_previous_page` do; returns whether the
    /// selected tab changed.
    pub fn swipe_tab(&mut self, step: TabStep) -> bool {
        self.select_adjacent_tab(step, RowEnds::Stop)
    }

    fn select_adjacent_tab(&mut self, step: TabStep, ends: RowEnds) -> bool {
        let current = self.tabs.selected_in_row();
        match adjacent_tab(&self.strip_row(), current, step, ends) {
            Some(id) if Some(id) != current => {
                self.select(id);
                true
            }
            _ => false,
        }
    }

    /// Ghostty's `goto_tab`: a one-based position, where positions past the last select the last;
    /// returns whether the selected tab changed.
    pub fn goto_tab(&mut self, position: usize) -> bool {
        match tab_at(&self.strip_row(), position) {
            Some(id) if self.tabs.selected_in_row() != Some(id) => {
                self.select(id);
                true
            }
            _ => false,
        }
    }

    /// Ghostty's `close_tab` over the tab row, where the window's own tabs follow the session tabs;
    /// closing this tab while the palette shows dismisses the palette. Returns whether a tab
    /// closed or the palette went away.
    pub fn close_tabs(&mut self, mode: CloseTabMode) -> bool {
        let row = self.strip_row();
        let closing: Vec<_> = match (mode, self.tabs.selection()) {
            (CloseTabMode::This, Selection::Session(tab)) => vec![tab.id()],
            (CloseTabMode::This, Selection::LocalShell(id) | Selection::Settings(id)) => vec![id],
            (CloseTabMode::This, Selection::Picker(_)) => {
                self.dismiss_picker();
                return !self.palette_shown();
            }
            (CloseTabMode::This, Selection::Nothing) => return false,
            (CloseTabMode::Other, _) => {
                let Some(current) = self.tabs.shown_in_row() else {
                    return false;
                };
                row.into_iter().filter(|id| *id != current).collect()
            }
            (CloseTabMode::Right, _) => {
                let Some(current) = self.tabs.shown_in_row() else {
                    return false;
                };
                row.into_iter()
                    .skip_while(|id| *id != current)
                    .skip(1)
                    .collect()
            }
        };
        for id in &closing {
            self.close_by_user(*id);
        }
        !closing.is_empty()
    }
}

/// A step through the tab row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabStep {
    Previous,
    Next,
}

/// What a step past the tab row's first or last tab does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RowEnds {
    /// Reaches the tab at the other end.
    Wrap,
    /// Stays on the end tab.
    Stop,
}

/// The tab `step` reaches from `current`, past the row's ends as `ends` says; from no tab, the
/// first or last.
fn adjacent_tab<T: Copy + PartialEq>(
    tabs: &[T],
    current: Option<T>,
    step: TabStep,
    ends: RowEnds,
) -> Option<T> {
    let last = tabs.len().checked_sub(1)?;
    let past_end = |end: usize, other_end: usize| match ends {
        RowEnds::Wrap => other_end,
        RowEnds::Stop => end,
    };
    let index = match (
        current.and_then(|current| tabs.iter().position(|tab| *tab == current)),
        step,
    ) {
        (None, TabStep::Next) => 0,
        (None, TabStep::Previous) => last,
        (Some(index), TabStep::Next) if index == last => past_end(last, 0),
        (Some(index), TabStep::Next) => index + 1,
        (Some(index), TabStep::Previous) => {
            index.checked_sub(1).unwrap_or_else(|| past_end(0, last))
        }
    };
    tabs.get(index).copied()
}

/// The tab at a one-based `position`, or the last for positions past it; none for `0`.
fn tab_at<T: Copy>(tabs: &[T], position: usize) -> Option<T> {
    let index = position.checked_sub(1)?;
    tabs.get(index).or_else(|| tabs.last()).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_row_has_no_adjacent_tab_and_no_tab_at_any_position() {
        for ends in [RowEnds::Wrap, RowEnds::Stop] {
            assert_eq!(adjacent_tab::<u8>(&[], None, TabStep::Next, ends), None);
            assert_eq!(adjacent_tab::<u8>(&[], None, TabStep::Previous, ends), None);
        }
        assert_eq!(tab_at::<u8>(&[], 1), None);
    }
}
