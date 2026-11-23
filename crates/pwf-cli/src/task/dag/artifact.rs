use std::{
    io::Write as _,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use clap::Args;
use pwf_client::task::TaskClient;
use pwf_models::settings::TaskStatusColors;

use super::DagQueryArguments;

mod layout;
mod scene;

#[derive(Args, Debug)]
pub(super) struct Arguments {
    #[command(flatten)]
    query: DagQueryArguments,
    /// Write the scene to PATH, replacing an existing file, instead of printing it.
    #[arg(short = 'o', long = "output", value_name = "PATH")]
    output_path: Option<PathBuf>,
}

pub(super) async fn run(
    arguments: &Arguments,
    task_status_colors: TaskStatusColors,
    client: &TaskClient,
) -> anyhow::Result<String> {
    let task_dag = arguments.query.fetch(client).await?;
    let scene = scene::render_scene(&task_dag, arguments.query.node_field(), task_status_colors)
        .context("cannot encode the Excalidraw scene")?;
    match &arguments.output_path {
        None => Ok(scene),
        Some(output_path) => {
            write_scene(output_path, &scene)?;
            Ok(output_path.display().to_string())
        }
    }
}

/// Temporary files default to owner-only access; a scene is a document, so it gets the access a
/// shell redirection would give it.
fn scene_file_builder() -> tempfile::Builder<'static, 'static> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    builder
}

/// Writes through a temporary sibling so a failed write leaves any earlier scene intact.
fn write_scene(output_path: &Path, scene: &str) -> anyhow::Result<()> {
    let directory = match output_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let mut temporary_file = scene_file_builder()
        .tempfile_in(directory)
        .with_context(|| format!("cannot create a file in {}", directory.display()))?;
    temporary_file
        .write_all(scene.as_bytes())
        .and_then(|()| temporary_file.write_all(b"\n"))
        .with_context(|| format!("cannot write {}", output_path.display()))?;
    temporary_file
        .persist(output_path)
        .with_context(|| format!("cannot write {}", output_path.display()))?;
    Ok(())
}
