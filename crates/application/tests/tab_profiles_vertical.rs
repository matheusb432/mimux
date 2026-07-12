use std::sync::{Arc, Mutex};

use application::{
    ports::TabProfilesRepo,
    tab_profiles::{
        add_tab::{AddActiveTab, AddActiveTabHandler},
        get::{GetTabProfiles, GetTabProfilesHandler},
        replace::{ReplaceTabProfiles, ReplaceTabProfilesError, ReplaceTabProfilesHandler},
        set_active::{SetActiveTabProfile, SetActiveTabProfileError, SetActiveTabProfileHandler},
    },
};
use cqrsy::Sender;
use wire::{TabProfile, TabProfilesConfig};

#[derive(Clone, Default)]
struct FakeTabProfilesRepo(Arc<Mutex<TabProfilesConfig>>);

impl FakeTabProfilesRepo {
    fn seeded(config: TabProfilesConfig) -> Self {
        Self(Arc::new(Mutex::new(config)))
    }
}

impl TabProfilesRepo for FakeTabProfilesRepo {
    fn load(&self) -> TabProfilesConfig {
        self.0.lock().unwrap().clone()
    }

    fn save(&self, config: &TabProfilesConfig) -> anyhow::Result<()> {
        *self.0.lock().unwrap() = config.clone();
        Ok(())
    }

    fn update(
        &self,
        mutate: &mut dyn FnMut(&mut TabProfilesConfig),
    ) -> anyhow::Result<TabProfilesConfig> {
        let mut guard = self.0.lock().unwrap();
        mutate(&mut guard);
        Ok(guard.clone())
    }
}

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
fn get_returns_the_stored_config() {
    let repo = FakeTabProfilesRepo::seeded(work_config());

    let got = GetTabProfilesHandler { repo }.send_now(GetTabProfiles);

    assert_eq!(got, work_config());
}

#[test]
fn replace_rejects_duplicate_profile_names_with_the_existing_error_text() {
    let repo = FakeTabProfilesRepo::default();
    let err = ReplaceTabProfilesHandler { repo }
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
        ReplaceTabProfilesError::DuplicateProfile { ref name } if name == "work"
    ));
    assert_eq!(err.to_string(), "duplicate profile name: work");
}

#[test]
fn replace_persists_and_returns_a_valid_config() {
    let repo = FakeTabProfilesRepo::default();
    let config = TabProfilesConfig {
        active_profile: Some("work".into()),
        profiles: vec![TabProfile {
            name: "work".into(),
            tabs: vec!["proj-a".into()],
        }],
    };

    let got = ReplaceTabProfilesHandler { repo: repo.clone() }
        .send_now(ReplaceTabProfiles {
            config: config.clone(),
        })
        .unwrap();

    assert_eq!(got, config);
    assert_eq!(repo.load(), config);
}

#[test]
fn set_active_returns_not_found_without_mutating_when_profile_is_unknown() {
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

#[test]
fn add_active_tab_appends_only_once_to_the_active_profile() {
    let repo = FakeTabProfilesRepo::seeded(TabProfilesConfig {
        active_profile: Some("work".into()),
        profiles: vec![TabProfile {
            name: "work".into(),
            tabs: vec!["proj-a".into()],
        }],
    });

    let handler = AddActiveTabHandler { repo: repo.clone() };
    let first = handler
        .send_now(AddActiveTab {
            tab: "proj-b".into(),
        })
        .unwrap();
    let second = handler
        .send_now(AddActiveTab {
            tab: "proj-b".into(),
        })
        .unwrap();

    assert_eq!(first.profiles[0].tabs, vec!["proj-a", "proj-b"]);
    assert_eq!(second.profiles[0].tabs, vec!["proj-a", "proj-b"]);
    assert_eq!(repo.load().profiles[0].tabs, vec!["proj-a", "proj-b"]);
}
