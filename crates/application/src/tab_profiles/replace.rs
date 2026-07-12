//! `PUT /tab-profiles`: validate and replace the whole stored config.

use thiserror::Error;
use wire::TabProfilesConfig;

use crate::ports::TabProfilesRepo;

#[derive(Debug)]
pub struct ReplaceTabProfiles {
    pub config: TabProfilesConfig,
}

#[derive(Debug, Error)]
pub enum ReplaceTabProfilesError {
    #[error("duplicate profile name: {name}")]
    DuplicateProfile { name: String },
    #[error("active_profile {name} does not name a defined profile")]
    UnknownActiveProfile { name: String },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Handles [`ReplaceTabProfiles`] over the tab-profiles store.
#[cqrsy::handler(command)]
pub fn handle(
    repo: &impl TabProfilesRepo,
    command: ReplaceTabProfiles,
) -> Result<TabProfilesConfig, ReplaceTabProfilesError> {
    validate(&command.config)?;
    repo.save(&command.config)?;
    Ok(command.config)
}

fn validate(config: &TabProfilesConfig) -> Result<(), ReplaceTabProfilesError> {
    let mut seen = std::collections::HashSet::new();
    for profile in &config.profiles {
        if !seen.insert(profile.name.as_str()) {
            return Err(ReplaceTabProfilesError::DuplicateProfile {
                name: profile.name.clone(),
            });
        }
    }
    if let Some(active) = &config.active_profile
        && !config
            .profiles
            .iter()
            .any(|profile| &profile.name == active)
    {
        return Err(ReplaceTabProfilesError::UnknownActiveProfile {
            name: active.clone(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use cqrsy::Sender;
    use wire::{TabProfile, TabProfilesConfig};

    use super::*;
    use crate::{ports::TabProfilesRepo, testing::FakeTabProfilesRepo};

    fn work_config() -> TabProfilesConfig {
        TabProfilesConfig {
            active_profile: Some("work".into()),
            profiles: vec![TabProfile {
                name: "work".into(),
                tabs: vec!["proj-a".into()],
            }],
        }
    }

    #[test]
    fn rejects_duplicate_profile_names() {
        let err = ReplaceTabProfilesHandler {
            repo: FakeTabProfilesRepo::default(),
        }
        .send_now(ReplaceTabProfiles {
            config: TabProfilesConfig {
                active_profile: None,
                profiles: vec![
                    TabProfile {
                        name: "work".into(),
                        tabs: vec![],
                    },
                    TabProfile {
                        name: "work".into(),
                        tabs: vec![],
                    },
                ],
            },
        })
        .unwrap_err();

        assert!(matches!(
            err,
            ReplaceTabProfilesError::DuplicateProfile { name } if name == "work"
        ));
    }

    #[test]
    fn rejects_an_unknown_active_profile_with_the_existing_error_text() {
        let err = ReplaceTabProfilesHandler {
            repo: FakeTabProfilesRepo::default(),
        }
        .send_now(ReplaceTabProfiles {
            config: TabProfilesConfig {
                active_profile: Some("ghost".into()),
                profiles: vec![],
            },
        })
        .unwrap_err();

        assert!(matches!(
            err,
            ReplaceTabProfilesError::UnknownActiveProfile { ref name } if name == "ghost"
        ));
        assert_eq!(
            err.to_string(),
            "active_profile ghost does not name a defined profile"
        );
    }

    #[test]
    fn persists_and_returns_a_valid_config() {
        let repo = FakeTabProfilesRepo::default();
        let config = work_config();

        let got = ReplaceTabProfilesHandler { repo: repo.clone() }
            .send_now(ReplaceTabProfiles {
                config: config.clone(),
            })
            .unwrap();

        assert_eq!(got, config);
        assert_eq!(repo.load(), config);
    }
}
