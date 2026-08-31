use leptos::prelude::*;
use mimux_models::{Profile, ProfileFileFilter, ProfileId, ProfileName};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ActiveProfileFileFilter {
    profile_id: ProfileId,
    profile_name: ProfileName,
    file_filter: ProfileFileFilter,
}

impl ActiveProfileFileFilter {
    pub(super) const fn profile_id(&self) -> ProfileId {
        self.profile_id
    }

    pub(super) fn profile_name(&self) -> &str {
        self.profile_name.as_str()
    }

    pub(super) fn profile_name_owned(&self) -> ProfileName {
        self.profile_name.clone()
    }

    pub(super) fn file_filter(&self) -> ProfileFileFilter {
        self.file_filter
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ObservedProfileFileFilter {
    Unobserved,
    Observed(Option<ActiveProfileFileFilter>),
}

impl ObservedProfileFileFilter {
    fn observe(&mut self, current: Option<ActiveProfileFileFilter>) -> bool {
        let changed = matches!(self, Self::Observed(previous) if previous != &current);
        *self = Self::Observed(current);
        changed
    }
}

#[derive(Clone, Copy)]
pub(super) struct FilesViewState {
    current_directory: RwSignal<Option<String>>,
    query: RwSignal<String>,
    viewing: RwSignal<Option<String>>,
    observed_profile_filter: RwSignal<ObservedProfileFileFilter>,
    listing_generation: RwSignal<u64>,
}

impl FilesViewState {
    pub(super) fn new() -> Self {
        Self {
            current_directory: RwSignal::new(None),
            query: RwSignal::new(String::new()),
            viewing: RwSignal::new(None),
            observed_profile_filter: RwSignal::new(ObservedProfileFileFilter::Unobserved),
            listing_generation: RwSignal::new(0),
        }
    }

    pub(super) fn current_directory(self) -> RwSignal<Option<String>> {
        self.current_directory
    }

    pub(super) fn listing_generation(self) -> RwSignal<u64> {
        self.listing_generation
    }

    pub(super) fn query(self) -> RwSignal<String> {
        self.query
    }

    pub(super) fn viewing(self) -> RwSignal<Option<String>> {
        self.viewing
    }

    pub(super) fn observe_profile_filter(self, current: Option<ActiveProfileFileFilter>) -> bool {
        let mut observed = self.observed_profile_filter.get_untracked();
        let changed = observed.observe(current);
        self.observed_profile_filter.set(observed);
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

pub(super) fn active_profile_file_filter(
    profile: Option<&Profile>,
) -> Option<ActiveProfileFileFilter> {
    let profile = profile?;
    Some(ActiveProfileFileFilter {
        profile_id: profile.id(),
        profile_name: profile.name().clone(),
        file_filter: profile.file_filter(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(profile_name: &str, file_filter: ProfileFileFilter) -> ActiveProfileFileFilter {
        ActiveProfileFileFilter {
            profile_id: ProfileId::try_new(1).unwrap(),
            profile_name: ProfileName::try_new(profile_name).unwrap(),
            file_filter,
        }
    }

    #[test]
    fn only_a_changed_observed_filter_invalidates_view_state() {
        let mut observed = ObservedProfileFileFilter::Unobserved;

        assert!(!observed.observe(Some(filter("work", ProfileFileFilter::ProfileProjects,))));
        assert!(!observed.observe(Some(filter("work", ProfileFileFilter::ProfileProjects,))));
        assert!(observed.observe(Some(filter("work", ProfileFileFilter::AllFiles))));
        assert!(observed.observe(Some(filter("personal", ProfileFileFilter::AllFiles,))));
        assert!(observed.observe(None));
        assert!(!observed.observe(None));
    }
}
