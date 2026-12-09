use mimux_models::{
    Profile, ProfileFileFilter, ProfileName, ProjectId, profiles::appearance::ProfileAppearance,
};

use super::{profile_name, project_id};

pub(crate) struct ProfileFixture {
    pub(crate) name: ProfileName,
    pub(crate) file_filter: ProfileFileFilter,
    pub(crate) appearance: ProfileAppearance,
}

impl ProfileFixture {
    pub(crate) fn new(name: &str, appearance_index: usize) -> Self {
        Self {
            name: profile_name(name),
            file_filter: ProfileFileFilter::ProfileProjects,
            appearance: ProfileAppearance::candidates()
                .nth(appearance_index)
                .unwrap(),
        }
    }

    pub(crate) const fn with_file_filter(mut self, file_filter: ProfileFileFilter) -> Self {
        self.file_filter = file_filter;
        self
    }
}

pub(crate) struct ProjectFixture {
    pub(crate) project_id: ProjectId,
    pub(crate) paused: bool,
}

impl ProjectFixture {
    pub(crate) fn new(value: &str) -> Self {
        Self {
            project_id: project_id(value),
            paused: false,
        }
    }

    pub(crate) const fn paused(mut self) -> Self {
        self.paused = true;
        self
    }
}

pub(crate) fn profile_project_ids(profile: &Profile) -> Vec<&str> {
    profile
        .projects()
        .iter()
        .map(|project| project.id().as_ref())
        .collect()
}
