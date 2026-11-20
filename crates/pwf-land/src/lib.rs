//! Lands verified tasks from their Git worktree on the frontend's host, where the worktree is.
//!
//! It refuses a project whose landing is off, a dirty worktree, uncommitted changes in the main
//! checkout to files the branch changes, and a branch that cannot fast-forward main. It then
//! fast-forwards main and the peer boxes' main, or runs the project's landing command instead,
//! closes the tasks with the landed commit range, and empties and unregisters the worktree while
//! keeping its folder. `pwf task land` and the MCP child's `task_land` share it; the server only
//! stores the project's landing and closes the tasks.

mod git;
mod other_box;
mod program;
mod worktree;

use std::{fmt, path::PathBuf, time::Duration};

pub use git::GitError;
use git::{Git, MAIN_BRANCH, MAIN_REFERENCE};
pub use other_box::{OtherBoxSync, PeerSync, PeerSyncOutcome};
use program::Program;
pub use program::ProgramError;
use pwf_client::{
    ClientError, pb,
    project::{ProjectClient, ProjectLanding},
    task::TaskClient,
};
use pwf_models::{
    project::{ProjectId, ProjectLandingCommand},
    session::SessionTaskIds,
    task::{TaskId, TaskReport},
};
use worktree::LandingWorktree;
pub use worktree::WorktreeRemovalError;

/// Long enough for a landing command that checks the whole project before it lands.
const LAND_COMMAND_DURATION_MAX: Duration = Duration::from_mins(30);
/// Commit IDs land records and prints: as long as `pwf-mcp` claims record theirs.
const COMMIT_ID_LENGTH: usize = 12;
/// How many changed files a dirty-worktree refusal names.
const LISTED_CHANGES_MAX: usize = 10;

/// Lands the tasks of one session.
#[derive(Debug, Clone)]
pub struct LandRequest {
    pub task_ids: SessionTaskIds,
    pub report: TaskReport,
    /// The caller's working directory, whose worktree lands when none is on the tasks' branch.
    pub directory: PathBuf,
}

/// Everything a finished landing did; [`fmt::Display`] writes its one status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LandOutcome {
    pub branch: String,
    /// Main's commit after landing, cut to [`COMMIT_ID_LENGTH`] characters.
    pub main_commit: String,
    /// Commits the branch added to main, so a branch still in need of squashing shows.
    pub commit_count: u64,
    /// The project's landing command, when it landed the branch instead of pwf.
    pub command: Option<ProjectLandingCommand>,
    pub other_boxes: OtherBoxSync,
    pub tasks: Vec<TaskClosure>,
    pub checkout: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskClosure {
    Closed(TaskId),
    /// An earlier landing that stopped after closing it, or the agent, already closed it.
    AlreadyDone(TaskId),
}

impl fmt::Display for LandOutcome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "landed {} on main at {} ({} commit{}",
            self.branch,
            self.main_commit,
            self.commit_count,
            if self.commit_count == 1 { "" } else { "s" },
        )?;
        if let Some(command) = &self.command {
            write!(formatter, " by `{command}`")?;
        }
        formatter.write_str("); ")?;
        match &self.other_boxes {
            OtherBoxSync::NotConfigured => formatter.write_str("no other box configured")?,
            OtherBoxSync::Unconfigured(reason) => {
                write!(formatter, "other boxes not synced ({reason})")?;
            }
            OtherBoxSync::LeftToCommand => {
                formatter.write_str("other boxes left to the command")?;
            }
            OtherBoxSync::Peers(peers) => {
                let peers = peers.iter().map(ToString::to_string).collect::<Vec<_>>();
                formatter.write_str(&peers.join("; "))?;
            }
        }
        formatter.write_str("; ")?;
        let ids = |done: bool| {
            self.tasks
                .iter()
                .filter_map(|closure| match closure {
                    TaskClosure::Closed(id) if done => Some(id.to_string()),
                    TaskClosure::AlreadyDone(id) if !done => Some(id.to_string()),
                    TaskClosure::Closed(_) | TaskClosure::AlreadyDone(_) => None,
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let (closed, already_done) = (ids(true), ids(false));
        match (closed.is_empty(), already_done.is_empty()) {
            (false, true) => write!(formatter, "{closed} closed")?,
            (true, false) => write!(formatter, "{already_done} already done")?,
            _ => write!(formatter, "{closed} closed, {already_done} already done")?,
        }
        write!(
            formatter,
            "; worktree removed, continue in {}",
            self.checkout.display()
        )
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LandError {
    #[error("{context}: {source}")]
    Client {
        context: String,
        #[source]
        source: ClientError,
    },
    #[error("pwf-server returned an unexpected response: {0}")]
    UnexpectedResponse(String),
    #[error(
        "{id} is {status}; land closes active tasks, so activate it with `pwf task activate {id}` first"
    )]
    TaskNotActive { id: TaskId, status: &'static str },
    #[error(
        "landing is off for project {project}, so its work merges some other way, such as a pull request; to land its tasks with pwf, run `pwf project edit {project} --land builtin` or `pwf project edit {project} --land-command '<command>'`"
    )]
    LandingOff { project: ProjectId },
    #[error(
        "no worktree is on branch {branch}, and {} is not inside a task's worktree; run land from the task's worktree",
        directory.display()
    )]
    NoWorktree { branch: String, directory: PathBuf },
    #[error(
        "{} is the main checkout, and no worktree is on branch {branch}; run land from the task's worktree",
        checkout.display()
    )]
    InMainCheckout { checkout: PathBuf, branch: String },
    #[error("the worktree {} is not on a task branch", worktree.display())]
    NoTaskBranch { worktree: PathBuf },
    #[error("commit or drop the changes in {} first:\n{}", worktree.display(), changes.join("\n"))]
    WorktreeDirty {
        worktree: PathBuf,
        changes: Vec<String>,
    },
    #[error("the main checkout {} is on {}, not main; switch it back to main first", checkout.display(), branch.as_deref().unwrap_or("a detached HEAD"))]
    MainCheckoutOffMain {
        checkout: PathBuf,
        branch: Option<String>,
    },
    /// Uncommitted changes, including untracked files, to files the branch changes; the main
    /// checkout's other changes stay through the landing.
    #[error("commit or drop the main checkout {}'s changes to files {branch} changes first:\n{}", checkout.display(), changes.join("\n"))]
    MainCheckoutChangesOverlap {
        checkout: PathBuf,
        branch: String,
        changes: Vec<String>,
    },
    #[error(
        "{branch} cannot fast-forward main, which has commits it lacks; rebase it onto main (`git rebase main` in the worktree), verify it again, then land"
    )]
    BehindMain { branch: String },
    #[error(
        "{} already holds these artifacts from the worktree; rename them in the worktree, then land again:\n{}",
        artifacts.display(),
        clashes.iter().map(|clash| clash.display().to_string()).collect::<Vec<_>>().join("\n")
    )]
    ArtifactClash {
        artifacts: PathBuf,
        clashes: Vec<PathBuf>,
    },
    #[error("{action} {} failed: {source}", path.display())]
    Filesystem {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{0}; main did not move")]
    Git(#[from] GitError),
    #[error("the landing command `{command}` {failure}; main did not move")]
    CommandFailed {
        command: ProjectLandingCommand,
        failure: String,
    },
    #[error(
        "the landing command `{command}` finished, but main could not be read, so whether it landed is unknown: {failure}"
    )]
    MainUnreadable {
        command: ProjectLandingCommand,
        failure: String,
    },
    /// Main moved before land stopped.
    #[error(
        "land stopped after main moved to {main_commit}: {failure}; fix that, then run land again to finish"
    )]
    StoppedAfterMainMoved {
        main_commit: String,
        failure: String,
    },
    /// A step after main's fast-forward failed when the branch added nothing, so main kept its
    /// commit.
    #[error("{failure}; main did not move, so run land again to finish")]
    Stopped { failure: String },
}

impl LandError {
    fn after_main_moved(main_commit: &str, failure: impl fmt::Display) -> Self {
        Self::StoppedAfterMainMoved {
            main_commit: short(main_commit).to_string(),
            failure: failure.to_string(),
        }
    }
}

/// How the project lands, read from its record.
enum Landing {
    Builtin,
    Command(ProjectLandingCommand),
}

/// What the checks found, before anything moves.
struct Preflight {
    worktree: LandingWorktree,
    main_before: String,
    branch_head: String,
    commit_count: u64,
    artifacts: Vec<PathBuf>,
}

/// Lands the tasks' worktree; see the crate documentation for the steps.
///
/// # Errors
///
/// Returns [`LandError`] when a check refuses the landing before anything moves, when a step
/// fails, or, as [`LandError::StoppedAfterMainMoved`], when a step after main moved fails.
pub async fn land_tasks(
    tasks: &TaskClient,
    projects: &ProjectClient,
    request: LandRequest,
) -> Result<LandOutcome, LandError> {
    let git = Git;
    let active = active_tasks(tasks, &request.task_ids).await?;
    let project = projects
        .get_project(pb::GetProjectRequest {
            project: request.task_ids.project_id().to_string(),
            status: pb::ProjectStatusFilter::IncludingPaused as i32,
        })
        .await
        .map_err(|source| LandError::Client {
            context: format!("reading project {}", request.task_ids.project_id()),
            source,
        })?;
    let landing = match pwf_client::project::decode_project_landing(project.landing)
        .map_err(|error| LandError::UnexpectedResponse(error.to_string()))?
    {
        ProjectLanding::Off => {
            return Err(LandError::LandingOff {
                project: request.task_ids.project_id().clone(),
            });
        }
        ProjectLanding::Builtin => Landing::Builtin,
        ProjectLanding::Command(command) => Landing::Command(command),
    };
    let project_repository = project
        .source_value
        .as_deref()
        .and_then(pwf_client::project::expand_home)
        .filter(|source| source.is_dir());
    let worktree = worktree::locate(
        git,
        project_repository.as_deref(),
        &request.task_ids.branch(),
        &request.directory,
    )
    .await?;
    let preflight = check(git, worktree).await?;
    let checkout = preflight.worktree.checkout.clone();

    let (main_after, command) = match landing {
        Landing::Builtin => {
            git.run(
                &checkout,
                &["merge", "--ff-only", "--quiet", &preflight.branch_head],
            )
            .await?;
            (preflight.branch_head.clone(), None)
        }
        Landing::Command(command) => {
            let main_after = run_landing_command(git, &preflight, &command).await?;
            (main_after, Some(command))
        }
    };

    let stopped = |failure: &dyn fmt::Display| {
        if main_after == preflight.main_before {
            LandError::Stopped {
                failure: failure.to_string(),
            }
        } else {
            LandError::after_main_moved(&main_after, failure)
        }
    };
    let closures = close_tasks(
        tasks,
        &request,
        &active,
        &preflight.main_before,
        &main_after,
    )
    .await
    .map_err(|error| stopped(&error))?;
    let other_boxes = if command.is_some() {
        OtherBoxSync::LeftToCommand
    } else {
        let common_directory = git
            .common_directory(&checkout)
            .await
            .map_err(|error| stopped(&error))?;
        other_box::sync(
            projects.get_fleet().await,
            &checkout,
            &common_directory,
            &main_after,
        )
        .await
    };
    remove_worktree(git, &preflight, command.is_some())
        .await
        .map_err(|error| stopped(&error))?;
    Ok(LandOutcome {
        branch: preflight.worktree.branch,
        main_commit: short(&main_after).to_string(),
        commit_count: preflight.commit_count,
        command,
        other_boxes,
        tasks: closures,
        checkout,
    })
}

/// Reads each task's status: active ones close, done ones were closed by an earlier landing that
/// stopped, and any other status refuses the landing.
async fn active_tasks(
    client: &TaskClient,
    task_ids: &SessionTaskIds,
) -> Result<Vec<(TaskId, bool)>, LandError> {
    let mut tasks = Vec::with_capacity(task_ids.iter().len());
    for id in task_ids.iter() {
        let record = client
            .get_task_record(pb::GetTaskRecordRequest { id: id.to_string() })
            .await
            .map_err(|source| LandError::Client {
                context: format!("reading {id}"),
                source,
            })?
            .record
            .ok_or_else(|| LandError::UnexpectedResponse(format!("{id} has no record")))?;
        let active = match pb::TaskStatus::try_from(record.status) {
            Ok(pb::TaskStatus::Active) => true,
            Ok(pb::TaskStatus::Done) => false,
            Ok(pb::TaskStatus::Backlog) => {
                return Err(LandError::TaskNotActive {
                    id: id.clone(),
                    status: "in the backlog",
                });
            }
            Ok(pb::TaskStatus::Cancelled) => {
                return Err(LandError::TaskNotActive {
                    id: id.clone(),
                    status: "cancelled",
                });
            }
            Ok(pb::TaskStatus::Unspecified) | Err(_) => {
                return Err(LandError::UnexpectedResponse(format!(
                    "{id} has an unknown status"
                )));
            }
        };
        tasks.push((id.clone(), active));
    }
    Ok(tasks)
}

async fn check(git: Git, worktree: LandingWorktree) -> Result<Preflight, LandError> {
    let changes = git.changes(&worktree.path).await?;
    if !changes.is_empty() {
        return Err(LandError::WorktreeDirty {
            worktree: worktree.path,
            changes: listed(changes),
        });
    }
    let checkout = &worktree.checkout;
    let checkout_branch = git
        .run(checkout, &["symbolic-ref", "--quiet", "--short", "HEAD"])
        .await
        .ok();
    if checkout_branch.as_deref() != Some(MAIN_BRANCH) {
        return Err(LandError::MainCheckoutOffMain {
            checkout: checkout.clone(),
            branch: checkout_branch,
        });
    }
    let main_before = git.commit(checkout, MAIN_REFERENCE).await?;
    let branch_head = git
        .commit(checkout, &format!("refs/heads/{}", worktree.branch))
        .await?;
    if !git
        .is_ancestor(checkout, &main_before, &branch_head)
        .await?
    {
        return Err(LandError::BehindMain {
            branch: worktree.branch,
        });
    }
    let landed_files = git
        .changed_files(checkout, &main_before, &branch_head)
        .await?;
    let overlap: Vec<String> = git
        .uncommitted_files(checkout)
        .await?
        .into_iter()
        .filter(|file| landed_files.contains(&file.path))
        .map(|file| file.to_string())
        .collect();
    if !overlap.is_empty() {
        return Err(LandError::MainCheckoutChangesOverlap {
            checkout: checkout.clone(),
            branch: worktree.branch,
            changes: listed(overlap),
        });
    }
    let commit_count = git
        .run(
            checkout,
            &[
                "rev-list",
                "--count",
                &format!("{main_before}..{branch_head}"),
            ],
        )
        .await?
        .trim()
        .parse()
        .map_err(|error| GitError::Failed {
            arguments: "rev-list --count".to_string(),
            directory: checkout.clone(),
            message: format!("printed no count: {error}"),
        })?;
    let artifacts = worktree::ignored_artifacts(git, &worktree.path).await?;
    let clashes = worktree::artifact_clashes(checkout, &artifacts);
    if !clashes.is_empty() {
        return Err(LandError::ArtifactClash {
            artifacts: checkout.join(".artifacts"),
            clashes,
        });
    }
    Ok(Preflight {
        worktree,
        main_before,
        branch_head,
        commit_count,
        artifacts,
    })
}

fn listed(mut changes: Vec<String>) -> Vec<String> {
    let total = changes.len();
    if total > LISTED_CHANGES_MAX {
        changes.truncate(LISTED_CHANGES_MAX);
        changes.push(format!("and {} more", total - LISTED_CHANGES_MAX));
    }
    changes
}

/// Runs the command in the worktree, then requires main to contain the branch head, returning
/// main's commit.
async fn run_landing_command(
    git: Git,
    preflight: &Preflight,
    command: &ProjectLandingCommand,
) -> Result<String, LandError> {
    let finished = shell(command.as_ref())
        .directory(&preflight.worktree.path)
        .echo()
        .run()
        .await;
    let failure = match &finished {
        Ok(output) if output.status.success() => None,
        Ok(output) => Some(format!(
            "failed ({}): {}",
            output.status,
            output.failure_reason()
        )),
        Err(error) => Some(error.to_string()),
    };
    let checkout = &preflight.worktree.checkout;
    let main_after = git.commit(checkout, MAIN_REFERENCE).await;
    let moved = |main_after: &str| main_after != preflight.main_before;
    match (failure, main_after) {
        (Some(failure), Ok(main_after)) if moved(&main_after) => Err(LandError::after_main_moved(
            &main_after,
            format!("the landing command `{command}` {failure}"),
        )),
        (Some(failure), _) => Err(LandError::CommandFailed {
            command: command.clone(),
            failure,
        }),
        (None, Err(error)) => Err(LandError::MainUnreadable {
            command: command.clone(),
            failure: error.to_string(),
        }),
        (None, Ok(main_after)) => {
            if git
                .is_ancestor(checkout, &preflight.branch_head, &main_after)
                .await
                .map_err(|error| LandError::after_main_moved(&main_after, error))?
            {
                Ok(main_after)
            } else if moved(&main_after) {
                Err(LandError::after_main_moved(
                    &main_after,
                    format!(
                        "`{command}` finished, but main does not contain {}",
                        short(&preflight.branch_head)
                    ),
                ))
            } else {
                Err(LandError::CommandFailed {
                    command: command.clone(),
                    failure: format!("finished without landing {}", short(&preflight.branch_head)),
                })
            }
        }
    }
}

#[cfg(unix)]
fn shell(command: &str) -> Program {
    Program::new("sh", LAND_COMMAND_DURATION_MAX).arguments(["-c", command])
}

#[cfg(not(unix))]
fn shell(command: &str) -> Program {
    Program::new("cmd", LAND_COMMAND_DURATION_MAX).arguments(["/C", command])
}

async fn close_tasks(
    client: &TaskClient,
    request: &LandRequest,
    tasks: &[(TaskId, bool)],
    main_before: &str,
    main_after: &str,
) -> Result<Vec<TaskClosure>, String> {
    let commits: Vec<String> = (main_before != main_after)
        .then(|| format!("{}..{}", short(main_before), short(main_after)))
        .into_iter()
        .collect();
    let mut closures = Vec::with_capacity(tasks.len());
    for (id, active) in tasks {
        if !active {
            closures.push(TaskClosure::AlreadyDone(id.clone()));
            continue;
        }
        client
            .complete_task(pb::CompleteTaskRequest {
                id: id.to_string(),
                report: Some(request.report.to_string()),
                commits: commits.clone(),
                expected_revision: None,
            })
            .await
            .map_err(|error| format!("closing {id} failed: {error}"))?;
        closures.push(TaskClosure::Closed(id.clone()));
    }
    Ok(closures)
}

/// Removes the worktree, unless a landing command already did; then deletes the branch.
async fn remove_worktree(
    git: Git,
    preflight: &Preflight,
    by_command: bool,
) -> Result<(), WorktreeRemovalError> {
    let worktree = &preflight.worktree;
    let still_registered = !by_command
        || git
            .worktrees(&worktree.checkout)
            .await?
            .iter()
            .any(|entry| entry.path == worktree.path);
    if still_registered {
        worktree::remove(git, worktree, preflight.artifacts.clone()).await
    } else {
        worktree::delete_branch(git, &worktree.checkout, &worktree.branch).await
    }
}

fn short(commit: &str) -> &str {
    commit.get(..COMMIT_ID_LENGTH).unwrap_or(commit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome() -> LandOutcome {
        LandOutcome {
            branch: "alp1-alp2".to_string(),
            main_commit: "1a2b3c4d5e6f".to_string(),
            commit_count: 1,
            command: None,
            other_boxes: OtherBoxSync::NotConfigured,
            tasks: vec![
                TaskClosure::Closed("ALP-0001".parse().unwrap()),
                TaskClosure::AlreadyDone("ALP-0002".parse().unwrap()),
            ],
            checkout: "/src/alpha".into(),
        }
    }

    #[test]
    fn the_status_line_names_every_step() {
        assert_eq!(
            outcome().to_string(),
            "landed alp1-alp2 on main at 1a2b3c4d5e6f (1 commit); no other box configured; \
             ALP-0001 closed, ALP-0002 already done; worktree removed, continue in /src/alpha"
        );
        let landed_by_command = LandOutcome {
            commit_count: 3,
            command: Some("just land".parse().unwrap()),
            other_boxes: OtherBoxSync::LeftToCommand,
            tasks: vec![TaskClosure::Closed("ALP-0001".parse().unwrap())],
            ..outcome()
        };
        assert_eq!(
            landed_by_command.to_string(),
            "landed alp1-alp2 on main at 1a2b3c4d5e6f (3 commits by `just land`); other boxes \
             left to the command; ALP-0001 closed; worktree removed, continue in /src/alpha"
        );
    }
}
