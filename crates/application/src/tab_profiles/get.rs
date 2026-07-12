//! `GET /tab-profiles`: return the stored config, defaulting when the file is
//! missing or unreadable.

use wire::TabProfilesConfig;

use crate::ports::TabProfilesRepo;

#[derive(Debug)]
pub struct GetTabProfiles;

/// Handles [`GetTabProfiles`] over the tab-profiles store.
#[cqrsy::handler(query, infallible)]
pub fn handle(repo: &impl TabProfilesRepo, _query: GetTabProfiles) -> TabProfilesConfig {
    repo.load()
}

#[cfg(test)]
mod tests {
    use cqrsy::Sender;
    use wire::{TabProfile, TabProfilesConfig};

    use super::*;
    use crate::testing::FakeTabProfilesRepo;

    #[test]
    fn returns_the_stored_config() {
        let repo = FakeTabProfilesRepo::seeded(TabProfilesConfig {
            active_profile: Some("work".into()),
            profiles: vec![TabProfile {
                name: "work".into(),
                tabs: vec!["proj-a".into()],
            }],
        });

        let got = GetTabProfilesHandler { repo }.send_now(GetTabProfiles);

        assert_eq!(
            got,
            TabProfilesConfig {
                active_profile: Some("work".into()),
                profiles: vec![TabProfile {
                    name: "work".into(),
                    tabs: vec!["proj-a".into()],
                }],
            }
        );
    }
}
