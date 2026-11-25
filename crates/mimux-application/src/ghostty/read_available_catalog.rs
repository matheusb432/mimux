use anyhow::Context as _;
use mimux_models::{Profile, ProfileId, terminal_catalog::TerminalCatalog};

use super::ports::DesktopClient;

pub struct AvailableCatalog {
    pub profile_id: ProfileId,
    pub catalog: TerminalCatalog,
}

/// Reads the profile's catalog or, when that profile was deleted, that of the server's active
/// profile, else of its first one.
#[cqrsy::query]
pub async fn execute(
    profile_id: ProfileId,
    client: &impl DesktopClient,
) -> anyhow::Result<AvailableCatalog> {
    match client.catalog(profile_id).await {
        Ok(catalog) if lists(&catalog.profiles, profile_id) => Ok(AvailableCatalog {
            profile_id,
            catalog,
        }),
        Ok(catalog) => read_replacement(&catalog.profiles, client).await,
        Err(error) => {
            let profiles = client.profiles().await?;
            if lists(&profiles, profile_id) {
                return Err(error);
            }
            read_replacement(&profiles, client).await
        }
    }
}

async fn read_replacement(
    profiles: &[Profile],
    client: &impl DesktopClient,
) -> anyhow::Result<AvailableCatalog> {
    let profile_id = match client.active_profile().await? {
        Some(active) => active,
        None => profiles
            .first()
            .map(Profile::id)
            .context("create a profile in Mimux first")?,
    };
    Ok(AvailableCatalog {
        profile_id,
        catalog: client.catalog(profile_id).await?,
    })
}

fn lists(profiles: &[Profile], profile_id: ProfileId) -> bool {
    profiles.iter().any(|profile| profile.id() == profile_id)
}
