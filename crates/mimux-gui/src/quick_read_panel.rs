//! A quick-read panel's selected file and read identity, independent of GTK. A read belongs to
//! the open panel, its shown tab, and one selection; changing any of them retires the result.

use mimux_models::files::AbsoluteFilePath;

use crate::window_shell::tabs::NativeTabId;

/// A file read that can update the panel only while [`QuickReadPanelState::is_current`] holds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuickReadRequest {
    tab: NativeTabId,
    generation: u64,
    path: AbsoluteFilePath,
}

/// Selection and read lifecycle for the session window's quick-read panel.
#[derive(Default)]
pub struct QuickReadPanelState {
    tab: Option<NativeTabId>,
    open: bool,
    generation: u64,
    selected: Option<QuickReadRequest>,
}

impl QuickReadPanelState {
    /// Binds the shown local tab, retiring the selected file when it changes. `None` means the
    /// shown tab cannot supply local recent files, such as Settings or a remote session.
    pub fn set_tab(&mut self, tab: Option<NativeTabId>) -> bool {
        if self.tab == tab {
            return false;
        }
        self.tab = tab;
        self.show_list();
        true
    }

    #[must_use]
    pub const fn tab(&self) -> Option<NativeTabId> {
        self.tab
    }

    pub fn open(&mut self) {
        self.open = true;
        self.show_list();
    }

    pub fn close(&mut self) {
        self.open = false;
        self.show_list();
    }

    pub fn show_list(&mut self) {
        self.selected = None;
    }

    /// Selects a recent or Markdown-linked file; unavailable or closed panels read nothing.
    pub fn select(&mut self, path: AbsoluteFilePath) -> Option<QuickReadRequest> {
        let tab = self.tab.filter(|_| self.open)?;
        self.generation = self.generation.wrapping_add(1);
        let request = QuickReadRequest {
            tab,
            generation: self.generation,
            path,
        };
        self.selected = Some(request.clone());
        Some(request)
    }

    #[must_use]
    pub fn selected(&self) -> Option<&AbsoluteFilePath> {
        self.selected.as_ref().map(QuickReadRequest::path)
    }

    #[must_use]
    pub fn is_current(&self, request: &QuickReadRequest) -> bool {
        self.open && self.selected.as_ref() == Some(request)
    }
}

impl QuickReadRequest {
    #[must_use]
    pub const fn path(&self) -> &AbsoluteFilePath {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(name: &str) -> AbsoluteFilePath {
        AbsoluteFilePath::try_new(format!("/invented/{name}")).unwrap()
    }

    fn panel() -> QuickReadPanelState {
        let mut panel = QuickReadPanelState::default();
        panel.set_tab(Some(NativeTabId::for_tests(1)));
        panel.open();
        panel
    }

    #[test]
    fn a_late_read_cannot_replace_another_file_or_a_later_read_of_the_same_file() {
        let mut panel = panel();
        let first = panel.select(path("first.md")).unwrap();
        let second = panel.select(path("second.rs")).unwrap();
        assert!(!panel.is_current(&first));
        assert!(panel.is_current(&second));
        let first_again = panel.select(path("first.md")).unwrap();
        assert!(!panel.is_current(&first));
        assert!(!panel.is_current(&second));
        assert!(panel.is_current(&first_again));
        assert_eq!(panel.selected(), Some(&path("first.md")));
    }

    #[test]
    fn changing_tabs_retires_the_read_but_refreshing_the_same_tab_keeps_it() {
        let mut panel = panel();
        let first = panel.select(path("first.md")).unwrap();
        assert!(!panel.set_tab(Some(NativeTabId::for_tests(1))));
        assert!(panel.is_current(&first));
        assert!(panel.set_tab(Some(NativeTabId::for_tests(2))));
        assert!(!panel.is_current(&first));
        assert!(panel.selected().is_none());
        panel.set_tab(Some(NativeTabId::for_tests(1)));
        assert!(!panel.is_current(&first));
    }

    #[test]
    fn returning_to_the_list_or_closing_retires_the_read_even_after_reopening() {
        let mut panel = panel();
        let first = panel.select(path("first.md")).unwrap();
        panel.show_list();
        assert!(!panel.is_current(&first));
        let second = panel.select(path("second.md")).unwrap();
        panel.close();
        assert!(!panel.is_current(&second));
        assert!(panel.select(path("closed.md")).is_none());
        panel.open();
        assert!(!panel.is_current(&second));
        panel.set_tab(None);
        assert!(panel.select(path("unavailable.md")).is_none());
    }
}
