use mimux_models::{ProjectId, profiles::update::ProfileUpdate};
use prost_types::FieldMask;

use crate::pb;

/// The field-mask path that selects a profile's name.
pub const PROFILE_NAME_PATH: &str = "name";
/// The field-mask path that selects a profile's ordered projects.
pub const PROFILE_PROJECTS_PATH: &str = "projects";

impl From<&ProfileUpdate> for pb::UpdateProfileRequest {
    fn from(update: &ProfileUpdate) -> Self {
        let name = update.name.as_ref();
        let projects = update.projects.as_ref();
        let paths = name
            .map(|_| PROFILE_NAME_PATH)
            .into_iter()
            .chain(projects.map(|_| PROFILE_PROJECTS_PATH))
            .map(str::to_owned)
            .collect();
        Self {
            profile_id: *update.profile_id.as_ref(),
            changes: Some(pb::ProfileChanges {
                projects: projects.map(|projects| project_ids(&projects.replacement)),
                name: name.map(|name| name.replacement.to_string()),
            }),
            update_mask: Some(FieldMask { paths }),
            preconditions: Some(pb::ProfilePreconditions {
                projects: projects.map(|projects| project_ids(&projects.observed)),
                name: name.map(|name| name.observed.to_string()),
            }),
        }
    }
}

fn project_ids(project_ids: &[ProjectId]) -> pb::ProfileProjectIds {
    pb::ProfileProjectIds {
        project_ids: project_ids.iter().map(ToString::to_string).collect(),
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProfileId, ProfileName, profiles::update::ObservedChange};

    use super::*;

    fn project_id(value: &str) -> ProjectId {
        ProjectId::try_new(value.to_owned()).unwrap()
    }

    fn profile_name(value: &str) -> ProfileName {
        ProfileName::try_new(value.to_owned()).unwrap()
    }

    #[test]
    fn each_update_selects_only_its_field_and_carries_what_was_observed() {
        let profile_id = ProfileId::try_new(7).unwrap();
        let projects = pb::UpdateProfileRequest::from(&ProfileUpdate::replace_projects(
            profile_id,
            ObservedChange {
                observed: vec![project_id("ONE"), project_id("TWO")],
                replacement: vec![project_id("TWO"), project_id("ONE")],
            },
        ));
        assert_eq!(projects.profile_id, 7);
        assert_eq!(projects.update_mask.unwrap().paths, ["projects"]);
        let changes = projects.changes.unwrap();
        assert_eq!(changes.projects.unwrap().project_ids, ["TWO", "ONE"]);
        assert_eq!(changes.name, None);
        let preconditions = projects.preconditions.unwrap();
        assert_eq!(preconditions.projects.unwrap().project_ids, ["ONE", "TWO"]);
        assert_eq!(preconditions.name, None);

        let rename = pb::UpdateProfileRequest::from(&ProfileUpdate::rename(
            profile_id,
            ObservedChange {
                observed: profile_name("work"),
                replacement: profile_name("job"),
            },
        ));
        assert_eq!(rename.update_mask.unwrap().paths, ["name"]);
        let changes = rename.changes.unwrap();
        assert_eq!(changes.name.as_deref(), Some("job"));
        assert_eq!(changes.projects, None);
        assert_eq!(rename.preconditions.unwrap().name.as_deref(), Some("work"));
    }
}
