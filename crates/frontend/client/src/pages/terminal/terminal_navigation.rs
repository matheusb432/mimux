use leptos::prelude::*;
use models::SessionName;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TerminalTarget {
    pub name: SessionName,
    pub cwd: Option<String>,
}

#[derive(Clone, Copy)]
pub(crate) struct TerminalNavigation {
    picker: Callback<()>,
    settings: Callback<()>,
    terminal: Callback<TerminalTarget>,
}

impl TerminalNavigation {
    pub(crate) fn new(
        open_picker: Callback<()>,
        open_settings: Callback<()>,
        open_terminal: Callback<TerminalTarget>,
    ) -> Self {
        Self {
            picker: open_picker,
            settings: open_settings,
            terminal: open_terminal,
        }
    }

    pub(super) fn open_picker(self) {
        self.picker.run(());
    }

    pub(super) fn open_settings(self) {
        self.settings.run(());
    }

    pub(super) fn open_terminal(self, target: TerminalTarget) {
        self.terminal.run(target);
    }
}
