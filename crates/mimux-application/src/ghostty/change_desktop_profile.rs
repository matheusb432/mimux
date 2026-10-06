use anyhow::Context as _;
use mimux_models::ProfileId;

use super::{
    Desktop, get_desktop_catalog,
    ports::{DesktopClient, DesktopSettings},
};

#[cqrsy::command]
pub async fn execute(
    profile_id: ProfileId,
    desktop: &mut Desktop,
    client: &impl DesktopClient,
    settings: &impl DesktopSettings,
) -> anyhow::Result<()> {
    let catalog = get_desktop_catalog::execute(profile_id, client).await?;
    anyhow::ensure!(
        catalog
            .profiles
            .iter()
            .any(|entry| entry.id == *profile_id.as_ref()),
        "desktop profile no longer exists; select another profile"
    );
    if profile_id == desktop.profile_id {
        return Ok(());
    }
    let mut saved = desktop.saved.clone();
    saved.profile = Some(*profile_id.as_ref());
    let generation = desktop
        .generation
        .checked_add(1)
        .context("desktop generation overflow")?;
    settings.save(&saved)?;
    desktop.saved = saved;
    desktop.generation = generation;
    desktop.profile_id = profile_id;
    desktop.state.profile = *profile_id.as_ref();
    desktop.state.catalog = catalog;
    desktop.state.tabs.clear();
    desktop.state.connected = false;
    "Switching profile…".clone_into(&mut desktop.state.message);
    Ok(())
}
