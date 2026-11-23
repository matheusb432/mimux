use gtl_models::projects::{catalogue::ProjectId, scope::ProjectScopeFilter};
use gtl_wire::v1;

use crate::{
    cli::{
        Cli, ColorChoice, Command, DiffArgs, DiffRevisionArgs, DiffSub, DiffTarget, DiffTargetArgs,
        DiffTargetParseError, ManagedArgs, ManagedReadArgs, MergeArgs, ProjectCommand,
        ProjectScopeCommand, ProjectSettingsArgs, ProjectStatusArgs, PullArgs, PushArgs,
        ServerArgs, ServerCommand, StatusArgs, Theme,
    },
    commands::managed::{ManagedOptions, ManagedOutput, ManagedRun, PushOutcome, PushSummary},
    failure::{CommandFailure, Refusal, fail},
    server_client::ServerClient,
};

pub mod cli;
pub mod commands;
pub mod preprocess;

mod confirm;
mod diff_viewer_client;
mod failure;
mod github_cli;
mod output;
mod server_client;
#[cfg(test)]
mod testing;
mod viewer;

/// Process exit status. The values are stable and documented in `gtl --help`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum ExitCode {
    /// The operation succeeded, or the user declined its confirmation.
    Ok = 0,
    /// The operation ran and failed.
    Failed = 1,
    /// The arguments or input are invalid.
    Usage = 2,
    /// The repository, project, or settings state prevents the operation.
    Refused = 3,
    /// the git module is unreachable, busy, or timed out; retrying may succeed.
    Unavailable = 4,
}

#[must_use]
pub fn run(args: &[String]) -> ExitCode {
    let args = preprocess::normalize(args.to_vec());
    match Cli::parse_args(&args) {
        Ok(cli) => {
            if let Some(port) = cli.port {
                // SAFETY: gtl starts its runtimes and threads after parsing its arguments, so no
                // other thread reads the environment yet.
                unsafe {
                    std::env::set_var(gtl_client::instance::SERVER_PORT_VARIABLE, port.to_string());
                }
            }
            dispatch(cli.command)
        }
        Err(error) => render_clap_error(&error),
    }
}

fn render_clap_error(error: &clap::Error) -> ExitCode {
    use clap::error::ErrorKind;

    // clap routes help/version to stdout and genuine usage errors to stderr.
    let _ = error.print();
    match error.kind() {
        ErrorKind::DisplayHelp
        | ErrorKind::DisplayVersion
        | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => ExitCode::Ok,
        _ => ExitCode::Usage,
    }
}

fn dispatch(command: Command) -> ExitCode {
    match command {
        Command::Diff(args) => run_diff(args),
        Command::Tui(args) => run_diff_tui(*args),
        Command::Push(args) => run_push(args),
        Command::Pull(args) => run_pull(&args),
        Command::Project(args) => run_project(args.command),
        Command::Tag(args) => commands::tag::run(args.command, args.commits, args.state),
        Command::Status(args) => run_status(&args),
        Command::Prompt(args) => {
            commands::prompt::run(std::time::Duration::from_millis(args.deadline_ms))
        }
        Command::Ls(args) => run_project(ProjectCommand::Ls(args)),
        Command::Server(ServerArgs { command }) => run_server_ctl(&command),
        Command::Doctor(args) => match commands::doctor::run(&args) {
            Ok(exit) => exit,
            Err(error) => fail("doctor", &error),
        },
    }
}

fn run_diff(args: DiffArgs) -> ExitCode {
    match args.sub {
        Some(DiffSub::Tui(args)) => run_diff_tui(*args),
        Some(DiffSub::Merge(MergeArgs {
            repo_path,
            base,
            raw,
        })) => diff_exit(commands::merge_diff::run(repo_path, base.as_deref(), raw)),
        None => {
            let raw = args.raw;
            if let Some(patch) = &args.patch {
                return diff_exit(commands::text_diff::run(
                    patch,
                    args.target.name.as_deref(),
                    raw,
                ));
            }
            if let Some(origin) = args.remote {
                return diff_exit(commands::remote_diff::run(
                    &remote_diff_request(origin, args.target.revision.target, args.refresh),
                    args.target.name.as_deref(),
                    raw,
                ));
            }
            if let Some(theme) = args.target.set_theme {
                return run_set_theme(theme);
            }
            if args.target.scope.recursive {
                return run_recursive_diff(&args.target, raw, args.repository.id.as_ref());
            }
            let name = args.target.name.clone();
            match diff_target(args.target.revision) {
                Ok(target) => diff_exit(
                    commands::repository_path(args.repository.id.as_ref())
                        .and_then(|root| commands::diff::run(&root, &target, name.as_deref(), raw)),
                ),
                Err(error) => {
                    eprintln!("diff: {error}");
                    ExitCode::Usage
                }
            }
        }
    }
}

enum TerminalDiffSource {
    Repository {
        id: Option<ProjectId>,
        target: DiffTarget,
    },
    Patch(std::path::PathBuf),
    Remote(v1::ResolveRemoteDiffRequest),
}

fn terminal_diff_source(
    args: cli::DiffTuiArgs,
) -> Result<TerminalDiffSource, DiffTargetParseError> {
    if let Some(path) = args.patch {
        return Ok(TerminalDiffSource::Patch(path));
    }
    if let Some(origin) = args.remote {
        return Ok(TerminalDiffSource::Remote(remote_diff_request(
            origin,
            args.revision.target,
            args.refresh,
        )));
    }
    Ok(TerminalDiffSource::Repository {
        id: args.repository.id,
        target: diff_target(args.revision)?,
    })
}

fn remote_diff_request(
    origin: String,
    range: Option<String>,
    refresh: bool,
) -> v1::ResolveRemoteDiffRequest {
    v1::ResolveRemoteDiffRequest {
        origin,
        range: range.unwrap_or_default(),
        refresh,
    }
}

fn run_diff_tui(args: cli::DiffTuiArgs) -> ExitCode {
    use std::io::IsTerminal as _;

    let scope = if args.all {
        ProjectScopeFilter::All
    } else {
        ProjectScopeFilter::DefaultScope
    };
    let source = match terminal_diff_source(args) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("tui: {error}");
            return ExitCode::Usage;
        }
    };
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        eprintln!("tui: requires an interactive terminal on stdin and stdout");
        return ExitCode::Usage;
    }
    let launch = match source {
        TerminalDiffSource::Patch(path) => {
            commands::diff_tui::text_request(&path).map(gtl_tui::Launch::Comparison)
        }
        TerminalDiffSource::Remote(request) => {
            commands::diff_tui::remote_request(&request).map(gtl_tui::Launch::Comparison)
        }
        TerminalDiffSource::Repository {
            id: None,
            target: DiffTarget::Unpushed { pinned: None },
        } if scope == ProjectScopeFilter::All => Ok(commands::diff_tui::pending_launch()),
        TerminalDiffSource::Repository { id, target } => commands::repository_path(id.as_ref())
            .map(|root| {
                gtl_tui::Launch::Comparison(commands::diff_tui::repository_request(&root, &target))
            }),
    };
    gtl_stage_trace::mark!("client.launch.ready");
    match launch.and_then(|launch| commands::diff_tui::run(launch, scope)) {
        Ok(()) => ExitCode::Ok,
        Err(error) => fail("tui", &error),
    }
}

fn run_recursive_diff(target: &DiffTargetArgs, raw: bool, id: Option<&ProjectId>) -> ExitCode {
    diff_exit(commands::repository_path(id).and_then(|root| {
        commands::diff_subrepos::run_scan(root, target.revision.last, target.scope.worktrees, raw)
    }))
}

fn run_project(command: ProjectCommand) -> ExitCode {
    match command {
        ProjectCommand::Add(args) => match commands::project_add::run(args.payload, args.json) {
            Ok(output) => {
                println!("{output}");
                ExitCode::Ok
            }
            Err(error) => fail("project add", &error),
        },
        ProjectCommand::Ls(args) => managed_exit(&commands::managed::run_status(
            args.selection.filter(ProjectScopeFilter::DefaultScope),
            &managed_read_options(args.read),
        )),
        ProjectCommand::Pause(args) => {
            run_project_status(&args, commands::project_status::ProjectStatusAction::Pause)
        }
        ProjectCommand::Resume(args) => {
            run_project_status(&args, commands::project_status::ProjectStatusAction::Resume)
        }
        ProjectCommand::Push(args) => managed_exit(&commands::managed::run_push_all(
            args.selection.filter(ProjectScopeFilter::DefaultScopeOnly),
            &managed_options(args.managed),
        )),
        ProjectCommand::Pull(args) => managed_exit(&commands::managed::run_pull_all(
            args.selection.filter(ProjectScopeFilter::DefaultScope),
            &managed_options(args.managed),
        )),
        ProjectCommand::Diff(args) => {
            diff_exit(commands::canonical_working_directory().and_then(|root| {
                commands::diff_subrepos::run_managed_all(
                    root,
                    args.selection.filter(ProjectScopeFilter::DefaultScope),
                    args.raw,
                )
            }))
        }
        ProjectCommand::Scope(args) => run_project_scope(args.command),
        ProjectCommand::Settings(args) => run_project_settings(args),
    }
}

fn run_project_settings(args: ProjectSettingsArgs) -> ExitCode {
    use commands::project_settings::ProjectSettingsChange;

    let change = match ProjectSettingsChange::from_arguments(
        args.push_all,
        args.tag_patterns,
        args.default_tag_pattern,
        args.clear_tag_patterns,
    ) {
        Ok(change) => change,
        Err(error) => {
            eprintln!("project settings: {error}");
            return ExitCode::Usage;
        }
    };
    match commands::project_settings::run(&args.id, change, args.json) {
        Ok(output) => {
            println!("{output}");
            ExitCode::Ok
        }
        Err(error) => fail("project settings", &error),
    }
}

fn run_project_scope(command: ProjectScopeCommand) -> ExitCode {
    use commands::project_scope::{ProjectScopeAction, scope_from_arguments};

    let (action, json) = match command {
        ProjectScopeCommand::Show(output) => (ProjectScopeAction::Show, output.json),
        ProjectScopeCommand::Set(args) => match scope_from_arguments(args.ids) {
            Ok(scope) => (ProjectScopeAction::Set(scope), args.output.json),
            Err(error) => {
                eprintln!("project scope set: {error}");
                return ExitCode::Usage;
            }
        },
        ProjectScopeCommand::Clear(output) => (ProjectScopeAction::Clear, output.json),
    };
    match commands::project_scope::run(action, json) {
        Ok(output) => {
            println!("{output}");
            ExitCode::Ok
        }
        Err(error) => fail("project scope", &error),
    }
}

fn run_project_status(
    args: &ProjectStatusArgs,
    action: commands::project_status::ProjectStatusAction,
) -> ExitCode {
    match commands::project_status::run(action, &args.id, args.json) {
        Ok(output) => {
            println!("{output}");
            ExitCode::Ok
        }
        Err(error) => fail(action.command_name(), &error),
    }
}

fn run_push(args: PushArgs) -> ExitCode {
    let id = args.repository.id.as_ref();
    if args.recursive {
        return run_push_subrepos(args.yes, id);
    }
    if let Some(message) = args.message {
        return run_push_with_message(&message, args.yes, id);
    }
    match ServerClient::connect().and_then(|client| client.get_push_confirmation_requirement()) {
        Ok(settings) => run_push_current(args.yes, settings.push_confirmation_required, id),
        Err(error) => fail("push", &error),
    }
}

fn run_pull(args: &PullArgs) -> ExitCode {
    let result = commands::repository_path(args.repository.id.as_ref())
        .and_then(|root| commands::pull::run(&root, args.managed));
    match result {
        Ok(()) => ExitCode::Ok,
        Err(error) => fail("pull", &error),
    }
}

fn run_server_ctl(command: &ServerCommand) -> ExitCode {
    match commands::server_ctl::run(command) {
        Ok(message) => {
            println!("{message}");
            ExitCode::Ok
        }
        Err(error) => fail("gtl server", &error),
    }
}

fn run_set_theme(theme: Theme) -> ExitCode {
    let value_new = gtl_models::viewer::Theme::from(theme).to_string();
    let theme = match theme {
        Theme::Dark => v1::ViewerTheme::Dark,
        Theme::Mirage => v1::ViewerTheme::Mirage,
        Theme::Glacier => v1::ViewerTheme::Glacier,
        Theme::Graphite => v1::ViewerTheme::Graphite,
        Theme::Carbon => v1::ViewerTheme::Carbon,
    };
    match ServerClient::connect().and_then(|client| {
        client.set_viewer_theme(v1::SetViewerThemeRequest {
            theme: theme as i32,
        })
    }) {
        Ok(response) => {
            println!(
                "diff-artifact theme set to \"{value_new}\" in {}",
                response.configuration_path
            );
            ExitCode::Ok
        }
        Err(error) => fail("diff", &error),
    }
}

fn diff_target(args: DiffRevisionArgs) -> Result<DiffTarget, DiffTargetParseError> {
    if args.unpushed {
        Ok(DiffTarget::Unpushed { pinned: None })
    } else if let Some(base) = args.merge {
        Ok(DiffTarget::Merge {
            base: gtl_models::git::GitRevision::try_new(base)
                .map_err(|_| DiffTargetParseError::EmptyRevision)?,
            pinned: None,
        })
    } else {
        match args.last {
            Some(count) => Ok(DiffTarget::Last {
                count,
                pinned: None,
            }),
            None => match args.target {
                None => Ok(DiffTarget::Unpushed { pinned: None }),
                Some(value) if value.trim().is_empty() => Ok(DiffTarget::Unpushed { pinned: None }),
                Some(rev) if rev.ends_with("^!") => Ok(DiffTarget::Commit(
                    gtl_models::git::GitRevision::try_new(rev[..rev.len() - "^!".len()].to_owned())
                        .map_err(|_| DiffTargetParseError::EmptyRevision)?,
                )),
                Some(range) if range.contains("..") => Ok(DiffTarget::Range {
                    range: gtl_models::git::GitRange::try_new(range)
                        .map_err(|_| DiffTargetParseError::EmptyRange)?,
                    pinned: None,
                }),
                Some(rev) => Ok(DiffTarget::Base(
                    gtl_models::git::GitRevision::try_new(rev)
                        .map_err(|_| DiffTargetParseError::EmptyRevision)?,
                )),
            },
        }
    }
}

fn run_push_with_message(message: &str, yes: bool, id: Option<&ProjectId>) -> ExitCode {
    use crate::commands::sync;

    if message.trim().is_empty() {
        eprintln!("push: a non-empty commit message is required");
        return ExitCode::Usage;
    }

    let (client, target) = match plan_push(id) {
        Ok(planned) => planned,
        Err(error) => return fail("push", &error),
    };

    if target.pending.changed.is_zero() && target.pending.ahead.into_inner() == 0 {
        println!("Nothing to commit or push");
        return ExitCode::Ok;
    }
    if let Err(exit) = confirm::request("push", yes, &sync::confirmation(&target)) {
        return exit;
    }

    let result = match client.execute_repository_push(v1::ExecuteRepositoryPushRequest {
        target: Some(sync::push_target_to_grpc(&target)),
        mode: v1::RepositoryPushMode::CommitChanges as i32,
        message: Some(message.into()),
    }) {
        Ok(result) => result,
        Err(error) => return fail("push", &error),
    };
    finish_push_response(&result)
}

fn run_push_current(yes: bool, confirm: bool, id: Option<&ProjectId>) -> ExitCode {
    use crate::commands::sync;

    let (client, target) = match plan_push(id) {
        Ok(planned) => planned,
        Err(error) => return fail("push", &error),
    };

    if target.pending.ahead.into_inner() == 0 {
        println!("Already up to date");
        return ExitCode::Ok;
    }
    if let Err(exit) = confirm::request("push", yes || !confirm, &sync::push_confirmation(&target))
    {
        return exit;
    }

    let result = match client.execute_repository_push(v1::ExecuteRepositoryPushRequest {
        target: Some(sync::push_target_to_grpc(&target)),
        mode: v1::RepositoryPushMode::ExistingCommits as i32,
        message: None,
    }) {
        Ok(result) => result,
        Err(error) => return fail("push", &error),
    };
    finish_push_response(&result)
}

fn plan_push(id: Option<&ProjectId>) -> anyhow::Result<(ServerClient, commands::sync::PushTarget)> {
    let repository_path = commands::repository_path(id)?
        .to_string_lossy()
        .into_owned();
    let client = ServerClient::connect()?;
    let response =
        client.plan_repository_push(v1::PlanRepositoryPushRequest { repository_path })?;
    let target = match response
        .outcome
        .ok_or_else(|| anyhow::anyhow!("the git module returned no push plan outcome"))?
    {
        v1::plan_repository_push_response::Outcome::Ready(target) => {
            commands::sync::push_target_from_grpc(target)?
        }
        v1::plan_repository_push_response::Outcome::Refused(refusal) => {
            return Err(Refusal(refusal.detail).into());
        }
    };
    Ok((client, target))
}

fn finish_push_response(response: &v1::ExecuteRepositoryPushResponse) -> ExitCode {
    match v1::RepositoryPushStatus::try_from(response.status) {
        Ok(v1::RepositoryPushStatus::NoOp | v1::RepositoryPushStatus::Completed) => {
            println!("{}", output::sentence(&response.detail));
            ExitCode::Ok
        }
        Ok(status @ (v1::RepositoryPushStatus::Refused | v1::RepositoryPushStatus::Failed)) => {
            eprintln!("push: {}", response.detail);
            commands::sync::print_failure_progress(response.progress.as_ref());
            if status == v1::RepositoryPushStatus::Refused {
                ExitCode::Refused
            } else {
                ExitCode::Failed
            }
        }
        Ok(v1::RepositoryPushStatus::Unspecified) | Err(_) => {
            eprintln!("push: the git module returned an invalid push status");
            ExitCode::Failed
        }
    }
}

fn run_push_subrepos(yes: bool, id: Option<&ProjectId>) -> ExitCode {
    use crate::commands::push_subrepos::{
        confirmation, result_from_grpc, targets_from_grpc, targets_to_grpc,
    };

    let root = match commands::repository_path(id) {
        Ok(root) => root,
        Err(error) => return fail("push -r", &error),
    };

    let client = match ServerClient::connect() {
        Ok(client) => client,
        Err(error) => return fail("push -r", &error),
    };
    let plan = match client.plan_recursive_repository_push(v1::PlanRecursiveRepositoryPushRequest {
        root: root.to_string_lossy().into_owned(),
    }) {
        Ok(plan) => plan,
        Err(error) => return fail("push -r", &error),
    };
    let targets = match plan.outcome {
        Some(v1::plan_recursive_repository_push_response::Outcome::Ready(plan)) => {
            match targets_from_grpc(plan.targets) {
                Ok(targets) => targets,
                Err(error) => return fail("push -r", &error),
            }
        }
        Some(v1::plan_recursive_repository_push_response::Outcome::Refused(refusal)) => {
            eprintln!("push -r: {}", refusal.detail);
            return ExitCode::Refused;
        }
        None => {
            eprintln!("push -r: the git module returned no recursive-push plan outcome");
            return ExitCode::Failed;
        }
    };

    if !targets.iter().any(|target| {
        matches!(
            target.dest,
            gtl_models::repository::recursive_push::Dest::Push { .. }
        )
    }) {
        let reports = targets
            .iter()
            .map(|target| {
                use gtl_models::repository::recursive_push::{Dest, RepoOutcome, RepoReport};
                let outcome = match &target.dest {
                    Dest::Skip { reason } => RepoOutcome::Skipped(reason.clone()),
                    Dest::Push { .. } | Dest::Synced { .. } => RepoOutcome::UpToDate,
                };
                RepoReport {
                    label: target.label.clone(),
                    outcome,
                }
            })
            .collect();
        println!(
            "{}",
            format_push_subrepos_result(&gtl_models::repository::recursive_push::PushAllResult {
                status: gtl_models::repository::recursive_push::Status::Ok,
                reports,
            })
        );
        return ExitCode::Ok;
    }
    if let Err(exit) = confirm::request("push -r", yes, &confirmation(&targets)) {
        return exit;
    }

    let result =
        match client.execute_recursive_repository_push(v1::ExecuteRecursiveRepositoryPushRequest {
            targets: targets_to_grpc(&targets),
        }) {
            Ok(response) => match result_from_grpc(response) {
                Ok(result) => result,
                Err(error) => return fail("push -r", &error),
            },
            Err(error) => return fail("push -r", &error),
        };
    let detail = format_push_subrepos_result(&result);
    println!("{detail}");
    match result.status {
        gtl_models::repository::recursive_push::Status::Ok => ExitCode::Ok,
        gtl_models::repository::recursive_push::Status::Partial
        | gtl_models::repository::recursive_push::Status::Fail => ExitCode::Failed,
    }
}

fn format_push_subrepos_result(
    result: &gtl_models::repository::recursive_push::PushAllResult,
) -> String {
    use gtl_models::repository::recursive_push::RepoOutcome;

    let summary = PushSummary::from_outcomes(
        result.reports.iter().map(|report| match &report.outcome {
            RepoOutcome::Pushed => PushOutcome::Pushed,
            RepoOutcome::UpToDate => PushOutcome::UpToDate,
            RepoOutcome::Skipped(_) => PushOutcome::Skipped,
            RepoOutcome::Failed(_) => PushOutcome::Failed,
        }),
        false,
        0,
    );
    let rows = result
        .reports
        .iter()
        .map(|report| {
            let (status, detail) = match &report.outcome {
                RepoOutcome::Pushed => ("Pushed", ""),
                RepoOutcome::UpToDate => ("Up to date", ""),
                RepoOutcome::Skipped(reason) => ("Skipped", reason.as_str()),
                RepoOutcome::Failed(reason) => ("Failed", reason.as_str()),
            };
            [
                report.label.to_string(),
                status.to_string(),
                detail.to_string(),
            ]
        })
        .collect::<Vec<_>>();
    format!(
        "{}\n\n{}",
        output::table(
            ["Project", "Result", "Detail"],
            &rows,
            output::stdout_color()
        ),
        summary.render()
    )
}

fn run_status(args: &StatusArgs) -> ExitCode {
    let options = managed_read_options(args.read);
    let root = match commands::canonical_working_directory() {
        Ok(root) => root,
        Err(error) => return managed_exit(&status_path_error(&error)),
    };
    if args.worktree {
        managed_exit(&commands::managed::run_status_worktrees(
            &root, args.all, &options,
        ))
    } else if args.recursive {
        managed_exit(&commands::managed::run_status_recursive(&root, &options))
    } else {
        managed_exit(&commands::managed::run_status_current(&root, &options))
    }
}

fn status_path_error(error: &anyhow::Error) -> ManagedRun<commands::managed::StatusResult> {
    ManagedRun::failed(&CommandFailure::from_error(error), Some("status"))
}

fn managed_read_options(args: ManagedReadArgs) -> ManagedOptions {
    let color = match args.color {
        ColorChoice::Auto => output::stdout_color(),
        ColorChoice::Always => true,
        ColorChoice::Never => false,
    };

    ManagedOptions {
        dry: false,
        output: ManagedOutput::from_flags(args.json, color),
    }
}

fn managed_options(args: ManagedArgs) -> ManagedOptions {
    ManagedOptions {
        dry: args.dry,
        output: ManagedOutput::from_flags(args.json, output::stdout_color()),
    }
}

fn managed_exit<T>(run: &ManagedRun<T>) -> ExitCode {
    if !run.stdout.is_empty() {
        println!("{}", run.stdout);
    }
    if !run.stderr.is_empty() {
        eprintln!("{}", run.stderr);
    }
    run.exit
}

fn diff_exit(result: anyhow::Result<commands::diff::DiffOutcome>) -> ExitCode {
    match result {
        Ok(_) => ExitCode::Ok,
        Err(error) => CommandFailure::from_error(&error).report(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target_args(target: Option<&str>) -> DiffRevisionArgs {
        DiffRevisionArgs {
            unpushed: false,
            target: target.map(str::to_owned),
            last: None,
            merge: None,
        }
    }

    #[test]
    fn diff_target_maps_absent_and_blank_positionals_to_unpushed() {
        for target in [None, Some(""), Some("   ")] {
            assert_eq!(
                diff_target(target_args(target)).unwrap(),
                DiffTarget::Unpushed { pinned: None }
            );
        }
    }

    #[test]
    fn diff_target_distinguishes_exact_ranges_from_base_revisions() {
        assert_eq!(
            diff_target(target_args(Some("abc123..def456"))).unwrap(),
            DiffTarget::Range {
                range: gtl_models::git::GitRange::try_new("abc123..def456").unwrap(),
                pinned: None,
            }
        );
        assert_eq!(
            diff_target(target_args(Some("abc123"))).unwrap(),
            DiffTarget::Base(gtl_models::git::GitRevision::try_new("abc123").unwrap())
        );
    }

    #[test]
    fn diff_target_treats_a_caret_bang_suffix_as_a_single_commit() {
        assert_eq!(
            diff_target(target_args(Some("abc123^!"))).unwrap(),
            DiffTarget::Commit(gtl_models::git::GitRevision::try_new("abc123").unwrap())
        );
    }

    #[test]
    fn exit_code_values_are_stable() {
        assert_eq!(ExitCode::Ok as i32, 0);
        assert_eq!(ExitCode::Failed as i32, 1);
        assert_eq!(ExitCode::Usage as i32, 2);
        assert_eq!(ExitCode::Refused as i32, 3);
        assert_eq!(ExitCode::Unavailable as i32, 4);
    }

    #[test]
    fn no_args_and_help_exit_ok() {
        assert_eq!(run(&[]), ExitCode::Ok);
        assert_eq!(run(&["--help".into()]), ExitCode::Ok);
    }

    #[test]
    fn version_flag_exits_ok() {
        assert_eq!(run(&["--version".into()]), ExitCode::Ok);
    }

    #[test]
    fn unknown_command_is_usage() {
        assert_eq!(run(&["bogus".into()]), ExitCode::Usage);
    }
}
