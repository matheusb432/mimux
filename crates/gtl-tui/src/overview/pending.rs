//! Which managed projects the cross-project Overview lists: those with pending work in the
//! scope, in the shared projects order, after the pinned one.

use std::path::Path;

use gtl_models::{
    projects::{
        catalogue::{ProjectStatus, ProjectStatusFilter},
        scope::ProjectScopeFilter,
    },
    repository::status::StatusClass,
    settings::ProjectsSort,
};
use gtl_wire::viewer::projects::{
    ListViewerProjects, ViewerProject, ViewerProjectPage, ViewerProjectStatus,
    ViewerProjectsCursor, ViewerProjectsPageSize,
};

use super::section::SectionSource;
use crate::projects;

/// Pages one listing reads at most, bounding it to this many times the page size.
pub(crate) const LISTING_PAGES_MAX: usize = 10;

/// A managed project and its Git status, absent when the status could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListedProject {
    pub project: ViewerProject,
    pub status: Option<ViewerProjectStatus>,
}

impl ListedProject {
    /// Commits ahead or a dirty working tree; paused projects and unknown statuses never count.
    pub fn is_pending(&self) -> bool {
        self.project.status != ProjectStatus::Paused
            && self
                .status
                .as_ref()
                .is_some_and(|status| status.review_class() == StatusClass::Pending)
    }

    fn is_at(&self, path: &Path) -> bool {
        self.project.path.as_ref() == path
    }
}

/// The active projects in a scope, in the shared projects order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ProjectListing {
    pub projects: Vec<ListedProject>,
    pub extent: ListingExtent,
}

/// Whether a listing read every active project in its scope.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ListingExtent {
    #[default]
    Complete,
    /// The listing stopped at [`LISTING_PAGES_MAX`] pages of the scope's `total` active projects.
    Cut { total: u32 },
}

/// What a listing does after reading a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ListingStep {
    Read(ViewerProjectsCursor),
    Stop(ListingExtent),
}

/// Reads the page after `page` while projects remain and fewer than [`LISTING_PAGES_MAX`] pages
/// were read, counting `page` among `pages_read`.
pub(crate) fn listing_step(page: &ViewerProjectPage, pages_read: usize) -> ListingStep {
    let Some(last) = page.projects().last() else {
        return ListingStep::Stop(ListingExtent::Complete);
    };
    let shown = u32::try_from(page.projects().len()).unwrap_or(u32::MAX);
    if page.count_before().saturating_add(shown) >= page.total() {
        return ListingStep::Stop(ListingExtent::Complete);
    }
    if pages_read >= LISTING_PAGES_MAX {
        return ListingStep::Stop(ListingExtent::Cut {
            total: page.total(),
        });
    }
    ListingStep::Read(ViewerProjectsCursor::After(last.id.clone()))
}

/// A listing the runtime should read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ListingRequest {
    pub scope: ProjectScopeFilter,
    pub sort: ProjectsSort,
}

impl ListingRequest {
    /// The page of active projects after `cursor`, sized as Projects pages them.
    pub fn page(self, cursor: ViewerProjectsCursor) -> ListViewerProjects {
        ListViewerProjects {
            cursor,
            page_size: ViewerProjectsPageSize::try_new(projects::PAGE_SIZE).unwrap_or_default(),
            sort: Some(self.sort),
            status: ProjectStatusFilter::Active,
            scope: self.scope,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ListingState {
    Listing,
    Listed(ProjectListing),
    Failed(String),
}

/// The section shown first: the launch directory's repository or the project opened from
/// Projects, whether or not it has pending work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pin {
    pub source: SectionSource,
    pub label: Option<String>,
}

/// The cross-project Overview's scope, pin, and listing.
#[derive(Debug)]
pub(crate) struct PendingProjects {
    pub scope: ProjectScopeFilter,
    pub sort: ProjectsSort,
    pub pin: Option<Pin>,
    pub listing: ListingState,
    pub listing_wanted: bool,
    /// Whether a listing is being read, while the last one stays shown.
    pub listing_running: bool,
}

impl PendingProjects {
    pub const fn new(scope: ProjectScopeFilter, sort: ProjectsSort, pin: Option<Pin>) -> Self {
        Self {
            scope,
            sort,
            pin,
            listing: ListingState::Listing,
            listing_wanted: true,
            listing_running: false,
        }
    }

    pub fn listed(&self) -> Option<&ProjectListing> {
        match &self.listing {
            ListingState::Listed(listing) => Some(listing),
            ListingState::Listing | ListingState::Failed(_) => None,
        }
    }

    pub const fn scope_name(&self) -> &'static str {
        match self.scope {
            ProjectScopeFilter::DefaultScope | ProjectScopeFilter::DefaultScopeOnly => {
                "default scope"
            }
            ProjectScopeFilter::All => "all projects",
        }
    }
}

/// The sections to show, each with its project's name: the pin, then every pending project the
/// pin does not already show, matched by its directory or by the repository root it reported.
pub(crate) fn arrangement(
    pin: Option<&Pin>,
    pin_repository: Option<&Path>,
    listing: &ProjectListing,
) -> Vec<(SectionSource, Option<String>)> {
    let pin_paths = pin
        .and_then(|pin| pin.source.working_directory())
        .into_iter()
        .chain(pin_repository)
        .collect::<Vec<_>>();
    let pins = |project: &ListedProject| pin_paths.iter().any(|path| project.is_at(path));
    let pin = pin.map(|pin| {
        let label = pin.label.clone().or_else(|| {
            listing
                .projects
                .iter()
                .find(|project| pins(project))
                .map(|project| project.project.name.to_string())
        });
        (pin.source.clone(), label)
    });
    pin.into_iter()
        .chain(
            listing
                .projects
                .iter()
                .filter(|project| project.is_pending() && !pins(project))
                .map(|project| {
                    (
                        project_source(project.project.path.as_ref()),
                        Some(project.project.name.to_string()),
                    )
                }),
        )
        .collect()
}

/// A project's unpushed work, as Projects opens it.
pub(crate) fn project_source(path: &Path) -> SectionSource {
    SectionSource::Repository(gtl_wire::terminal_diff::overview::ReadTerminalOverview {
        working_directory: path.to_path_buf(),
        target: gtl_wire::diff_target::DiffTarget::Unpushed,
    })
}
