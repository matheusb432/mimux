use mimux_models::ghostty::PreviewOwner;

use super::{Desktop, ports::DesktopSettings, require_desktop_shader};

#[cqrsy::command]
pub fn execute(
    owner: &PreviewOwner,
    desktop: &mut Desktop,
    settings: &impl DesktopSettings,
) -> anyhow::Result<()> {
    desktop.require_preview_owner(owner)?;
    require_desktop_shader::execute(&desktop.appearance, settings)?;
    let mut saved = desktop.saved.clone();
    saved.appearance = desktop.appearance.clone();
    settings.save(&saved)?;
    desktop.saved = saved;
    desktop.preview_deadline = None;
    desktop.previewing = false;
    desktop.preview_owner = None;
    "Appearance saved. Opacity may require restarting the desktop on some compositors."
        .clone_into(&mut desktop.message);
    Ok(())
}
