use std::{path::Path, process::Stdio, time::Duration};

use anyhow::Context as _;

use super::{
    config_home,
    control::{self, GhosttyProxy},
    controller,
    renderer::GhosttyRenderer,
    settings::Settings,
};

pub async fn start(
    bus: &zbus::Connection,
    port: u16,
    binary: &Path,
    settings: &Settings,
    original_config: &Path,
) -> anyhow::Result<(tokio::process::Child, GhosttyRenderer)> {
    let log = super::settings::create_log(&settings.directory.join("ghostty.log"))?;
    let original_config = if original_config.is_absolute() {
        original_config.to_owned()
    } else {
        std::env::current_dir()?.join(original_config)
    };
    if let Some(user) = dirs::config_dir() {
        config_home::mirror(&user, &settings.xdg_config_directory())
            .context("linking your configuration into the renderer's")?;
    }
    let mut command = renderer_command(binary, settings)?;
    command
        .arg(format!(
            "--config-file={}",
            settings.config_path().display()
        ))
        .env("GHOSTTY_CONTROL", "1")
        .env("GHOSTTY_CONTROL_OWNER", controller::name(port))
        .env(
            "MIMUX_GHOSTTY_SHADER_DIR",
            dirs::config_dir()
                .context("configuration directory unavailable")?
                .join("ghostty/shaders"),
        )
        .env("MIMUX_CONFIG", original_config)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .kill_on_drop(true);
    let mut child = command.spawn().context("starting managed Ghostty")?;
    let ghostty = control::connect(bus, port).await?;
    wait_for_control(&mut child, &ghostty, settings).await?;
    Ok((
        child,
        GhosttyRenderer::new(ghostty, port, settings.executable.clone()),
    ))
}

/// Runs the bundle against the desktop's isolated configuration home and shared libraries.
pub(super) fn renderer_command(
    binary: &Path,
    settings: &Settings,
) -> anyhow::Result<tokio::process::Command> {
    let binary = binary.canonicalize()?;
    let mut command = tokio::process::Command::new(&binary);
    command
        .env("XDG_CONFIG_HOME", settings.xdg_config_directory())
        .env_remove("GHOSTTY_RESOURCES_DIR");
    if let Some(bundle) = binary.parent().and_then(std::path::Path::parent) {
        let mut paths = vec![bundle.join("lib")];
        if let Some(existing) = std::env::var_os("LD_LIBRARY_PATH") {
            paths.extend(std::env::split_paths(&existing));
        }
        command.env("LD_LIBRARY_PATH", std::env::join_paths(paths)?);
    }
    Ok(command)
}

async fn wait_for_control(
    child: &mut tokio::process::Child,
    ghostty: &GhosttyProxy<'_>,
    settings: &Settings,
) -> anyhow::Result<()> {
    tokio::time::timeout(
        Duration::from_secs(20),
        wait_until_ready(child, ghostty, settings),
    )
    .await
    .context("Ghostty control did not start; use the patched build and inspect ghostty.log")?
}

async fn wait_until_ready(
    child: &mut tokio::process::Child,
    ghostty: &GhosttyProxy<'_>,
    settings: &Settings,
) -> anyhow::Result<()> {
    loop {
        if let Some(status) = child.try_wait()? {
            anyhow::bail!(
                "Ghostty exited ({status}); see {}",
                settings.directory.join("ghostty.log").display()
            );
        }
        match ghostty.list_tabs().await {
            Ok((version, tabs)) if !tabs.is_empty() => {
                return control::require_protocol(version);
            }
            _ => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}
