use leptos::prelude::*;

#[derive(Clone, Copy)]
pub(crate) struct SettingsNavigation {
    back: Callback<()>,
    open_application: Callback<()>,
    open_profiles: Callback<()>,
    open_terminal: Callback<()>,
}

impl SettingsNavigation {
    pub(crate) fn new(
        back: Callback<()>,
        open_application: Callback<()>,
        open_profiles: Callback<()>,
        open_terminal: Callback<()>,
    ) -> Self {
        Self {
            back,
            open_application,
            open_profiles,
            open_terminal,
        }
    }

    pub(super) fn back(self) {
        self.back.run(());
    }

    pub(super) fn open_application(self) {
        self.open_application.run(());
    }

    pub(super) fn open_profiles(self) {
        self.open_profiles.run(());
    }

    pub(super) fn open_terminal(self) {
        self.open_terminal.run(());
    }
}
