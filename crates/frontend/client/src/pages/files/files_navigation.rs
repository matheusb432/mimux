use leptos::prelude::*;

#[derive(Clone, Copy)]
pub(crate) struct FilesNavigation {
    open_settings: Callback<()>,
}

impl FilesNavigation {
    pub(crate) fn new(open_settings: Callback<()>) -> Self {
        Self { open_settings }
    }

    pub(super) fn open_settings(self) {
        self.open_settings.run(());
    }
}
