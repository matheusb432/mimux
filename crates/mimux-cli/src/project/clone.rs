//! `mimux project clone`: clones the missing checkouts of managed projects from their git remotes.

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use clap::{ArgGroup, Args};
use mimux_client::MimuxClient;
use mimux_models::{
    Project, ProjectCheckoutSelection, ProjectCloneStep, ProjectGitRemote, ProjectId,
    select_clone_projects,
};
use serde::Serialize;
use wait_timeout::ChildExt as _;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
};

/// How long one `git clone` may run, prompts included, before it counts as failed.
const CLONE_DURATION_MAX: Duration = Duration::from_hours(1);

/// One managed project by its ID, or every managed project.
#[derive(Debug, Args)]
#[command(group(ArgGroup::new("selection").required(true).args(["project_id", "all"])))]
pub(crate) struct Arguments {
    /// Project ID.
    #[arg(value_parser = crate::cli::parse_project_id)]
    project_id: Option<ProjectId>,
    /// Clone every managed project, paused ones included, instead.
    #[arg(long)]
    all: bool,
    /// Report what would be cloned without cloning.
    #[arg(long)]
    dry_run: bool,
    /// Emit each project's outcome as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum CloneOutcome {
    Cloned,
    WouldClone,
    Present,
    NoRemote,
    Failed,
}

#[derive(Debug, Serialize)]
struct CloneReport {
    id: String,
    outcome: CloneOutcome,
    directory: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    remote: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

pub(crate) async fn run(client: &MimuxClient, arguments: Arguments) -> Result<Outcome, Error> {
    let selection = match arguments.project_id {
        Some(project_id) => ProjectCheckoutSelection::One(project_id),
        None => ProjectCheckoutSelection::All,
    };
    let projects = super::list_projects(client).await?;
    let selected = select_clone_projects(&projects, &selection)
        .map_err(|error| super::selection_error(&error))?
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let dry_run = arguments.dry_run;
    let reports = tokio::task::spawn_blocking(move || {
        selected
            .iter()
            .map(|project| clone_project(project, dry_run))
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|error| Error::Unexpected(format!("the clone worker failed: {error}")))?;
    let code = if reports
        .iter()
        .any(|report| matches!(report.outcome, CloneOutcome::Failed))
    {
        ExitCode::Unexpected
    } else {
        ExitCode::Success
    };
    if arguments.json {
        return Outcome::json(code, &reports);
    }
    Ok(Outcome::stdout(code, render(&reports, dry_run)))
}

fn clone_project(project: &Project, dry_run: bool) -> CloneReport {
    let directory = project.path().as_path();
    let report = |outcome, remote: Option<&ProjectGitRemote>, detail| CloneReport {
        id: project.id().to_string(),
        outcome,
        directory: directory.to_path_buf(),
        remote: remote.map(ToString::to_string),
        detail,
    };
    let exists = match directory.try_exists() {
        Ok(exists) => exists,
        Err(error) => {
            return report(
                CloneOutcome::Failed,
                project.git_remote(),
                Some(format!("inspecting {}: {error}", directory.display())),
            );
        }
    };
    match ProjectCloneStep::new(project, exists) {
        ProjectCloneStep::NoRemote => report(CloneOutcome::NoRemote, None, None),
        ProjectCloneStep::Present => report(CloneOutcome::Present, project.git_remote(), None),
        ProjectCloneStep::Clone(remote) if dry_run => {
            report(CloneOutcome::WouldClone, Some(remote), None)
        }
        ProjectCloneStep::Clone(remote) => match git_clone(remote, directory) {
            Ok(()) => report(CloneOutcome::Cloned, Some(remote), None),
            Err(detail) => report(CloneOutcome::Failed, Some(remote), Some(detail)),
        },
    }
}

/// Runs `git clone -- REMOTE DIRECTORY` with this terminal's input and git's messages on stderr,
/// so the user sees its progress and can answer its prompts.
fn git_clone(remote: &ProjectGitRemote, directory: &Path) -> Result<(), String> {
    if let Some(parent) = directory.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("creating {}: {error}", parent.display()))?;
    }
    eprintln!("Cloning {remote} into {}", directory.display());
    let mut child = Command::new("git")
        .arg("clone")
        .arg("--")
        .arg(remote.as_str())
        .arg(directory)
        .stdout(Stdio::from(std::io::stderr()))
        .spawn()
        .map_err(|error| format!("starting git: {error}"))?;
    let status = match child.wait_timeout(CLONE_DURATION_MAX) {
        Ok(Some(status)) => status,
        Ok(None) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "git clone ran past {} minutes",
                CLONE_DURATION_MAX.as_secs() / 60
            ));
        }
        Err(error) => return Err(format!("waiting for git: {error}")),
    };
    if status.success() {
        Ok(())
    } else {
        Err(format!("git clone failed with {status}"))
    }
}

fn render(reports: &[CloneReport], dry_run: bool) -> String {
    let mut lines = Vec::with_capacity(reports.len() + 1);
    let (mut cloned, mut present, mut no_remote, mut failed) = (0, 0, 0, 0);
    for report in reports {
        let id = &report.id;
        let directory = report.directory.display();
        let remote = report.remote.as_deref().unwrap_or_default();
        lines.push(match report.outcome {
            CloneOutcome::Cloned => {
                cloned += 1;
                format!("Cloned {id} into {directory}")
            }
            CloneOutcome::WouldClone => {
                cloned += 1;
                format!("Would clone {id}: git clone -- {remote} {directory}")
            }
            CloneOutcome::Present => {
                present += 1;
                format!("Kept {id}: {directory} exists")
            }
            CloneOutcome::NoRemote => {
                no_remote += 1;
                format!("Skipped {id}: no git remote")
            }
            CloneOutcome::Failed => {
                failed += 1;
                format!(
                    "Failed {id}: {}",
                    report.detail.as_deref().unwrap_or_default()
                )
            }
        });
    }
    let noun = if cloned == 1 { "project" } else { "projects" };
    let verb = if dry_run { "Would clone" } else { "Cloned" };
    lines.push(format!(
        "{verb} {cloned} {noun}, {present} present, {no_remote} without a remote, {failed} failed"
    ));
    lines.join("\n")
}
