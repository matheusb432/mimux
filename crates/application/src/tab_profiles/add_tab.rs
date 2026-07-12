//! `POST /tab-profiles/active/tabs`: append one tab to the active profile.

use thiserror::Error;
use wire::TabProfilesConfig;

use crate::ports::TabProfilesRepo;

#[derive(Debug)]
pub struct AddActiveTab {
    pub tab: String,
}

#[derive(Debug, Error)]
pub enum AddActiveTabError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Handles [`AddActiveTab`] over the tab-profiles store.
#[cqrsy::handler(command)]
pub fn handle(
    repo: &impl TabProfilesRepo,
    command: AddActiveTab,
) -> Result<TabProfilesConfig, AddActiveTabError> {
    repo.update(&mut |config| {
        add_tab_to_active(config, &command.tab);
    })
    .map_err(AddActiveTabError::from)
}

fn add_tab_to_active(config: &mut TabProfilesConfig, tab: &str) -> bool {
    let Some(active) = config.active_profile.clone() else {
        return false;
    };
    let Some(profile) = config
        .profiles
        .iter_mut()
        .find(|profile| profile.name == active)
    else {
        return false;
    };
    if profile.tabs.iter().any(|existing| existing == tab) {
        return false;
    }
    profile.tabs.push(tab.to_string());
    true
}

#[cfg(test)]
mod tests {
    use cqrsy::Sender;
    use wire::{TabProfile, TabProfilesConfig};

    use super::*;
    use crate::{ports::TabProfilesRepo, testing::FakeTabProfilesRepo};

    fn active_work_config() -> TabProfilesConfig {
        TabProfilesConfig {
            active_profile: Some("work".into()),
            profiles: vec![TabProfile {
                name: "work".into(),
                tabs: vec!["proj-a".into()],
            }],
        }
    }

    #[test]
    fn appends_a_new_tab_to_the_active_profile() {
        let repo = FakeTabProfilesRepo::seeded(active_work_config());

        let got = AddActiveTabHandler { repo: repo.clone() }
            .send_now(AddActiveTab {
                tab: "proj-b".into(),
            })
            .unwrap();

        assert_eq!(got.profiles[0].tabs, vec!["proj-a", "proj-b"]);
        assert_eq!(repo.load().profiles[0].tabs, vec!["proj-a", "proj-b"]);
    }

    #[test]
    fn leaves_duplicate_tabs_unchanged() {
        let repo = FakeTabProfilesRepo::seeded(active_work_config());

        let got = AddActiveTabHandler { repo }
            .send_now(AddActiveTab {
                tab: "proj-a".into(),
            })
            .unwrap();

        assert_eq!(got.profiles[0].tabs, vec!["proj-a"]);
    }

    #[test]
    fn is_a_no_op_when_no_profile_is_active() {
        let repo = FakeTabProfilesRepo::seeded(TabProfilesConfig {
            active_profile: None,
            profiles: vec![TabProfile {
                name: "work".into(),
                tabs: vec!["proj-a".into()],
            }],
        });

        let got = AddActiveTabHandler { repo }
            .send_now(AddActiveTab {
                tab: "proj-b".into(),
            })
            .unwrap();

        assert_eq!(got.profiles[0].tabs, vec!["proj-a"]);
    }
}
