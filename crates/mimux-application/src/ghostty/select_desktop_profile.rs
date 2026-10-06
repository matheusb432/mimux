use anyhow::Context as _;
use mimux_models::{Profile, ProfileId};

use super::ports::DesktopClient;

pub struct SelectDesktopProfile {
    pub requested: Option<String>,
    pub remembered: Option<i64>,
}

#[cqrsy::query]
pub async fn execute(
    query: SelectDesktopProfile,
    client: &impl DesktopClient,
) -> anyhow::Result<ProfileId> {
    let profiles = client.profiles().await?;
    if let Some(requested) = query.requested {
        return profiles
            .iter()
            .find(|profile| {
                profile.name().as_str() == requested || profile.id().to_string() == requested
            })
            .map(Profile::id)
            .context("requested desktop profile was not found");
    }
    if let Some(remembered) = query.remembered
        && let Some(profile) = profiles
            .iter()
            .find(|profile| *profile.id().as_ref() == remembered)
    {
        return Ok(profile.id());
    }
    client
        .active_profile()
        .await?
        .context("create a profile in Mimux first")
}

#[cfg(test)]
mod tests {
    use super::SelectDesktopProfile;
    use crate::ghostty::{
        select_desktop_profile,
        test_support::{Client, id},
    };

    #[tokio::test]
    async fn explicit_selection_precedes_remembered_then_active_profile() -> anyhow::Result<()> {
        let client = Client::new();
        for requested in ["Phone", "2"] {
            assert_eq!(
                select_desktop_profile::execute(
                    SelectDesktopProfile {
                        requested: Some(requested.to_owned()),
                        remembered: Some(1)
                    },
                    &client
                )
                .await?,
                id(2)
            );
        }
        assert_eq!(
            select_desktop_profile::execute(
                SelectDesktopProfile {
                    requested: None,
                    remembered: Some(2)
                },
                &client
            )
            .await?,
            id(2)
        );
        assert_eq!(
            select_desktop_profile::execute(
                SelectDesktopProfile {
                    requested: None,
                    remembered: Some(99)
                },
                &client
            )
            .await?,
            id(1)
        );
        assert!(
            select_desktop_profile::execute(
                SelectDesktopProfile {
                    requested: Some("Missing".to_owned()),
                    remembered: Some(1)
                },
                &client
            )
            .await
            .is_err()
        );
        Ok(())
    }
}
