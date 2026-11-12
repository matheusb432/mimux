use anyhow::Context as _;
use mimux_models::ghostty::{Appearance, DesktopWindow, ShaderStack};

use super::ports::DesktopSettings;

#[cqrsy::query]
pub fn execute(appearance: &Appearance, settings: &impl DesktopSettings) -> anyhow::Result<()> {
    let stacks = DesktopWindow::ALL
        .into_iter()
        .filter_map(|window| appearance.get(window).shaders.as_ref());
    for shader in stacks.flat_map(ShaderStack::paths) {
        let path = shader.as_ref();
        let size = settings
            .shader_file_size(path)?
            .with_context(|| format!("shader `{}` must be a file", path.display()))?;
        anyhow::ensure!(
            size <= 4 * 1024 * 1024,
            "shader `{}` is larger than 4 MiB",
            path.display()
        );
    }
    Ok(())
}
