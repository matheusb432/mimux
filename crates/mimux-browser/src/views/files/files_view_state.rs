use std::{convert::Infallible, fmt, str::FromStr};

use leptos::prelude::*;
use mimux_models::{FileSearchQuery, Profile, ProfileFileFilter, ProfileId, ProfileName};

use super::{
    api::list_directory::DirectoryTarget, directory_pages::DirectoryPageCache,
    read_file::FileLocation,
};
use crate::{
    shared::browser_storage::BrowserStorageKey, views::projects::api::query::use_list_projects,
};

const SEARCH_MODE_STORAGE_KEY: BrowserStorageKey<FileSearchMode> =
    BrowserStorageKey::new("mimux.files.search-mode");
const SHOW_HIDDEN_FILES_STORAGE_KEY: BrowserStorageKey<bool> =
    BrowserStorageKey::new("mimux.files.show-hidden-files");

#[derive(Clone, Copy)]
struct FileListingGeneration(RwSignal<u64>);

pub(crate) fn provide_file_listing_generation() {
    let generation = RwSignal::new(0_u64);
    provide_context(FileListingGeneration(generation));
    let projects = use_list_projects();
    Effect::new(move |previous: Option<Option<_>>| {
        let previous = previous.flatten();
        let Some(Ok(projects)) = projects.get() else {
            return previous;
        };
        let settings = projects
            .iter()
            .map(|project| {
                (
                    project.id().clone(),
                    project.path().clone(),
                    project.file_ignore_mode(),
                    project.upload_directory().clone(),
                    project.status(),
                )
            })
            .collect::<Vec<_>>();
        if previous
            .as_ref()
            .is_some_and(|previous| previous != &settings)
        {
            generation.update(|generation| *generation = generation.wrapping_add(1));
        }
        Some(settings)
    });
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum FileSearchMode {
    #[default]
    Folder,
    Recursive,
}

impl FileSearchMode {
    const fn storage_value(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Recursive => "recursive",
        }
    }

    fn from_storage(value: &str) -> Self {
        match value {
            "recursive" => Self::Recursive,
            _ => Self::Folder,
        }
    }
}

impl fmt::Display for FileSearchMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.storage_value())
    }
}

impl FromStr for FileSearchMode {
    type Err = Infallible;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self::from_storage(value))
    }
}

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
    query: RwSignal<String>,
    search_open: RwSignal<bool>,
    search_mode: Signal<FileSearchMode>,
    set_search_mode: WriteSignal<FileSearchMode>,
    show_hidden_files: Signal<bool>,
    set_show_hidden_files: WriteSignal<bool>,
    server_search_pending: RwSignal<bool>,
    server_search_fetching: RwSignal<bool>,
    viewing: RwSignal<Option<FileLocation>>,
    observed_profile_filter: RwSignal<ObservedProfileFileFilter>,
    listing_generation: RwSignal<u64>,
    directory_pages: RwSignal<DirectoryPageCache>,
}

impl FilesViewState {
    pub(super) fn new() -> Self {
        let (search_mode, set_search_mode) = SEARCH_MODE_STORAGE_KEY.use_value();
        let (show_hidden_files, set_show_hidden_files) = SHOW_HIDDEN_FILES_STORAGE_KEY.use_value();
        Self {
            query: RwSignal::new(String::new()),
            search_open: RwSignal::new(false),
            search_mode,
            set_search_mode,
            show_hidden_files,
            set_show_hidden_files,
            server_search_pending: RwSignal::new(false),
            server_search_fetching: RwSignal::new(false),
            viewing: RwSignal::new(None),
            observed_profile_filter: RwSignal::new(ObservedProfileFileFilter::Unobserved),
            listing_generation: expect_context::<FileListingGeneration>().0,
            directory_pages: RwSignal::new(DirectoryPageCache::default()),
        }
    }

    pub(super) fn listing_generation(self) -> RwSignal<u64> {
        self.listing_generation
    }

    pub(super) fn directory_pages(self) -> RwSignal<DirectoryPageCache> {
        self.directory_pages
    }

    pub(super) fn query(self) -> RwSignal<String> {
        self.query
    }

    pub(super) fn normalized_query(self) -> Option<FileSearchQuery> {
        FileSearchQuery::try_new(self.query.get()).ok()
    }

    pub(super) fn normalized_query_untracked(self) -> Option<FileSearchQuery> {
        FileSearchQuery::try_new(self.query.get_untracked()).ok()
    }

    pub(super) fn search_open(self) -> RwSignal<bool> {
        self.search_open
    }

    pub(super) fn search_mode(self) -> FileSearchMode {
        self.search_mode.get()
    }

    pub(super) fn set_search_mode(self, mode: FileSearchMode) {
        if let Some(query) = self.normalized_query_untracked() {
            self.query.set(query.into_inner());
        }
        self.set_search_mode.set(mode);
    }

    pub(super) fn server_search_pending(self) -> RwSignal<bool> {
        self.server_search_pending
    }

    pub(super) fn show_hidden_files(self) -> bool {
        self.show_hidden_files.get()
    }

    pub(super) fn toggle_hidden_files(self) {
        self.set_show_hidden_files
            .set(!self.show_hidden_files.get_untracked());
    }

    pub(super) fn server_search_fetching(self) -> RwSignal<bool> {
        self.server_search_fetching
    }

    pub(super) fn viewing(self) -> RwSignal<Option<FileLocation>> {
        self.viewing
    }

    pub(super) fn directory_target(self, target: DirectoryTarget) -> DirectoryTarget {
        match target {
            DirectoryTarget::AbsolutePath(ref path)
                if self
                    .directory_pages
                    .with_untracked(|cache| cache.home_path() == Some(path.as_str())) =>
            {
                DirectoryTarget::Home
            }
            target => target,
        }
    }

    pub(super) fn open_file(self, path: String) {
        self.search_open.set(false);
        self.viewing.set(Some(FileLocation::local(path)));
    }

    pub(super) fn clear_search(self) {
        self.query.set(String::new());
        self.search_open.set(false);
        self.server_search_pending.set(false);
        self.server_search_fetching.set(false);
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
    let state = FilesViewState::new();
    super::api::get_profile_file_scope::preload_active_profile_file_scope(state.listing_generation);
    Effect::new(move |previous: Option<u64>| {
        let generation = state.listing_generation.get();
        if previous.is_some_and(|previous| previous != generation) {
            state.directory_pages.set(DirectoryPageCache::default());
        }
        generation
    });
    Effect::new(move |previous: Option<bool>| {
        let show_hidden_files = state.show_hidden_files();
        if previous.is_some_and(|previous| previous != show_hidden_files) {
            state.invalidate_listings();
        }
        show_hidden_files
    });
    provide_context(state);
    provide_context(crate::views::files::FileUploadCompleted(Callback::new(
        move |()| state.invalidate_listings(),
    )));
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
            profile_name: ProfileName::try_new(profile_name.to_owned()).unwrap(),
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

    #[test]
    fn invalid_or_unavailable_search_mode_falls_back_to_folder() {
        assert_eq!(
            FileSearchMode::from_storage("recursive"),
            FileSearchMode::Recursive
        );
        assert_eq!(
            FileSearchMode::from_storage("folder"),
            FileSearchMode::Folder
        );
        assert_eq!(FileSearchMode::from_storage(""), FileSearchMode::Folder);
        assert_eq!(
            FileSearchMode::from_storage("future-mode"),
            FileSearchMode::Folder
        );
    }
}
