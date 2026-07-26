use thiserror::Error;

use crate::{SessionName, SessionNameError};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabProfileName(String);

impl TabProfileName {
    pub fn try_new(value: impl Into<String>) -> Result<Self, TabProfileError> {
        let value = value.into().trim().to_string();
        if value.is_empty() {
            return Err(TabProfileError::BlankName);
        }

        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabProfile {
    name: TabProfileName,
    tabs: Vec<SessionName>,
    all_files_enabled: bool,
}

impl TabProfile {
    pub fn try_new(
        name: impl Into<String>,
        tabs: impl IntoIterator<Item = String>,
        all_files_enabled: bool,
    ) -> Result<Self, TabProfileError> {
        let name = TabProfileName::try_new(name)?;
        let tabs = tabs
            .into_iter()
            .map(|value| {
                SessionName::try_new(value.clone())
                    .map_err(|source| TabProfileError::InvalidSessionName { value, source })
            })
            .collect::<Result<Vec<_>, _>>()?;

        if let Some(tab) = tabs.iter().enumerate().find_map(|(index, tab)| {
            tabs[..index]
                .contains(tab)
                .then(|| tab.as_ref().to_string())
        }) {
            return Err(TabProfileError::DuplicateTab { name: tab });
        }

        Ok(Self {
            name,
            tabs,
            all_files_enabled,
        })
    }

    #[must_use]
    pub fn name(&self) -> &TabProfileName {
        &self.name
    }

    #[must_use]
    pub fn tabs(&self) -> &[SessionName] {
        &self.tabs
    }

    #[must_use]
    pub fn all_files_enabled(&self) -> bool {
        self.all_files_enabled
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TabProfiles {
    active: Option<TabProfileName>,
    profiles: Vec<TabProfile>,
}

impl TabProfiles {
    pub fn try_new(
        active: Option<String>,
        profiles: Vec<TabProfile>,
    ) -> Result<Self, TabProfilesError> {
        if let Some(name) = profiles.iter().enumerate().find_map(|(index, profile)| {
            profiles[..index]
                .iter()
                .any(|other| other.name == profile.name)
                .then(|| profile.name.as_str().to_string())
        }) {
            return Err(TabProfilesError::DuplicateProfile { name });
        }

        let active = active
            .map(|value| {
                let name = value.trim().to_string();
                TabProfileName::try_new(value)
                    .map_err(|_| TabProfilesError::ActiveProfileNotFound { name })
            })
            .transpose()?;
        if let Some(active) = &active
            && !profiles.iter().any(|profile| profile.name == *active)
        {
            return Err(TabProfilesError::ActiveProfileNotFound {
                name: active.as_str().to_string(),
            });
        }

        Ok(Self { active, profiles })
    }

    #[must_use]
    pub fn active(&self) -> Option<&TabProfileName> {
        self.active.as_ref()
    }

    #[must_use]
    pub fn profiles(&self) -> &[TabProfile] {
        &self.profiles
    }

    #[must_use]
    pub fn profile(&self, name: &str) -> Option<&TabProfile> {
        self.profiles
            .iter()
            .find(|profile| profile.name.as_str() == name)
    }
}

#[derive(Debug, Error)]
pub enum TabProfileError {
    #[error("profile name cannot be blank")]
    BlankName,
    #[error("duplicate tab in profile: {name}")]
    DuplicateTab { name: String },
    #[error("invalid terminal session name: {value}")]
    InvalidSessionName {
        value: String,
        #[source]
        source: SessionNameError,
    },
}

#[derive(Debug, Error)]
pub enum TabProfilesError {
    #[error("duplicate profile: {name}")]
    DuplicateProfile { name: String },
    #[error("active profile does not exist: {name}")]
    ActiveProfileNotFound { name: String },
}

#[cfg(test)]
mod tests {
    use super::{TabProfile, TabProfileError, TabProfileName, TabProfiles, TabProfilesError};

    #[test]
    fn profile_name_trims_and_rejects_blank_values() {
        assert_eq!(TabProfileName::try_new(" work ").unwrap().as_str(), "work");
        assert!(matches!(
            TabProfileName::try_new(" \t "),
            Err(TabProfileError::BlankName)
        ));
    }

    #[test]
    fn profile_accepts_unique_ordered_session_names() {
        let profile = TabProfile::try_new("work", ["one".into(), "two".into()], false).unwrap();

        assert_eq!(profile.name().as_str(), "work");
        assert_eq!(
            profile.tabs().iter().map(AsRef::as_ref).collect::<Vec<_>>(),
            ["one", "two"]
        );
    }

    #[test]
    fn profile_preserves_file_access_setting() {
        let disabled = TabProfile::try_new("work", Vec::new(), false).unwrap();
        let enabled = TabProfile::try_new("personal", Vec::new(), true).unwrap();

        assert!(!disabled.all_files_enabled());
        assert!(enabled.all_files_enabled());
    }

    #[test]
    fn profile_rejects_duplicate_normalized_tabs() {
        assert!(matches!(
            TabProfile::try_new("work", ["one".into(), " one ".into()], false),
            Err(TabProfileError::DuplicateTab { name }) if name == "one"
        ));
    }

    #[test]
    fn aggregate_rejects_duplicate_profile_names() {
        let profile = TabProfile::try_new("work", ["one".into()], false).unwrap();

        assert!(matches!(
            TabProfiles::try_new(None, vec![profile.clone(), profile]),
            Err(TabProfilesError::DuplicateProfile { name }) if name == "work"
        ));
    }

    #[test]
    fn aggregate_requires_an_active_profile_to_exist() {
        assert!(matches!(
            TabProfiles::try_new(Some("work".into()), Vec::new()),
            Err(TabProfilesError::ActiveProfileNotFound { name }) if name == "work"
        ));
    }

    #[test]
    fn aggregate_allows_an_empty_default_configuration() {
        assert_eq!(
            TabProfiles::default(),
            TabProfiles::try_new(None, Vec::new()).unwrap()
        );
    }
}
