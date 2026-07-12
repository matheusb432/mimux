//! `POST /tab-profiles/active`: switch the active profile by name.

use thiserror::Error;
use wire::TabProfilesConfig;

use crate::ports::TabProfilesRepo;

#[derive(Debug)]
pub struct SetActiveTabProfile {
    pub profile: String,
}

#[derive(Debug, Error)]
pub enum SetActiveTabProfileError {
    #[error("profile not found: {name}")]
    ProfileNotFound { name: String },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Handles [`SetActiveTabProfile`] over the tab-profiles store.
#[cqrsy::handler(command)]
pub fn handle(
    repo: &impl TabProfilesRepo,
    command: SetActiveTabProfile,
) -> Result<TabProfilesConfig, SetActiveTabProfileError> {
    let mut found = false;
    let config = repo.update(&mut |config| {
        found = set_active(config, &command.profile);
    })?;
    if found {
        Ok(config)
    } else {
        Err(SetActiveTabProfileError::ProfileNotFound {
            name: command.profile,
        })
    }
}

fn set_active(config: &mut TabProfilesConfig, profile: &str) -> bool {
    if !config
        .profiles
        .iter()
        .any(|candidate| candidate.name == profile)
    {
        return false;
    }
    config.active_profile = Some(profile.to_string());
    true
}

#[cfg(test)]
mod tests {
    use cqrsy::Sender;
    use wire::{TabProfile, TabProfilesConfig};

    use super::*;
    use crate::{ports::TabProfilesRepo, testing::FakeTabProfilesRepo};

    fn work_config() -> TabProfilesConfig {
        TabProfilesConfig {
            active_profile: None,
            profiles: vec![TabProfile {
                name: "work".into(),
                tabs: vec!["proj-a".into()],
            }],
        }
    }

    #[test]
    fn switches_to_an_existing_profile() {
        let repo = FakeTabProfilesRepo::seeded(work_config());

        let got = SetActiveTabProfileHandler { repo: repo.clone() }
            .send_now(SetActiveTabProfile {
                profile: "work".into(),
            })
            .unwrap();

        assert_eq!(got.active_profile.as_deref(), Some("work"));
        assert_eq!(repo.load().active_profile.as_deref(), Some("work"));
    }

    #[test]
    fn leaves_the_config_unchanged_when_the_profile_is_unknown() {
        let repo = FakeTabProfilesRepo::seeded(work_config());

        let err = SetActiveTabProfileHandler { repo: repo.clone() }
            .send_now(SetActiveTabProfile {
                profile: "ghost".into(),
            })
            .unwrap_err();

        assert!(matches!(
            err,
            SetActiveTabProfileError::ProfileNotFound { name } if name == "ghost"
        ));
        assert_eq!(repo.load().active_profile, None);
    }
}
