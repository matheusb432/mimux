//! `mimux project export`: archives a managed project's working tree, or every active project
//! that includes itself in full exports, as tar+zstd.

use std::path::{Path, PathBuf};

use clap::Args;
use mimux_client::MimuxClient;
use mimux_models::{
    PROJECT_EXPORT_DIRECTORY_NAME, Project, ProjectArchiveCompressionLevel, ProjectId,
    find_managed_project_containing, full_export_file_name, full_export_member_name,
    project_archive_file_name, select_full_export_projects, select_managed_project,
};

use super::archive::{collect_files, human_size, write_outer_tar, write_project_archive};
use crate::{error::Error, output::Outcome};

const BYTES_PER_MEGABYTE: u64 = 1024 * 1024;

/// One managed project, the one holding the current directory by default, or every active
/// project that includes itself in full exports.
#[derive(Debug, Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "clap arguments mirror independent command-line flags"
)]
pub(crate) struct Arguments {
    /// Project ID; without one, the managed project holding the current directory.
    #[arg(value_parser = crate::cli::parse_project_id)]
    project_id: Option<ProjectId>,
    /// Export every active project that includes itself in full exports, without Git history,
    /// as one tar of per-project archives.
    #[arg(long, conflicts_with = "project_id")]
    all: bool,
    /// Archive path; defaults to a dated name under ~/mimux-exports.
    #[arg(short, long, value_name = "PATH")]
    output: Option<PathBuf>,
    /// Leave out Git history.
    #[arg(long, conflicts_with = "all")]
    no_git: bool,
    /// zstd compression level, 1 through 22.
    #[arg(long, value_name = "LEVEL", default_value = "19", value_parser = parse_level)]
    level: ProjectArchiveCompressionLevel,
    /// Largest working tree, in MiB, to archive without --force.
    #[arg(
        long,
        value_name = "MIB",
        default_value_t = 100,
        conflicts_with = "all"
    )]
    max_size: u64,
    /// Archive a working tree larger than --max-size.
    #[arg(short, long, conflicts_with = "all")]
    force: bool,
    /// Report what the archive would hold without writing it.
    #[arg(long)]
    dry_run: bool,
}

fn parse_level(value: &str) -> Result<ProjectArchiveCompressionLevel, String> {
    let value = value
        .parse::<i32>()
        .map_err(|error| format!("compression level must be a number: {error}"))?;
    ProjectArchiveCompressionLevel::try_new(value).map_err(|error| error.to_string())
}

/// The inputs both export forms share, resolved before any filesystem work.
struct ExportPlan {
    home: PathBuf,
    date: jiff::civil::Date,
    current_directory: PathBuf,
}

impl ExportPlan {
    fn resolve() -> Result<Self, Error> {
        Ok(Self {
            home: std::env::home_dir()
                .ok_or_else(|| Error::Unavailable("the home directory is unknown".to_owned()))?,
            date: jiff::Zoned::now().date(),
            current_directory: std::env::current_dir().map_err(|error| {
                Error::Unavailable(format!("the current directory is unreadable: {error}"))
            })?,
        })
    }

    fn output(&self, explicit: Option<&Path>, default_name: String) -> PathBuf {
        explicit.map_or_else(
            || {
                self.home
                    .join(PROJECT_EXPORT_DIRECTORY_NAME)
                    .join(default_name)
            },
            |output| self.current_directory.join(output),
        )
    }
}

pub(crate) async fn run(client: &MimuxClient, arguments: Arguments) -> Result<Outcome, Error> {
    let plan = ExportPlan::resolve()?;
    let projects = super::list_projects(client).await?;
    if arguments.all {
        let selected = select_full_export_projects(&projects)
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let output = plan.output(
            arguments.output.as_deref(),
            full_export_file_name(plan.date),
        );
        return blocking(move || export_all(&selected, &plan.home, &output, &arguments)).await;
    }
    let project = match &arguments.project_id {
        Some(project_id) => select_managed_project(&projects, project_id)
            .map_err(|error| super::selection_error(&error))?,
        None => find_managed_project_containing(&projects, &plan.current_directory).ok_or_else(
            || {
                Error::NotFound(
                    "the current directory is outside every managed project; name a project ID"
                        .to_owned(),
                )
            },
        )?,
    }
    .clone();
    let output = plan.output(
        arguments.output.as_deref(),
        project_archive_file_name(plan.date, &project),
    );
    blocking(move || export_one(&project, &output, &arguments)).await
}

async fn blocking(
    work: impl FnOnce() -> Result<Outcome, Error> + Send + 'static,
) -> Result<Outcome, Error> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| Error::Unexpected(format!("the export worker failed: {error}")))?
}

fn export_one(project: &Project, output: &Path, arguments: &Arguments) -> Result<Outcome, Error> {
    let target = project.path().as_path();
    if !target.is_dir() {
        return Err(Error::NotFound(format!(
            "{} has no checkout at {}; clone it with `mimux project clone {}`",
            project.id(),
            target.display(),
            project.id()
        )));
    }
    let files = collect_files(target, output).map_err(|error| unexpected(&error))?;
    eprintln!(
        "{} files, {} to archive",
        files.file_count(),
        human_size(files.input_size_bytes)
    );
    let input_size_bytes_max = arguments.max_size.saturating_mul(BYTES_PER_MEGABYTE);
    if files.input_size_bytes > input_size_bytes_max && !arguments.force {
        return Err(Error::Conflict(format!(
            "{} of working tree exceeds --max-size {} MiB; re-run with --force to archive it",
            human_size(files.input_size_bytes),
            arguments.max_size
        )));
    }
    let history = if arguments.no_git {
        "without Git history"
    } else {
        "with Git history"
    };
    if arguments.dry_run {
        return Ok(Outcome::success(format!(
            "Would write {} ({} files, {}, {history})",
            output.display(),
            files.file_count(),
            human_size(files.input_size_bytes)
        )));
    }
    write_project_archive(output, &files, target, !arguments.no_git, arguments.level)
        .map_err(|error| unexpected(&error))?;
    Ok(Outcome::success(format!(
        "Wrote {} ({} of working tree, {history})",
        output.display(),
        human_size(files.input_size_bytes)
    )))
}

fn export_all(
    projects: &[Project],
    home: &Path,
    output: &Path,
    arguments: &Arguments,
) -> Result<Outcome, Error> {
    let scratch = if arguments.dry_run {
        None
    } else {
        let parent = output.parent().unwrap_or(output);
        std::fs::create_dir_all(parent).map_err(|error| {
            Error::Unexpected(format!("creating {}: {error}", parent.display()))
        })?;
        // Beside the output, so per-project archives stay on its filesystem rather than in /tmp.
        Some(
            tempfile::Builder::new()
                .prefix(".mimux-export-")
                .tempdir_in(parent)
                .map_err(|error| {
                    Error::Unexpected(format!(
                        "creating a scratch directory in {}: {error}",
                        parent.display()
                    ))
                })?,
        )
    };
    let mut members = Vec::new();
    let mut skipped = 0_usize;
    let mut input_size_bytes = 0_u64;
    for project in projects {
        let directory = project.path().as_path();
        if !directory.is_dir() {
            skipped += 1;
            eprintln!(
                "skip {} (not cloned at {})",
                project.id(),
                directory.display()
            );
            continue;
        }
        let name = full_export_member_name(project, home);
        let files = collect_files(directory, output).map_err(|error| unexpected(&error))?;
        input_size_bytes = input_size_bytes.saturating_add(files.input_size_bytes);
        eprintln!(
            "{} -- {} files, {}",
            name.display(),
            files.file_count(),
            human_size(files.input_size_bytes)
        );
        if let Some(scratch) = &scratch {
            let disk = scratch.path().join(&name);
            write_project_archive(&disk, &files, directory, false, arguments.level)
                .map_err(|error| unexpected(&error))?;
            members.push((disk, name));
        } else {
            members.push((PathBuf::new(), name));
        }
    }
    let summary = format!(
        "{} projects ({skipped} skipped), {} of working tree",
        members.len(),
        human_size(input_size_bytes)
    );
    if scratch.is_none() {
        return Ok(Outcome::success(format!(
            "{summary}\nWould write {}",
            output.display()
        )));
    }
    write_outer_tar(output, &members).map_err(|error| unexpected(&error))?;
    Ok(Outcome::success(format!(
        "{summary}\nWrote {}",
        output.display()
    )))
}

fn unexpected(error: &anyhow::Error) -> Error {
    Error::Unexpected(format!("{error:#}"))
}
