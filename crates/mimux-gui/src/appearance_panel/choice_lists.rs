//! The choice lists the panel offers, each the last one read, so a list that fails to read again
//! keeps the one before beside why it failed.

use mimux_client::local_server::shader_catalog::ShaderCatalogLoad;
use mimux_models::ghostty::FontFamily;

use crate::appearance_choices::{AppearanceChoices, ChoiceReadError, ThemeChoice};

#[derive(Default)]
pub(super) struct ChoiceLists {
    pub(super) themes: KeptList<Vec<ThemeChoice>>,
    pub(super) fonts: KeptList<Vec<FontFamily>>,
    pub(super) shaders: KeptList<ShaderCatalogLoad>,
}

impl ChoiceLists {
    pub(super) fn take(&mut self, read: AppearanceChoices) {
        self.themes.take(read.themes);
        self.fonts.take(read.fonts);
        self.shaders.take(read.shaders);
    }
}

/// A list as its reads left it: the last one read, and why the latest read failed.
pub(super) struct KeptList<T> {
    list: Option<T>,
    failure: Option<ChoiceReadError>,
}

impl<T> Default for KeptList<T> {
    fn default() -> Self {
        Self {
            list: None,
            failure: None,
        }
    }
}

impl<T> KeptList<T> {
    fn take(&mut self, read: Result<T, ChoiceReadError>) {
        match read {
            Ok(list) => {
                self.list = Some(list);
                self.failure = None;
            }
            Err(failure) => self.failure = Some(failure),
        }
    }

    pub(super) const fn list(&self) -> Option<&T> {
        self.list.as_ref()
    }

    /// Whether no read has finished yet.
    pub(super) const fn reading(&self) -> bool {
        self.list.is_none() && self.failure.is_none()
    }

    /// What the panel says about the latest read of the `items` when it failed.
    pub(super) fn failure_notice(&self, items: &str) -> Option<String> {
        let failure = self.failure.as_ref()?;
        Some(if self.list.is_some() {
            format!("Showing the {items} read earlier; reading them again failed: {failure}")
        } else {
            format!("Reading the {items} failed: {failure}")
        })
    }
}
