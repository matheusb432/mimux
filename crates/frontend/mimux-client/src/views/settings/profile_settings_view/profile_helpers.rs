use std::num::NonZeroUsize;

use mimux_models::{ProfileName, Profiles, ProjectIcon, SessionName};

use crate::entities::profiles::{
    MoveProfileProject, MoveProfileProjectDirection, PROJECT_ICON_OPTIONS, ProjectIconOption,
};

pub(super) const PROJECT_ICON_PAGE_SIZE: NonZeroUsize = NonZeroUsize::new(30).unwrap();

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ProfileNameError {
    Blank,
    Duplicate(String),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum ProjectIconFilter {
    #[default]
    All,
    Gaming,
    Food,
    Animals,
    Build,
}

impl ProjectIconFilter {
    pub(super) const ALL: [Self; 5] = [
        Self::All,
        Self::Gaming,
        Self::Food,
        Self::Animals,
        Self::Build,
    ];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Gaming => "Gaming",
            Self::Food => "Food",
            Self::Animals => "Animals",
            Self::Build => "Build",
        }
    }
}

pub(super) fn project_icon_matches(
    option: &ProjectIconOption,
    query: &str,
    filter: ProjectIconFilter,
) -> bool {
    (query.is_empty() || option.id.contains(query))
        && match filter {
            ProjectIconFilter::All => true,
            ProjectIconFilter::Gaming => icon_id_contains_any(
                option.id,
                &[
                    "badge",
                    "chess",
                    "crosshair",
                    "dice",
                    "game",
                    "goal",
                    "joystick",
                    "medal",
                    "puzzle",
                    "shield",
                    "sword",
                    "target",
                    "trophy",
                ],
            ),
            ProjectIconFilter::Food => icon_id_contains_any(
                option.id,
                &[
                    "apple",
                    "banana",
                    "cake",
                    "candy",
                    "carrot",
                    "cherry",
                    "coffee",
                    "cookie",
                    "cooking",
                    "croissant",
                    "egg",
                    "fish",
                    "grape",
                    "ice-cream",
                    "lemon",
                    "milk",
                    "pizza",
                    "popcorn",
                    "salad",
                    "sandwich",
                    "soup",
                    "utensils",
                    "wine",
                ],
            ),
            ProjectIconFilter::Animals => icon_id_contains_any(
                option.id,
                &[
                    "bird", "bug", "cat", "chicken", "cow", "dog", "fish", "horse", "paw", "pig",
                    "rabbit", "rat", "snail", "squirrel", "turtle", "worm",
                ],
            ),
            ProjectIconFilter::Build => icon_id_contains_any(
                option.id,
                &[
                    "braces",
                    "code",
                    "component",
                    "container",
                    "database",
                    "git",
                    "layers",
                    "package",
                    "server",
                    "settings",
                    "terminal",
                    "wrench",
                ],
            ),
        }
}

fn icon_id_contains_any(icon_id: &str, terms: &[&str]) -> bool {
    terms.iter().any(|term| icon_id.contains(term))
}

pub(super) fn project_icon_page(icon: &ProjectIcon) -> u32 {
    PROJECT_ICON_OPTIONS
        .iter()
        .position(|option| option.id == icon.as_str())
        .map(|position| position / PROJECT_ICON_PAGE_SIZE.get() + 1)
        .and_then(|page| u32::try_from(page).ok())
        .unwrap_or(1)
}

pub(super) fn validate_profile_name(
    profiles: &Profiles,
    profile_name_input: &str,
) -> Result<ProfileName, ProfileNameError> {
    let profile_name = ProfileName::try_new(profile_name_input.to_string())
        .map_err(|_| ProfileNameError::Blank)?;
    if profiles.profile(profile_name.as_str()).is_some() {
        return Err(ProfileNameError::Duplicate(
            profile_name.as_str().to_string(),
        ));
    }
    Ok(profile_name)
}

pub(super) fn move_command(
    profile_name: &str,
    project_session_names: &[SessionName],
    position: usize,
    direction: MoveProfileProjectDirection,
) -> Option<MoveProfileProject> {
    let project_session_name = project_session_names.get(position)?.clone();
    let adjacent_position = match direction {
        MoveProfileProjectDirection::Up => position.checked_sub(1)?,
        MoveProfileProjectDirection::Down => position.checked_add(1)?,
    };
    let adjacent_project_session_name = project_session_names.get(adjacent_position)?.clone();

    Some(MoveProfileProject {
        profile_name: ProfileName::try_new(profile_name).ok()?,
        project_session_name,
        position: position.try_into().ok()?,
        direction,
        adjacent_project_session_name,
    })
}

pub(super) fn move_command_from_profiles(
    profiles: &Profiles,
    profile_name: &str,
    project_session_name: &str,
    direction: MoveProfileProjectDirection,
) -> Option<MoveProfileProject> {
    let project_session_names = profiles.profile(profile_name)?.projects();
    let position = project_session_names
        .iter()
        .position(|candidate| candidate.as_ref() == project_session_name)?;
    move_command(profile_name, project_session_names, position, direction)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_session_names() -> Vec<SessionName> {
        ["proj-a", "proj-b", "proj-c"]
            .into_iter()
            .map(|project_session_name| {
                SessionName::try_new(project_session_name.to_string()).unwrap()
            })
            .collect()
    }

    fn profile_name(value: &str) -> ProfileName {
        ProfileName::try_new(value).unwrap()
    }

    fn profiles(active_profile_name: Option<&str>, project_session_names: Vec<&str>) -> Profiles {
        Profiles::try_new(
            active_profile_name.map(str::to_string),
            vec![
                mimux_models::Profile::try_new(
                    "work",
                    project_session_names.into_iter().map(str::to_string),
                    false,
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
            Err(ProfileNameError::Blank)
        );
        assert_eq!(
            validate_profile_name(&profiles, " work "),
            Err(ProfileNameError::Duplicate("work".into()))
        );
    }

    #[test]
    fn move_command_carries_the_upward_neighbor_and_observed_position() {
        assert_eq!(
            move_command(
                "work",
                &project_session_names(),
                1,
                MoveProfileProjectDirection::Up,
            ),
            Some(MoveProfileProject {
                profile_name: profile_name("work"),
                project_session_name: SessionName::try_new("proj-b".to_string()).unwrap(),
                position: 1,
                direction: MoveProfileProjectDirection::Up,
                adjacent_project_session_name: SessionName::try_new("proj-a".to_string()).unwrap(),
            })
        );
    }

    #[test]
    fn move_command_carries_the_downward_neighbor_and_observed_position() {
        assert_eq!(
            move_command(
                "work",
                &project_session_names(),
                1,
                MoveProfileProjectDirection::Down,
            ),
            Some(MoveProfileProject {
                profile_name: profile_name("work"),
                project_session_name: SessionName::try_new("proj-b".to_string()).unwrap(),
                position: 1,
                direction: MoveProfileProjectDirection::Down,
                adjacent_project_session_name: SessionName::try_new("proj-c".to_string()).unwrap(),
            })
        );
    }

    #[test]
    fn move_command_rejects_collection_boundaries() {
        assert_eq!(
            move_command(
                "work",
                &project_session_names(),
                0,
                MoveProfileProjectDirection::Up,
            ),
            None
        );
        assert_eq!(
            move_command(
                "work",
                &project_session_names(),
                2,
                MoveProfileProjectDirection::Down,
            ),
            None
        );
    }

    #[test]
    fn refreshed_move_command_uses_the_current_project_order() {
        let profiles = profiles(Some("work"), vec!["proj-b", "proj-c"]);

        assert_eq!(
            move_command_from_profiles(
                &profiles,
                "work",
                "proj-c",
                MoveProfileProjectDirection::Up,
            ),
            Some(MoveProfileProject {
                profile_name: profile_name("work"),
                project_session_name: SessionName::try_new("proj-c".to_string()).unwrap(),
                position: 1,
                direction: MoveProfileProjectDirection::Up,
                adjacent_project_session_name: SessionName::try_new("proj-b".to_string()).unwrap(),
            })
        );
    }
}
