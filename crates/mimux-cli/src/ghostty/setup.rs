use std::path::PathBuf;

use clap::Args;

#[derive(Debug, Args)]
#[command(
    after_help = "Requires Linux x86_64, Docker with an accessible daemon, curl, git, tar, and GNU coreutils.\nDownloads checksum-pinned source and builds in Docker; no Mimux checkout, Rust, or Just is needed.\nSaves ghostty.binary only after installation succeeds. Existing bundles remain available.\nThe first setup for a port copies Ghostty's configuration directory, so the desktop starts with your fonts, theme, shaders, and keybindings.\nImporting needs the port's desktop stopped and clears appearance choices made in the picker."
)]
pub(super) struct SetupArgs {
    /// Bundle root. Defaults to the local user data directory under mimux/ghostty.
    #[arg(long)]
    directory: Option<PathBuf>,
    /// Build cache. Defaults to the user cache directory under mimux/ghostty.
    #[arg(long)]
    cache_dir: Option<PathBuf>,
    /// Keep the desktop's current Ghostty configuration instead of importing one.
    #[arg(long, conflicts_with_all = ["reimport", "import_from"])]
    no_import: bool,
    /// Replace an earlier import with a fresh copy.
    #[arg(long)]
    reimport: bool,
    /// Ghostty configuration directory to import, replacing an earlier import. Defaults to
    /// `$XDG_CONFIG_HOME/ghostty`.
    #[arg(long, value_name = "DIRECTORY")]
    import_from: Option<PathBuf>,
}

#[cfg(target_os = "linux")]
enum ImportPlan {
    Import {
        source: mimux_infra::ghostty::config_import::GhosttyConfigDirectory,
        settings: mimux_infra::ghostty::settings::Settings,
    },
    KeepEarlier,
    NotFound(PathBuf),
    Skip,
}

#[cfg(target_os = "linux")]
pub(super) async fn run(
    port: mimux_models::connections::ConfiguredServerPort,
    arguments: SetupArgs,
    configuration: &mut crate::config::UserConfig,
) -> Result<crate::output::Outcome, crate::error::Error> {
    use std::fmt::Write as _;

    use mimux_application::ghostty::clear_desktop_appearance;
    use mimux_infra::ghostty::config_import;

    use crate::error::Error;

    let unavailable = |error: anyhow::Error| Error::Unavailable(format!("{error:#}"));
    let plan = import_plan(&arguments, configuration.path(), port)?;
    if matches!(plan, ImportPlan::Import { .. }) && desktop_running(port).await {
        return Err(Error::Unavailable(format!(
            "the Ghostty desktop for port {port} is running; stop it with `mimux ghostty stop` before importing, or pass --no-import"
        )));
    }
    let directory = arguments
        .directory
        .map_or_else(super::binary::directory, Ok)?;
    let cache = arguments.cache_dir.map_or_else(
        || {
            directories::BaseDirs::new()
                .map(|directories| directories.cache_dir().join("mimux/ghostty"))
                .ok_or_else(|| {
                    Error::Unavailable(
                        "the user cache directory is unavailable; pass --cache-dir".to_owned(),
                    )
                })
        },
        Ok,
    )?;
    let binary = tokio::task::spawn_blocking(move || {
        mimux_infra::ghostty::setup::install(&directory, &cache)
    })
    .await
    .map_err(|error| Error::Unexpected(format!("Ghostty setup stopped: {error}")))?
    .map_err(unavailable)?;
    let mut message = format!(
        "Ghostty installed at `{}`.\nSaved ghostty.binary in `{}`.\n",
        binary.display(),
        configuration.path().display(),
    );
    configuration.save_ghostty_binary(binary)?;
    let settings = mimux_infra::ghostty::settings::Settings::new(configuration.path(), port.get())
        .map_err(unavailable)?;
    mimux_infra::ghostty::desktop_entry::install(port.get(), &settings, configuration.path())
        .map_err(unavailable)?;
    match plan {
        ImportPlan::Import { source, settings } => {
            config_import::import(&source, &settings).map_err(unavailable)?;
            clear_desktop_appearance::execute((), &settings).map_err(unavailable)?;
            let _ = writeln!(
                message,
                "Imported Ghostty configuration from `{}`.",
                source.as_path().display()
            );
        }
        ImportPlan::KeepEarlier => {
            message.push_str(
                "Kept the earlier Ghostty configuration import; pass --reimport to replace it.\n",
            );
        }
        ImportPlan::NotFound(source) => {
            let _ = writeln!(
                message,
                "No Ghostty configuration in `{}`; the desktop uses Ghostty's defaults.",
                source.display()
            );
        }
        ImportPlan::Skip => {}
    }
    message.push_str("Run `mimux ghostty open` or use the application launcher to start it.");
    Ok(crate::output::Outcome::success(message))
}

#[cfg(target_os = "linux")]
fn import_plan(
    arguments: &SetupArgs,
    configuration: &std::path::Path,
    port: mimux_models::connections::ConfiguredServerPort,
) -> Result<ImportPlan, crate::error::Error> {
    use mimux_infra::ghostty::{
        config_import::{self, GhosttyConfigDirectory},
        settings::Settings,
    };

    use crate::error::Error;

    if arguments.no_import {
        return Ok(ImportPlan::Skip);
    }
    let explicit = arguments.reimport || arguments.import_from.is_some();
    let source = arguments
        .import_from
        .clone()
        .or_else(config_import::default_source)
        .ok_or_else(|| {
            Error::Unavailable(
                "the user configuration directory is unavailable; pass --import-from or --no-import"
                    .to_owned(),
            )
        })?;
    let located = GhosttyConfigDirectory::locate(source.clone()).map_err(|error| {
        Error::Unavailable(format!(
            "reading Ghostty configuration at `{}` failed: {error}",
            source.display()
        ))
    })?;
    if explicit && located.is_none() {
        return Err(Error::InvalidInvocation(format!(
            "`{}` holds no Ghostty configuration (config or config.ghostty)",
            source.display()
        )));
    }
    let settings = Settings::new(configuration, port.get())
        .map_err(|error| Error::Unavailable(format!("{error:#}")))?;
    if !explicit && config_import::has_import(&settings) {
        return Ok(ImportPlan::KeepEarlier);
    }
    Ok(match located {
        Some(source) => ImportPlan::Import { source, settings },
        None => ImportPlan::NotFound(source),
    })
}

#[cfg(target_os = "linux")]
async fn desktop_running(port: mimux_models::connections::ConfiguredServerPort) -> bool {
    mimux_infra::ghostty::controller::send(port.get(), mimux_wire::ghostty::Action::State)
        .await
        .is_ok()
}
