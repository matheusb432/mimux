use mimux_models::{ProfileName, ProfileProject, Profiles, ProjectId, ProjectMoveDirection};

use crate::entities::profiles::api::move_profile_project::MoveProfileProject;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ProfileNameInputError {
    Blank,
    Duplicate(String),
}

pub(super) fn validate_profile_name(
    profiles: &Profiles,
    profile_name_input: &str,
) -> Result<ProfileName, ProfileNameInputError> {
    let profile_name = ProfileName::try_new(profile_name_input.to_string())
        .map_err(|_| ProfileNameInputError::Blank)?;
    if profiles.profile(&profile_name).is_some() {
        return Err(ProfileNameInputError::Duplicate(
            profile_name.as_str().to_string(),
        ));
    }
    Ok(profile_name)
}

pub(super) fn move_command(
    profile_name: &ProfileName,
    projects: &[ProfileProject],
    position: usize,
    direction: ProjectMoveDirection,
) -> Option<MoveProfileProject> {
    let project_id = projects.get(position)?.id().clone();
    let adjacent_position = match direction {
        ProjectMoveDirection::Up => position.checked_sub(1)?,
        ProjectMoveDirection::Down => position.checked_add(1)?,
    };
    let adjacent_project_id = projects.get(adjacent_position)?.id().clone();

    Some(MoveProfileProject {
        profile_name: profile_name.clone(),
        project_id,
        position: position.try_into().ok()?,
        direction,
        adjacent_project_id,
    })
}

pub(super) fn move_command_from_profiles(
    profiles: &Profiles,
    profile_name: &ProfileName,
    project_id: &ProjectId,
    direction: ProjectMoveDirection,
) -> Option<MoveProfileProject> {
    let projects = profiles.profile(profile_name)?.projects();
    let position = projects
        .iter()
        .position(|candidate| candidate.id() == project_id)?;
    move_command(profile_name, projects, position, direction)
}

#[cfg(test)]
mod tests {
    use mimux_models::ProfileFileFilter;

    use super::*;

    fn project_id(value: &str) -> ProjectId {
        ProjectId::try_new(value).unwrap()
    }

    fn profile_projects() -> Vec<ProfileProject> {
        ["PRA", "PRB", "PRC"]
            .into_iter()
            .map(|project_id| {
                ProfileProject::new(
                    self::project_id(project_id),
                    mimux_models::ProjectAppearance::default(),
                )
            })
            .collect()
    }

    fn profile_name(value: &str) -> ProfileName {
        ProfileName::try_new(value).unwrap()
    }

    fn profiles(active_profile_name: Option<&str>, project_ids: Vec<&str>) -> Profiles {
        Profiles::try_new(
            active_profile_name.map(profile_name),
            vec![
                mimux_models::Profile::try_new(
                    profile_name("work"),
                    project_ids.into_iter().map(self::project_id),
                    ProfileFileFilter::ProfileProjects,
                )
                .unwrap(),
            ],
        )
        .unwrap()
    }

    #[test]
    fn profile_name_validation_trims_valid_names() {
        assert_eq!(
            validate_profile_name(&Profiles::default(), "  work  "),
            Ok(profile_name("work"))
        );
    }

    #[test]
    fn profile_name_validation_rejects_blank_and_duplicate_names() {
        let profiles = profiles(None, Vec::new());

        assert_eq!(
            validate_profile_name(&profiles, "   "),
            Err(ProfileNameInputError::Blank)
        );
        assert_eq!(
            validate_profile_name(&profiles, " work "),
            Err(ProfileNameInputError::Duplicate("work".into()))
        );
    }

    #[test]
    fn move_command_carries_the_upward_neighbor_and_observed_position() {
        assert_eq!(
            move_command(
                &profile_name("work"),
                &profile_projects(),
                1,
                ProjectMoveDirection::Up,
            ),
            Some(MoveProfileProject {
                profile_name: profile_name("work"),
                project_id: project_id("PRB"),
                position: 1,
                direction: ProjectMoveDirection::Up,
                adjacent_project_id: project_id("PRA"),
            })
        );
    }

    #[test]
    fn move_command_carries_the_downward_neighbor_and_observed_position() {
        assert_eq!(
            move_command(
                &profile_name("work"),
                &profile_projects(),
                1,
                ProjectMoveDirection::Down,
            ),
            Some(MoveProfileProject {
                profile_name: profile_name("work"),
                project_id: project_id("PRB"),
                position: 1,
                direction: ProjectMoveDirection::Down,
                adjacent_project_id: project_id("PRC"),
            })
        );
    }

    #[test]
    fn move_command_rejects_collection_boundaries() {
        assert_eq!(
            move_command(
                &profile_name("work"),
                &profile_projects(),
                0,
                ProjectMoveDirection::Up,
            ),
            None
        );
        assert_eq!(
            move_command(
                &profile_name("work"),
                &profile_projects(),
                2,
                ProjectMoveDirection::Down,
            ),
            None
        );
    }

    #[test]
    fn refreshed_move_command_uses_the_current_project_order() {
        let profiles = profiles(Some("work"), vec!["PRB", "PRC"]);

        assert_eq!(
            move_command_from_profiles(
                &profiles,
                &profile_name("work"),
                &project_id("PRC"),
                ProjectMoveDirection::Up,
            ),
            Some(MoveProfileProject {
                profile_name: profile_name("work"),
                project_id: project_id("PRC"),
                position: 1,
                direction: ProjectMoveDirection::Up,
                adjacent_project_id: project_id("PRB"),
            })
        );
    }
}
