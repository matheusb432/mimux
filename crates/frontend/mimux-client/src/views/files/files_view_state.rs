use leptos::prelude::*;
use mimux_models::{ProfileName, Profiles};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct FileAccessScope {
    profile_name: ProfileName,
    all_files_enabled: bool,
}

impl FileAccessScope {
    pub(super) fn profile_name(&self) -> &str {
        self.profile_name.as_str()
    }

    pub(super) fn profile_name_owned(&self) -> ProfileName {
        self.profile_name.clone()
    }

    pub(super) fn all_files_enabled(&self) -> bool {
        self.all_files_enabled
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ObservedAccessScope {
    Unobserved,
    Observed(Option<FileAccessScope>),
}

impl ObservedAccessScope {
    fn observe(&mut self, current: Option<FileAccessScope>) -> bool {
        let changed = matches!(self, Self::Observed(previous) if previous != &current);
        *self = Self::Observed(current);
        changed
    }
}

#[derive(Clone, Copy)]
pub(super) struct FilesViewState {
    current_directory: RwSignal<Option<String>>,
    observed_access_scope: RwSignal<ObservedAccessScope>,
    listing_generation: RwSignal<u64>,
}

impl FilesViewState {
    pub(super) fn new() -> Self {
        Self {
            current_directory: RwSignal::new(None),
            observed_access_scope: RwSignal::new(ObservedAccessScope::Unobserved),
            listing_generation: RwSignal::new(0),
        }
    }

    pub(super) fn current_directory(self) -> RwSignal<Option<String>> {
        self.current_directory
    }

    pub(super) fn listing_generation(self) -> RwSignal<u64> {
        self.listing_generation
    }

    pub(super) fn observe_access_scope(self, current: Option<FileAccessScope>) -> bool {
        let mut observed = self.observed_access_scope.get_untracked();
        let changed = observed.observe(current);
        self.observed_access_scope.set(observed);
        changed
    }

    pub(super) fn invalidate_listings(self) {
        self.listing_generation.update(|generation| {
            *generation = generation.wrapping_add(1);
        });
    }
}

pub(crate) fn provide_files_state() {
    provide_context(FilesViewState::new());
}

pub(super) fn active_file_access_scope(profiles: Option<&Profiles>) -> Option<FileAccessScope> {
    let profile = profiles?.active_profile()?;
    Some(FileAccessScope {
        profile_name: profile.name().clone(),
        all_files_enabled: profile.all_files_enabled(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(profile_name: &str, all_files_enabled: bool) -> FileAccessScope {
        FileAccessScope {
            profile_name: ProfileName::try_new(profile_name).unwrap(),
            all_files_enabled,
        }
    }

    #[test]
    fn only_a_changed_observed_scope_invalidates_view_state() {
        let mut observed = ObservedAccessScope::Unobserved;

        assert!(!observed.observe(Some(scope("work", false))));
        assert!(!observed.observe(Some(scope("work", false))));
        assert!(observed.observe(Some(scope("work", true))));
        assert!(observed.observe(Some(scope("personal", true))));
        assert!(observed.observe(None));
        assert!(!observed.observe(None));
    }
}
