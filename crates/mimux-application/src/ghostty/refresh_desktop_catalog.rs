use anyhow::Context as _;

use super::{
    Desktop, change_desktop_profile,
    ports::{DesktopClient, DesktopSettings},
    read_available_catalog::{self, AvailableCatalog},
};

/// Reads the selected profile's catalog again after profiles or projects changed on the server,
/// or moves the desktop to the profile that replaces a deleted selected one.
#[cqrsy::command]
pub async fn execute(
    _command: (),
    desktop: &mut Desktop,
    client: &impl DesktopClient,
    settings: &impl DesktopSettings,
) -> anyhow::Result<()> {
    let AvailableCatalog {
        profile_id,
        catalog,
    } = read_available_catalog::execute(desktop.profile_id, client).await?;
    if profile_id == desktop.profile_id {
        desktop.catalog = catalog;
        return Ok(());
    }
    change_desktop_profile::execute(profile_id, desktop, client, settings)
        .await
        .context("the selected profile was deleted")
}

#[cfg(test)]
mod tests {
    use mimux_models::ProfileId;

    use crate::ghostty::{
        refresh_desktop_catalog,
        test_support::{Settings, fixture, id, profile},
    };

    #[tokio::test]
    async fn another_clients_profile_edit_shows_in_the_catalog() -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        fixture
            .client
            .profiles
            .lock()
            .unwrap()
            .push(profile(3, "Travel", &["ALP"]));
        let settings = Settings::new();

        refresh_desktop_catalog::execute((), &mut fixture.desktop, &fixture.client, &settings)
            .await?;

        let names: Vec<_> = fixture
            .desktop
            .catalog()
            .profiles
            .iter()
            .map(|profile| profile.name().to_string())
            .collect();
        assert_eq!(names, ["Work", "Phone", "Travel"]);
        assert_eq!(fixture.desktop.subscription().profile_id, id(1));
        Ok(())
    }

    #[tokio::test]
    async fn a_deleted_selected_profile_gives_way_to_the_active_or_first_one() -> anyhow::Result<()>
    {
        for active in [Some(id(2)), None] {
            moves_from_the_deleted_profile(active).await?;
        }
        Ok(())
    }

    async fn moves_from_the_deleted_profile(active: Option<ProfileId>) -> anyhow::Result<()> {
        let mut fixture = fixture().await?;
        let generation = fixture.desktop.subscription().generation;
        fixture
            .client
            .profiles
            .lock()
            .unwrap()
            .retain(|profile| profile.id() != id(1));
        fixture.client.active = active;
        let settings = Settings::new();

        refresh_desktop_catalog::execute((), &mut fixture.desktop, &fixture.client, &settings)
            .await?;

        let subscription = fixture.desktop.subscription();
        assert_eq!(subscription.profile_id, id(2));
        assert!(subscription.generation > generation);
        Ok(())
    }
}
