//! `mimux project deliver`: delivers this box's build of the checkout holding the current
//! directory to the configured remote hosts, unless the project's build delivery is off. The
//! sibling `mimux-server deliver` does the delivery, with its output on this terminal.

use std::ffi::OsString;

use clap::Args;
use mimux_client::MimuxClient;
use mimux_models::{
    ProjectBuildDelivery, ProjectId,
    build_delivery::{ArtifactPath, BUILD_DELIVERY_SOURCE_ENVIRONMENT_VARIABLE},
    find_managed_project_for_directory,
};

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
};

#[derive(Debug, Args)]
#[command(
    after_long_help = r#"Each other box fetches this box's HEAD through the SSH alias named after this box
(remote.name), fast-forwards its checkout at the same path, receives the --artifact files
after checking that it can run them, and runs the install command there. A box whose checkout
or installed build has work this box lacks keeps its build unless --force installs this box's
build from a temporary worktree beside its checkout."#
)]
pub(crate) struct Arguments {
    /// Also install on a box whose checkout or installed build has commits or changes this box
    /// lacks, from a temporary worktree there.
    #[arg(long)]
    force: bool,
    /// File this box's install command built from HEAD, relative to the checkout root; repeat for
    /// several. A box that can run them receives them and installs them without compiling.
    #[arg(long = "artifact", value_name = "PATH", value_parser = parse_artifact_path)]
    artifacts: Vec<ArtifactPath>,
    /// Build HEAD on a box that cannot install this box's artifacts, instead of skipping it.
    #[arg(long)]
    build_there: bool,
    /// Report what each box would do, changing no box.
    #[arg(long)]
    dry_run: bool,
    /// Install command to run in the other box's checkout [default: just update].
    #[arg(last = true, value_name = "COMMAND")]
    install_command: Vec<String>,
}

fn parse_artifact_path(value: &str) -> Result<ArtifactPath, String> {
    ArtifactPath::try_new(value).map_err(|error| error.to_string())
}

/// Why this invocation changes no other box, before the server is asked anything.
pub(crate) fn nested_delivery() -> Option<Outcome> {
    std::env::var_os(BUILD_DELIVERY_SOURCE_ENVIRONMENT_VARIABLE).map(|source_box| {
        Outcome::success(format!(
            "other boxes not updated: box {} started this delivery",
            source_box.to_string_lossy()
        ))
    })
}

pub(crate) async fn run(client: &MimuxClient, arguments: Arguments) -> Result<Outcome, Error> {
    let directory = std::env::current_dir().map_err(|error| {
        Error::Unavailable(format!("the current directory is unreadable: {error}"))
    })?;
    let projects = super::list_projects(client).await?;
    if let Some(project) = find_managed_project_for_directory(&projects, &directory)
        && project.build_delivery() == ProjectBuildDelivery::Off
    {
        return Ok(Outcome::success(delivery_off_message(project.id())));
    }
    let server = crate::lifecycle::installed_server()?;
    let status = tokio::process::Command::new(&server)
        .arg("deliver")
        .args(server_arguments(&arguments))
        .status()
        .await
        .map_err(|error| {
            Error::Unexpected(format!("running `{}` failed: {error}", server.display()))
        })?;
    Ok(Outcome {
        code: if status.success() {
            ExitCode::Success
        } else {
            ExitCode::Unexpected
        },
        stdout: String::new(),
        stderr: String::new(),
    })
}

fn delivery_off_message(project: &ProjectId) -> String {
    format!(
        "build delivery is off for project {project}; no other box changed. Turn it on with \
         `mimux project edit {project} '{{\"build_delivery\":\"on\"}}'`"
    )
}

fn server_arguments(arguments: &Arguments) -> Vec<OsString> {
    let mut words = Vec::new();
    for (enabled, flag) in [
        (arguments.force, "--force"),
        (arguments.build_there, "--build-there"),
        (arguments.dry_run, "--dry-run"),
    ] {
        if enabled {
            words.push(OsString::from(flag));
        }
    }
    for artifact in &arguments.artifacts {
        words.push(OsString::from("--artifact"));
        words.push(artifact.as_path().as_os_str().to_owned());
    }
    if !arguments.install_command.is_empty() {
        words.push(OsString::from("--"));
        words.extend(arguments.install_command.iter().map(OsString::from));
    }
    words
}
