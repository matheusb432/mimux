use leptos_i18n::td_string;
use mimux_i18n::{Locale, profile_create_duplicate_name};
use mimux_models::{Profile, ProfileName, ProfileNameError};
use thiserror::Error;

#[derive(Debug, Error)]
pub(super) enum ProfileNameInputError {
    #[error(transparent)]
    Invalid(#[from] ProfileNameError),
    #[error("profile already exists: {0}")]
    Duplicate(ProfileName),
}

/// The name a profile takes, unless it is blank or one of `others` has it.
pub(super) fn validate_profile_name(
    others: &[Profile],
    profile_name_input: &str,
) -> Result<ProfileName, ProfileNameInputError> {
    let profile_name = ProfileName::try_new(profile_name_input.to_string())?;
    if others.iter().any(|profile| profile.name() == &profile_name) {
        return Err(ProfileNameInputError::Duplicate(profile_name));
    }
    Ok(profile_name)
}

pub(super) fn profile_name_input_error(locale: Locale, error: &ProfileNameInputError) -> String {
    match error {
        ProfileNameInputError::Invalid(ProfileNameError::Blank) => {
            td_string!(locale, profile_create.blank_name).to_owned()
        }
        ProfileNameInputError::Duplicate(existing) => {
            profile_create_duplicate_name(locale, existing.as_str())
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProfileFileFilter, ProfileId, ProjectId};

    use super::*;

    fn project_id(value: &str) -> ProjectId {
        ProjectId::try_new(value.to_owned()).unwrap()
    }

    fn profile_name(value: &str) -> ProfileName {
        ProfileName::try_new(value.to_owned()).unwrap()
    }

    fn profile_id() -> ProfileId {
        ProfileId::try_new(1).unwrap()
    }

    fn profiles(project_ids: Vec<&str>) -> Vec<Profile> {
        vec![
            Profile::try_new(
                profile_id(),
                profile_name("work"),
                project_ids.into_iter().map(self::project_id),
                ProfileFileFilter::ProfileProjects,
                mimux_models::profiles::appearance::ProfileAppearance::try_new(
                    "folder-git-2",
                    "#f47700",
                )
                .unwrap(),
            )
            .unwrap(),
        ]
    }

    #[test]
    fn profile_name_validation_trims_valid_names() {
        assert_eq!(
            validate_profile_name(&[], "  work  ").unwrap(),
            profile_name("work")
        );
    }

    #[test]
    fn profile_name_validation_rejects_blank_and_duplicate_names() {
        let profiles = profiles(Vec::new());

        assert!(matches!(
            validate_profile_name(&profiles, "   "),
            Err(ProfileNameInputError::Invalid(ProfileNameError::Blank))
        ));
        assert!(matches!(
            validate_profile_name(&profiles, " work "),
            Err(ProfileNameInputError::Duplicate(name)) if name.as_str() == "work"
        ));
    }
}
