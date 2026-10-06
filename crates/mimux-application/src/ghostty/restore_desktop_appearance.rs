use super::{
    Desktop,
    ports::{DesktopRenderer, DesktopSettings},
    require_desktop_shader,
};

pub enum RestoreDesktopAppearance {
    Reload,
    Shutdown,
}

/// Restores saved appearance after cancellation, expiry, or shutdown. A stopped renderer need
/// not be reloaded, but its configuration still needs restoring for the next launch.
#[cqrsy::command]
pub async fn execute(
    command: RestoreDesktopAppearance,
    desktop: &mut Desktop,
    renderer: &impl DesktopRenderer,
    settings: &impl DesktopSettings,
) -> anyhow::Result<()> {
    require_desktop_shader::execute(&desktop.saved.appearance, settings)?;
    settings.write_config(&desktop.saved.appearance)?;
    if matches!(command, RestoreDesktopAppearance::Reload) {
        renderer.reload().await?;
    }
    desktop.state.appearance = desktop.saved.appearance.clone();
    desktop.state.previewing = false;
    desktop.state.preview_owner = None;
    desktop.preview_deadline = None;
    Ok(())
}
