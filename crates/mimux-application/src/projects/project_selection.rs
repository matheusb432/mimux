//! How pausing and resuming select projects and what they report for each.

use mimux_models::{ProjectAffiliation, ProjectId, ProjectPauseSelector};

/// The projects a pause or resume selects: one by its ID, or every managed project with an
/// affiliation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProjectSelection {
    Id(ProjectId),
    Affiliation(ProjectAffiliation),
}

impl ProjectSelection {
    #[must_use]
    pub const fn selector(&self) -> ProjectPauseSelector {
        match self {
            Self::Id(_) => ProjectPauseSelector::Id,
            Self::Affiliation(_) => ProjectPauseSelector::Affiliation,
        }
    }
}

/// What an operation did to one selected project.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectStateOutcome {
    Changed,
    /// The project was already in the requested state.
    Unchanged,
    /// The project was paused by its ID, which a resume by affiliation leaves paused.
    Held,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectOutcome {
    pub project_id: ProjectId,
    pub outcome: ProjectStateOutcome,
}
