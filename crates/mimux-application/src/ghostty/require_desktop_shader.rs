use anyhow::Context as _;
use mimux_models::ghostty::{Appearance, ShaderStack};

use super::ports::DesktopSettings;

#[cqrsy::query]
pub fn execute(appearance: &Appearance, settings: &impl DesktopSettings) -> anyhow::Result<()> {
    for shader in appearance.shaders.iter().flat_map(ShaderStack::paths) {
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
