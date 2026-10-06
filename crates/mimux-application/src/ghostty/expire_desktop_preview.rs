use std::time::Instant;

use super::{
    Desktop,
    ports::{DesktopRenderer, DesktopSettings},
    restore_desktop_appearance::{self, RestoreDesktopAppearance},
};

#[cqrsy::command]
pub async fn execute(
    now: Instant,
    desktop: &mut Desktop,
    renderer: &impl DesktopRenderer,
    settings: &impl DesktopSettings,
) -> anyhow::Result<()> {
    if desktop
        .preview_deadline
        .is_some_and(|deadline| deadline <= now)
    {
        restore_desktop_appearance::execute(
            RestoreDesktopAppearance::Reload,
            desktop,
            renderer,
            settings,
        )
        .await?;
    }
    Ok(())
}
