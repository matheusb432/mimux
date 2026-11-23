use std::{num::NonZeroU32, path::PathBuf};

use clap::{Args, Parser, Subcommand, ValueEnum};
use gtl_models::{
    diffs::PinnedRange,
    git::{GitRange, GitRevision},
    projects::{
        catalogue::{PROJECTS_MAX, ProjectId},
        scope::ProjectScopeFilter,
    },
    tags::{TagPatternName, TagTemplate},
};

fn non_empty_name(value: &str) -> Result<String, String> {
    let name = value.trim();
    if name.is_empty() {
        Err("name must not be blank".to_string())
    } else {
        Ok(name.to_string())
    }
}

fn non_empty_message(value: &str) -> Result<String, String> {
    if value.trim().is_empty() {
        Err("message must not be blank".to_string())
    } else {
        Ok(value.to_string())
    }
}

fn project_id(value: &str) -> Result<ProjectId, String> {
    ProjectId::try_new(value.to_ascii_uppercase())
        .map_err(|_| "project ID must contain 2 to 4 ASCII letters".to_string())
}

fn tag_pattern_name(value: &str) -> Result<TagPatternName, String> {
    TagPatternName::try_new(value.to_owned()).map_err(|error| error.to_string())
}

fn tag_pattern(value: &str) -> Result<(TagPatternName, TagTemplate), String> {
    let (name, template) = value.split_once('=').ok_or_else(|| {
        "expected NAME=TEMPLATE, such as release=v{major}.{minor}.{patch}".to_owned()
    })?;
    Ok((
        tag_pattern_name(name)?,
        template
            .parse()
            .map_err(|error: gtl_models::tags::TagTemplateError| error.to_string())?,
    ))
}

/// Documents the stable process exit codes that `crate::ExitCode` defines.
const EXIT_STATUS_HELP: &str = "\
Exit status:
  0  Success, or a declined confirmation
  1  The operation failed
  2  Invalid arguments or input
  3  The repository, project, or settings state refused the operation
  4  the git module is unreachable, busy, or timed out; retrying may succeed";

/// Inspect repositories and run Git workflows.
#[derive(Debug, Parser)]
#[command(
    name = "git-tools",
    version,
    about,
    long_about = None,
    after_long_help = EXIT_STATUS_HELP,
    arg_required_else_help = true,
    styles = clap_cargo::style::CLAP_STYLING
)]
pub struct Cli {
    /// Port of the mimux-server instance to reach, for this command and the processes it starts.
    /// Defaults to `MIMUX_PORT`, then `server.port` in Mimux's configuration, then 7681.
    #[arg(long, global = true, value_name = "PORT")]
    pub port: Option<gtl_client::ConfiguredServerPort>,
    #[command(subcommand)]
    pub command: Command,
}

impl Cli {
    /// Parses arguments without `argv[0]`.
    pub fn parse_args(args: &[String]) -> Result<Self, clap::Error> {
        let full_argv = std::iter::once(String::from("git-tools")).chain(args.iter().cloned());
        Self::try_parse_from(full_argv)
    }
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// View a repository diff.
    #[command(visible_alias = "d")]
    Diff(DiffArgs),
    /// Browse projects, diffs, and settings in an interactive terminal UI.
    Tui(Box<DiffTuiArgs>),
    /// Push commits, optionally committing all changes first.
    #[command(visible_alias = "p")]
    Push(PushArgs),
    /// Fast-forward a repository from origin.
    Pull(PullArgs),
    /// Add managed projects and run Git workflows across them.
    Project(ProjectArgs),
    /// List tags, show tag commits, or push tags.
    Tag(TagArgs),
    /// Show repository status.
    #[command(visible_alias = "s")]
    Status(StatusArgs),
    /// Print the current repository's status as a compact shell-prompt segment.
    ///
    /// Prints `!` when tracked files changed, `?` when untracked files exist, and `⇡N` for commits
    /// ahead of the upstream branch, or nothing when none apply. On failure, including when
    /// gtl-server does not answer before the deadline, prints nothing to either stream and exits
    /// with the matching status below.
    Prompt(PromptArgs),
    /// Alias for `project ls`.
    #[command(hide = true)]
    Ls(LsArgs),
    /// Report the git module that mimux-server hosts; mimux starts and stops it.
    Server(ServerArgs),
    /// Check this installation and the git module's health.
    Doctor(DoctorArgs),
}

#[derive(Debug, Args)]
pub struct ServerArgs {
    #[command(subcommand)]
    pub command: ServerCommand,
}

#[derive(Debug, Subcommand)]
pub enum ServerCommand {
    /// Point at `mimux up`, which starts mimux-server and its git module.
    Install,
    /// Point at `mimux down`, which stops mimux-server and its git module.
    Uninstall,
    /// Point at `mimux up`, which starts mimux-server and its git module.
    Start,
    /// Point at `mimux down`, which stops mimux-server and its git module.
    Stop,
    /// Point at `mimux up`, which restarts mimux-server and its git module.
    Restart,
    /// Show the git module's health and the client and server versions.
    Status,
}

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Print a machine-readable report; failed checks return exit status 1.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct DiffArgs {
    #[command(flatten)]
    pub repository: RepositoryArgs,
    #[command(subcommand)]
    pub sub: Option<DiffSub>,
    /// Render an artifact and print its URL without opening a viewer.
    #[arg(long)]
    pub raw: bool,
    /// Read a Git diff from PATH, or from standard input when PATH is `-`, instead of a
    /// repository.
    #[arg(
        long,
        value_name = "PATH",
        value_parser = patch_source,
        conflicts_with_all = ["id", "unpushed", "target", "last", "merge", "recursive", "worktrees", "set_theme"],
    )]
    pub patch: Option<PatchSource>,
    /// Diff the `BASE...HEAD` TARGET of the github.com repository at ORIGIN, an HTTPS or SSH URL,
    /// instead of a local repository. Runs the GitHub CLI `gh` only when gtl-server has no cached
    /// copy.
    #[arg(
        long,
        value_name = "ORIGIN",
        requires = "target",
        conflicts_with_all = ["id", "patch", "unpushed", "last", "merge", "recursive", "set_theme"],
    )]
    pub remote: Option<String>,
    /// Fetch the `--remote` diff from GitHub again instead of reusing the cached copy.
    #[arg(long, requires = "remote")]
    pub refresh: bool,
    #[command(flatten)]
    pub target: DiffTargetArgs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchSource {
    Stdin,
    File(PathBuf),
}

fn patch_file(value: &str) -> Result<PathBuf, String> {
    match patch_source(value)? {
        PatchSource::File(path) => Ok(path),
        PatchSource::Stdin => {
            Err("the pager reads keys from standard input; pass a file path".to_owned())
        }
    }
}

fn patch_source(value: &str) -> Result<PatchSource, String> {
    match value {
        "" => Err("patch path must not be empty".to_owned()),
        "-" => Ok(PatchSource::Stdin),
        path => Ok(PatchSource::File(PathBuf::from(path))),
    }
}

#[derive(Debug, Subcommand)]
pub enum DiffSub {
    /// Alias for `gtl tui`.
    Tui(Box<DiffTuiArgs>),
    /// Render a merge diff artifact (three-dot diff) against a base branch.
    Merge(MergeArgs),
}

#[derive(Debug, Args)]
pub struct MergeArgs {
    /// Subrepo working tree to render.
    #[arg(long = "repo")]
    pub repo_path: String,
    /// Base branch to merge into (default: main).
    #[arg(long)]
    pub base: Option<String>,
    /// Render an artifact and print its URL without opening a viewer.
    #[arg(long)]
    pub raw: bool,
}

#[derive(Debug, Clone, Args, Default)]
pub struct RepositoryArgs {
    /// Select a managed project by ID instead of the current repository.
    #[arg(long, value_name = "PROJECT_ID", value_parser = project_id)]
    pub id: Option<ProjectId>,
}

#[derive(Debug, Args)]
pub struct PushArgs {
    #[command(flatten)]
    pub repository: RepositoryArgs,
    /// Stage all changes, commit with MESSAGE, and push.
    #[arg(value_parser = non_empty_message, conflicts_with = "recursive")]
    pub message: Option<String>,
    /// Push the repository and its nested subrepos.
    #[arg(short = 'r', long)]
    pub recursive: bool,
    /// Skip confirmation.
    #[arg(short = 'y', long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct PullArgs {
    #[command(flatten)]
    pub repository: RepositoryArgs,
    #[command(flatten)]
    pub managed: ManagedArgs,
}

#[derive(Debug, Args)]
pub struct ProjectArgs {
    #[command(subcommand)]
    pub command: ProjectCommand,
}

#[derive(Debug, Subcommand)]
pub enum ProjectCommand {
    /// Add one managed project from a JSON object.
    Add(Box<ProjectAddArgs>),
    /// List active projects in the default scope and their repository status.
    Ls(LsArgs),
    /// Pause a managed project.
    Pause(ProjectStatusArgs),
    /// Resume a paused project.
    Resume(ProjectStatusArgs),
    /// Push active projects in the default scope, respecting configured push exclusions.
    ///
    /// Without a default scope, pass --all to push every active project.
    Push(ProjectPushArgs),
    /// Fast-forward active projects in the default scope from origin.
    Pull(ProjectPullArgs),
    /// View diffs for active projects in the default scope with unpushed changes.
    Diff(ProjectDiffArgs),
    /// Show this machine's default project scope: the active mimux profile's projects.
    Scope(ProjectScopeArgs),
    /// Show or change a project's push-all exclusion and tag patterns.
    Settings(ProjectSettingsArgs),
}

#[derive(Debug, Args)]
#[command(after_long_help = r#"Examples:
  gtl project settings app
  gtl project settings app --push-all exclude
  gtl project settings app --tag-pattern release=v{major}.{minor}.{patch} \
      --tag-pattern nightly=nightly-{major}.{minor}.{patch} --default-tag-pattern release
  gtl project settings app --clear-tag-patterns

Without a change, prints the settings. --tag-pattern replaces every tag pattern of the project;
gtl tag bump picks the default pattern, or the only one, unless --pattern names another.
A project without its own tag patterns uses the [tags] patterns of config.toml.
The git module keeps these settings in Mimux's database, which replicates them to other boxes.

JSON output:
  {"project_id": "APP", "excluded_from_push_all": false,
   "tag_patterns": {"default": "release", "patterns": {"release": "v{major}.{minor}.{patch}"}}}
tag_patterns is null when the project uses the config.toml patterns."#)]
pub struct ProjectSettingsArgs {
    /// Project ID.
    #[arg(value_name = "PROJECT_ID", value_parser = project_id)]
    pub id: ProjectId,
    /// Leave the project out of `gtl project push`, or include it again.
    #[arg(long, value_enum, value_name = "MEMBERSHIP")]
    pub push_all: Option<PushAllMembership>,
    /// Replace the project's tag patterns; repeat for each pattern.
    #[arg(
        long = "tag-pattern",
        value_name = "NAME=TEMPLATE",
        value_parser = tag_pattern,
        conflicts_with = "clear_tag_patterns"
    )]
    pub tag_patterns: Vec<(TagPatternName, TagTemplate)>,
    /// The pattern `gtl tag bump` uses without --pattern; one of the --tag-pattern names.
    #[arg(long, value_name = "NAME", value_parser = tag_pattern_name, requires = "tag_patterns")]
    pub default_tag_pattern: Option<TagPatternName>,
    /// Use the [tags] patterns of config.toml for this project again.
    #[arg(long)]
    pub clear_tag_patterns: bool,
    /// Print the resulting settings as JSON.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum PushAllMembership {
    Include,
    Exclude,
}

#[derive(Debug, Args)]
#[command(after_long_help = "\
The scope is the projects of this machine's active mimux profile, which `mimux profile activate`
chooses and `mimux profile projects` changes; `set` and `clear` refuse and name them.
`project ls`, `pull`, and `diff` and the terminal UI's Projects screen cover the projects in the
scope, or every project when no profile is active. `project push` covers only the scope and,
without one, refuses unless `--all` is given. `--all` ignores the scope, and `--id` selects any
managed project.

JSON output is the scope, with null project_ids when no profile is active:
  {\"project_ids\": [\"API\", \"WEB\"]}")]
pub struct ProjectScopeArgs {
    #[command(subcommand)]
    pub command: ProjectScopeCommand,
}

#[derive(Debug, Subcommand)]
pub enum ProjectScopeCommand {
    /// Print the default project scope.
    Show(ProjectScopeOutputArgs),
    /// Refuses: `mimux profile activate` and `mimux profile projects` change the scope.
    Set(ProjectScopeSetArgs),
    /// Refuses: `mimux profile activate` and `mimux profile projects` change the scope.
    Clear(ProjectScopeOutputArgs),
}

#[derive(Debug, Clone, Copy, Args)]
pub struct ProjectScopeOutputArgs {
    /// Print the resulting scope as JSON.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ProjectScopeSetArgs {
    /// Projects to cover by default; repeated IDs count once.
    #[arg(
        value_name = "PROJECT_ID",
        required = true,
        num_args = 1..=usize::from(PROJECTS_MAX),
        value_parser = project_id,
    )]
    pub ids: Vec<ProjectId>,
    #[command(flatten)]
    pub output: ProjectScopeOutputArgs,
}

#[derive(Debug, Args)]
#[command(after_long_help = r#"Example:
  gtl project add '{"project_id":"APP","title":"My app","source":{"kind":"directory","path":"/srv/app"}}'

Required fields: project_id (2–4 ASCII letters), title (nonblank, without
surrounding whitespace), source (kind: directory, path: absolute).

Optional fields: git_remote, color (lowercase #rrggbb), groups (up to 64 unique
names), include_in_full_export (defaults to true). Unknown fields are rejected."#)]
pub struct ProjectAddArgs {
    /// One JSON object describing the project.
    #[arg(value_name = "JSON_PAYLOAD")]
    pub payload: crate::commands::project_add::ProjectAddPayload,
    /// Print the project ID and active state as JSON.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ProjectStatusArgs {
    /// Project ID.
    #[arg(value_name = "PROJECT_ID", value_parser = project_id)]
    pub id: ProjectId,
    /// Print the result as JSON.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, Copy, Args)]
pub struct ProjectScopeSelectionArgs {
    /// Include every active project, ignoring the default project scope.
    #[arg(long)]
    pub all: bool,
}

impl ProjectScopeSelectionArgs {
    /// Returns `ProjectScopeFilter::All` for `--all`, and `without_all` otherwise.
    #[must_use]
    pub const fn filter(self, without_all: ProjectScopeFilter) -> ProjectScopeFilter {
        if self.all {
            ProjectScopeFilter::All
        } else {
            without_all
        }
    }
}

#[derive(Debug, Args)]
pub struct ProjectPushArgs {
    #[command(flatten)]
    pub selection: ProjectScopeSelectionArgs,
    #[command(flatten)]
    pub managed: ManagedArgs,
}

#[derive(Debug, Args)]
pub struct ProjectPullArgs {
    #[command(flatten)]
    pub selection: ProjectScopeSelectionArgs,
    #[command(flatten)]
    pub managed: ManagedArgs,
}

#[derive(Debug, Args)]
pub struct ProjectDiffArgs {
    #[command(flatten)]
    pub selection: ProjectScopeSelectionArgs,
    /// Print an artifact URL without opening a viewer.
    #[arg(long)]
    pub raw: bool,
}

#[derive(Debug, Args)]
pub struct TagArgs {
    #[command(subcommand)]
    pub command: Option<TagCommand>,
    /// Show the commit each tag points at.
    #[arg(short = 'c', long = "commits")]
    pub commits: bool,
    /// Query origin and mark each tag [local] or [remote].
    #[arg(short = 's', long = "state")]
    pub state: bool,
}

#[derive(Debug, Subcommand)]
pub enum TagCommand {
    /// List local tags and each annotated tag's message (first line).
    Ls,
    /// Create an annotated tag.
    Add {
        /// Tag name to create.
        tag: String,
        /// Annotated tag message.
        message: String,
    },
    /// Push local tags, or create one annotated tag and push it.
    #[command(visible_alias = "p")]
    Push {
        /// Optional tag name to create (or, with `--label`, the existing tag to label) before
        /// pushing.
        tag: Option<String>,
        /// Annotated tag message when creating a tag.
        message: Option<String>,
        /// Lightweight label tag to point at the same commit as `tag`.
        #[arg(short = 'l', long = "label")]
        label: Option<String>,
    },
    /// Preview and create the next tag from the project's configured tag pattern.
    #[command(visible_alias = "b")]
    Bump {
        /// Annotated tag message.
        #[arg(allow_hyphen_values = true, value_parser = non_empty_message)]
        message: String,
        /// `major`, `minor`, or `patch` or index of rightmost slot. Defaults to the rightmost
        /// slot.
        #[arg(short = 'n', long = "level", value_parser = parse_tag_bump_level, default_value = "0")]
        level: TagBumpLevel,
        /// Configured tag pattern name.
        #[arg(long, alias = "pt")]
        pattern: Option<String>,
        /// Push only the newly created tag to origin.
        #[arg(short = 'p', long)]
        push: bool,
        /// Show the exact proposed mutation without creating or pushing a tag.
        #[arg(long, conflicts_with = "yes")]
        dry: bool,
        /// Create the tag without prompting or printing a review.
        #[arg(short = 'y', long = "yes")]
        yes: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagBumpLevel {
    Slot(u32),
    Major,
    Minor,
    Patch,
}

fn parse_tag_bump_level(value: &str) -> Result<TagBumpLevel, String> {
    match value {
        "major" => Ok(TagBumpLevel::Major),
        "minor" => Ok(TagBumpLevel::Minor),
        "patch" => Ok(TagBumpLevel::Patch),
        index => index.parse::<u32>().map(TagBumpLevel::Slot).map_err(|_| {
            "level must be a slot index counted from the right, or one of major, minor, patch"
                .to_string()
        }),
    }
}

#[derive(Debug, Args)]
pub struct DiffTargetArgs {
    #[command(flatten)]
    pub scope: DiffScopeArgs,
    #[command(flatten)]
    pub revision: DiffRevisionArgs,
    /// Name the generated diff in the viewer history label.
    ///
    /// Only valid for the single-repo diff modes.
    #[arg(short = 'n', long = "name", value_name = "NAME", value_parser = non_empty_name)]
    pub name: Option<String>,
    /// Persist the diff-artifact theme to the user config and exit without rendering.
    /// The same `theme` key stays editable by hand in the config TOML.
    #[arg(
        long,
        value_name = "THEME",
        conflicts_with_all = ["id", "unpushed", "target", "last", "recursive", "worktrees", "merge", "name"],
    )]
    pub set_theme: Option<Theme>,
}

#[derive(Debug, Args)]
#[command(
    after_long_help = "Examples:\n  gtl tui               Pending work in the current repository\n  gtl tui --all         Pending work across every managed project\n  gtl tui HEAD          Staged, unstaged and untracked changes\n  gtl tui --last 5      Last five commits\n  gtl tui --merge main  Merge comparison\n  gtl tui --patch review.diff  Diff text from a file\n  gtl tui --remote git@github.com:owner/repo.git v1.0.0...v1.1.0  GitHub comparison\n\nWithout a target, the overview shows only the current repository's unpushed comparison.\nWith --all and no explicit comparison, it shows a section per managed project with commits ahead or uncommitted changes, in the Projects sort; paused projects and unreadable statuses are left out.\nWith --all, the repository containing the working directory comes first and starts highlighted, even when it has nothing pending or is not managed.\nA revision, --last, --merge, --patch, --remote, or --id shows only that comparison.\nFiles appear on the left and commits on the right in wide terminals.\nEach section lists its header, an Uncommitted changes row, and its commits with their messages and line counts; the files panel follows the highlighted row.\nThe multi-project overview reads projects once; r lists them and reads every section again.\nDefault keys in the overview: j k or arrows move, h focuses files, l focuses commits, [ ] move between projects, Enter opens the highlighted file's diff alone, or every file's diff from a commits row, D opens every file's diff, p pushes, r refreshes, a switches the multi-project overview between the default project scope and every project, / filters, s sorts files, H searches the branch history, P projects, , settings, ? help, q quits.\nIn a diff: j k scroll, { } step between files, ( ) between hunks, [ ] open the previous or next project's diff, / finds, w wraps, c toggles context, and q returns to the overview.\np pushes the highlighted commit, or the newest from a header, after the confirmation gtl push uses; uncommitted changes stay local, and --patch or --remote diffs cannot push.\nSet [tui_push] confirm = false in config.toml to skip the confirmation.\nProjects manages projects with live Git status: Enter shows one first in the overview, e edits its comparison branch and viewer push confirmation, z pauses or resumes, p pushes, f filters by status, a switches scope, s sorts.\nSettings changes config.toml values and e opens the file in $VISUAL or $EDITOR; invalid settings open Settings with the problem and a reset that backs the file up.\nRebind keys in the [tui_keybindings] table of config.toml with one chord or a list per action, such as move_down = [\"j\", \"Down\"]; ? lists every action with its keys, and Ctrl-C always quits.\nWrapping, context, and files sort persist in the [tui] table of config.toml.\nMouse: click rows, files, and controls, scroll any pane, and drag diff text to copy it to the terminal clipboard (OSC 52, 64 KiB maximum), which inside tmux also fills its paste buffer.\ngtl diff tui accepts the same arguments. NO_COLOR disables colors. Requires an interactive terminal and mimux-server's git module."
)]
pub struct DiffTuiArgs {
    #[command(flatten)]
    pub repository: RepositoryArgs,
    /// Show pending work across every managed project and list every project in Projects.
    ///
    /// An explicit comparison keeps the overview on that comparison alone.
    #[arg(long)]
    pub all: bool,
    /// Read a Git diff from PATH instead of a repository.
    #[arg(
        long,
        value_name = "PATH",
        value_parser = patch_file,
        conflicts_with_all = ["id", "unpushed", "target", "last", "merge"],
    )]
    pub patch: Option<PathBuf>,
    /// Diff the `BASE...HEAD` TARGET of the github.com repository at ORIGIN instead of a local
    /// repository. Runs the GitHub CLI `gh` only when gtl-server has no cached copy.
    #[arg(
        long,
        value_name = "ORIGIN",
        requires = "target",
        conflicts_with_all = ["id", "patch", "unpushed", "last", "merge"],
    )]
    pub remote: Option<String>,
    /// Fetch the `--remote` diff from GitHub again instead of reusing the cached copy.
    #[arg(long, requires = "remote")]
    pub refresh: bool,
    #[command(flatten)]
    pub revision: DiffRevisionArgs,
}

#[derive(Debug, Args)]
pub struct DiffRevisionArgs {
    /// Diff unpushed commits, or committed branch changes against the project comparison
    /// branch (default: local main) when no upstream exists. This is the default target.
    #[arg(long, conflicts_with_all = ["target", "last"])]
    pub unpushed: bool,
    /// Base commit (including staged, unstaged, and untracked changes), a
    /// `<start>..<end>` committed range, `<rev>^!` for that single commit, or
    /// omitted for unpushed work. With `--remote`, the `BASE...HEAD` comparison to fetch.
    #[arg(conflicts_with_all = ["last"])]
    pub target: Option<String>,
    /// Diff the last N commits (`HEAD~N..HEAD`); bare `-l` diffs the last commit.
    #[arg(short = 'l', long = "last", value_name = "N", num_args = 0..=1, default_missing_value = "1")]
    pub last: Option<NonZeroU32>,
    /// Diff what merging HEAD into BASE would introduce (`BASE...HEAD`).
    #[arg(short = 'm', long = "merge", value_name = "BASE", conflicts_with_all = ["target", "last", "unpushed"])]
    pub merge: Option<String>,
}

#[derive(Debug, Args)]
pub struct DiffScopeArgs {
    /// Render one HTML document with a section for every git repo under the current directory.
    #[arg(short = 'r', long = "recursive", conflicts_with_all = ["target", "merge", "name", "unpushed"])]
    pub recursive: bool,
    /// Include nested linked worktrees in a recursive diff scan.
    #[arg(short = 'w', long = "worktrees", requires = "recursive")]
    pub worktrees: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "lower")]
pub enum Theme {
    Dark,
    Mirage,
    Glacier,
    Graphite,
    Carbon,
}

impl From<Theme> for gtl_models::viewer::Theme {
    fn from(theme: Theme) -> Self {
        match theme {
            Theme::Dark => Self::Dark,
            Theme::Mirage => Self::Mirage,
            Theme::Glacier => Self::Glacier,
            Theme::Graphite => Self::Graphite,
            Theme::Carbon => Self::Carbon,
        }
    }
}

#[derive(Debug, Args)]
pub struct StatusArgs {
    /// Report the current repo plus any nested subrepos under the current directory (nested
    /// linked worktrees are skipped).
    #[arg(short = 'r', long)]
    pub recursive: bool,
    /// Show this repository's worktrees against the project's local comparison branch, or
    /// the current branch (HEAD when detached) when unrecognized. Ignores remotes and upstreams.
    /// Worktrees with commits ahead come first; each group sorts alphabetically by worktree
    /// name.
    #[arg(short = 'w', long, conflicts_with = "recursive")]
    pub worktree: bool,
    /// Include clean worktrees that are only behind the comparison branch. Dirty worktrees
    /// and worktrees at the comparison tip are always shown.
    #[arg(long, requires = "worktree")]
    pub all: bool,
    #[command(flatten)]
    pub read: ManagedReadArgs,
}

#[derive(Debug, Args)]
pub struct PromptArgs {
    /// Milliseconds to wait for gtl-server before giving up.
    #[arg(long, default_value_t = 150, value_parser = clap::value_parser!(u64).range(1..=60_000))]
    pub deadline_ms: u64,
}

#[derive(Debug, Args)]
pub struct LsArgs {
    #[command(flatten)]
    pub selection: ProjectScopeSelectionArgs,
    #[command(flatten)]
    pub read: ManagedReadArgs,
}

#[derive(Debug, Clone, Copy, Args)]
pub struct ManagedReadArgs {
    /// Serializes output as JSON
    #[arg(long)]
    pub json: bool,
    /// When to emit ANSI colors in human output.
    #[arg(long, value_enum, default_value_t = ColorChoice::Auto)]
    pub color: ColorChoice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorChoice {
    /// Color only when stdout is a terminal.
    Auto,
    /// Always emit ANSI color codes.
    Always,
    /// Never emit ANSI color codes.
    Never,
}

#[derive(Debug, Clone, Copy, Args)]
pub struct ManagedArgs {
    /// Preview changes without pushing or merging.
    #[arg(long)]
    pub dry: bool,
    /// Serializes output as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffTarget {
    Unpushed {
        pinned: Option<PinnedRange>,
    },
    Base(GitRevision),
    Commit(GitRevision),
    Range {
        range: GitRange,
        pinned: Option<PinnedRange>,
    },
    Merge {
        base: GitRevision,
        pinned: Option<PinnedRange>,
    },
    Last {
        count: NonZeroU32,
        pinned: Option<PinnedRange>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DiffTargetParseError {
    #[error("Git revision must not be empty")]
    EmptyRevision,
    #[error("Git range must not be empty")]
    EmptyRange,
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory as _;

    use super::*;

    #[test]
    fn long_help_documents_every_exit_status() {
        let help = Cli::command().render_long_help().to_string();

        for (code, meaning) in [
            ("0", "Success"),
            ("1", "failed"),
            ("2", "Invalid arguments"),
            ("3", "refused"),
            ("4", "unreachable"),
        ] {
            assert!(
                help.lines()
                    .any(|line| line.trim_start().starts_with(code) && line.contains(meaning)),
                "missing exit status {code}"
            );
        }
    }

    #[test]
    fn parse_args_tag_bump_accepts_short_aliases() {
        let cli = Cli::parse_args(&[
            "tag".into(),
            "b".into(),
            "release".into(),
            "-n".into(),
            "patch".into(),
            "--pt".into(),
            "release".into(),
            "-p".into(),
        ])
        .unwrap();

        assert!(matches!(
            cli.command,
            Command::Tag(TagArgs {
                command: Some(TagCommand::Bump {
                    level: TagBumpLevel::Patch,
                    message,
                    pattern: Some(pattern),
                    push: true,
                    dry: false,
                    yes: false,
                }),
                ..
            }) if message == "release" && pattern == "release"
        ));
    }

    #[test]
    fn parse_args_tag_bump_defaults_to_the_rightmost_slot_and_accepts_indexes() {
        let cli = Cli::parse_args(&["tag".into(), "bump".into(), "patch".into()]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Tag(TagArgs {
                command: Some(TagCommand::Bump {
                    level: TagBumpLevel::Slot(0),
                    message,
                    pattern: None,
                    ..
                }),
                ..
            }) if message == "patch"
        ));

        let cli = Cli::parse_args(&[
            "tag".into(),
            "bump".into(),
            "-n".into(),
            "2".into(),
            "msg".into(),
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Command::Tag(TagArgs {
                command: Some(TagCommand::Bump {
                    level: TagBumpLevel::Slot(2),
                    ..
                }),
                ..
            })
        ));
        assert!(
            Cli::parse_args(&[
                "tag".into(),
                "bump".into(),
                "-n".into(),
                "pre".into(),
                "msg".into()
            ])
            .is_err()
        );
    }

    #[test]
    fn parse_args_diff_name_trims_and_sets_history_label() {
        let cli = Cli::parse_args(&["diff".into(), "-n".into(), "  eod  ".into()]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Diff(DiffArgs {
                target: DiffTargetArgs {
                    name: Some(name),
                    ..
                },
                ..
            }) if name == "eod"
        ));
    }

    #[test]
    fn parse_args_diff_patch_reads_stdin_for_a_dash_and_rejects_repository_targets() {
        let cli = Cli::parse_args(&["diff".into(), "--patch".into(), "-".into(), "--raw".into()])
            .unwrap();
        assert!(matches!(
            cli.command,
            Command::Diff(DiffArgs {
                patch: Some(PatchSource::Stdin),
                ..
            })
        ));
        for conflicting in [
            &["HEAD"][..],
            &["-l"],
            &["-m", "main"],
            &["-r"],
            &["--id", "GT"],
        ] {
            let mut args = vec![
                "diff".into(),
                "--patch".into(),
                "review.diff".into(),
                "--raw".into(),
            ];
            args.extend(conflicting.iter().map(|arg| (*arg).to_owned()));
            assert!(Cli::parse_args(&args).is_err(), "{conflicting:?}");
        }
    }

    #[test]
    fn parse_args_diff_remote_takes_its_range_from_the_target_and_rejects_other_sources() {
        let parse = |args: &[&str]| {
            Cli::parse_args(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
        };
        let origin = "git@github.com:example-org/widget.git";

        let cli = parse(&["diff", "--remote", origin, "v1...v2", "--refresh", "--raw"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Diff(DiffArgs {
                remote: Some(ref remote),
                refresh: true,
                target: DiffTargetArgs {
                    revision: DiffRevisionArgs {
                        target: Some(ref range),
                        ..
                    },
                    ..
                },
                ..
            }) if remote == origin && range == "v1...v2"
        ));
        let cli = parse(&["diff", "tui", "--remote", origin, "v1...v2"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Diff(DiffArgs {
                sub: Some(DiffSub::Tui(args)),
                ..
            }) if args.remote.as_deref() == Some(origin)
        ));
        for invalid in [
            &["diff", "--remote", origin][..],
            &["diff", "--refresh", "HEAD"],
            &["diff", "--remote", origin, "v1...v2", "--id", "GT"],
            &["diff", "--remote", origin, "v1...v2", "--patch", "a.diff"],
            &["diff", "--remote", origin, "-l"],
            &["diff", "--remote", origin, "--unpushed"],
            &["diff", "--remote", origin, "-m", "main"],
            &["diff", "--remote", origin, "-r"],
            &["diff", "tui", "--remote", origin],
            &["diff", "tui", "--remote", origin, "-l"],
            &["diff", "tui", "--refresh", "HEAD"],
        ] {
            assert!(parse(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn parse_args_diff_tui_patch_requires_a_file_and_rejects_revisions() {
        let cli = Cli::parse_args(&[
            "diff".into(),
            "tui".into(),
            "--patch".into(),
            "a.diff".into(),
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Command::Diff(DiffArgs {
                sub: Some(DiffSub::Tui(args)),
                ..
            }) if args.patch.is_some()
        ));
        assert!(
            Cli::parse_args(&["diff".into(), "tui".into(), "--patch".into(), "-".into()]).is_err()
        );
        assert!(
            Cli::parse_args(&[
                "diff".into(),
                "tui".into(),
                "--patch".into(),
                "a.diff".into(),
                "HEAD".into()
            ])
            .is_err()
        );
    }

    #[test]
    fn parse_args_diff_set_theme_conflicts_with_a_target() {
        assert!(
            Cli::parse_args(&[
                "diff".into(),
                "abc123".into(),
                "--set-theme".into(),
                "dark".into()
            ])
            .is_err()
        );
    }

    #[test]
    fn parse_args_diff_rejects_last_combined_with_target() {
        assert!(
            Cli::parse_args(&["diff".into(), "abc123".into(), "-l".into(), "2".into()]).is_err()
        );
    }

    #[test]
    fn parse_args_diff_rejects_merge_combined_with_other_targets() {
        assert!(
            Cli::parse_args(&["diff".into(), "-m".into(), "main".into(), "abc123".into()]).is_err()
        );
        assert!(
            Cli::parse_args(&["diff".into(), "-m".into(), "main".into(), "-l".into()]).is_err()
        );
    }

    #[test]
    fn parse_args_push_recursive_rejects_message() {
        assert!(Cli::parse_args(&["push".into(), "-r".into(), "save work".into()]).is_err());
    }
}
