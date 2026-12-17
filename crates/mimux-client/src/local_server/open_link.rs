//! Opening a Ctrl+clicked link on this machine: through the command `gui.open_link` in Mimux's
//! configuration names, else through the first installed platform opener the `open` crate lists,
//! such as `xdg-open` or `gio open`, or `open` on macOS.

use std::{
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    time::Duration,
};

use mimux_models::terminal::{LinkClick, LinkClickOrigin, LinkTarget, OpenLinkCommand};
use thiserror::Error;
use toml_edit::DocumentMut;

use super::{
    LocalServerError,
    gui_settings::{ConfigurationKey, GuiSettingTableError, find_gui_setting},
    read_configuration,
};

const OPEN_LINK_KEY: &str = "open_link";
/// Counts, in a configured command's environment, the configured commands it runs inside, so
/// one that opens through `gui.open_link` again, as a script running `mimux tmux open-link`
/// without `--platform-opener` does, stops at [`OPEN_LINK_COMMAND_DEPTH_MAX`]. Below that bound
/// the count changes nothing, so a process that inherits it, such as a browser an opener starts,
/// opens links as any other does.
const OPEN_LINK_COMMAND_DEPTH_VARIABLE: &str = "MIMUX_OPEN_LINK_DEPTH";
/// Bounds how many configured commands run inside one another.
const OPEN_LINK_COMMAND_DEPTH_MAX: u8 = 4;
/// Bounds how long opening a link waits for its opener to exit; an opener still running then, as
/// one that started a browser and waits for it, keeps running.
pub const OPEN_LINK_WAIT_MAX: Duration = Duration::from_secs(30);

#[derive(Debug, Error)]
pub enum OpenLinkSettingReadError {
    #[error(transparent)]
    Configuration(#[from] LocalServerError),
    #[error(transparent)]
    TableInvalid(#[from] GuiSettingTableError),
    #[error(
        "`{key}` in `{}` must name a program, or list a program and its arguments, such as \
         `[\"my-opener\", \"--new-window\"]`",
        configuration.display()
    )]
    CommandInvalid {
        key: ConfigurationKey,
        configuration: PathBuf,
    },
}

/// What opens Ctrl+clicked links.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LinkOpenerChoice {
    /// The platform's opener, given the link or existing path a click names.
    Platform,
    /// The configured command, given what the click showed and where.
    Command(OpenLinkCommand),
}

impl LinkOpenerChoice {
    /// Reads `gui.open_link` from the configuration at `configuration`, the platform's opener
    /// when it is absent. It reads a file, so call it where blocking is allowed.
    pub fn read(configuration: &Path) -> Result<Self, OpenLinkSettingReadError> {
        configured_choice(&read_configuration(configuration)?, configuration)
    }
}

fn configured_choice(
    document: &DocumentMut,
    configuration: &Path,
) -> Result<LinkOpenerChoice, OpenLinkSettingReadError> {
    let Some(setting) = find_gui_setting(document, configuration, &[OPEN_LINK_KEY])? else {
        return Ok(LinkOpenerChoice::Platform);
    };
    let command = setting.item;
    let invalid = || OpenLinkSettingReadError::CommandInvalid {
        key: setting.key.clone(),
        configuration: configuration.to_owned(),
    };
    let words = match command.as_str() {
        Some(program) => vec![program.to_owned()],
        None => command
            .as_array()
            .ok_or_else(invalid)?
            .iter()
            .map(|word| word.as_str().map(str::to_owned).ok_or_else(invalid))
            .collect::<Result<_, _>>()?,
    };
    OpenLinkCommand::try_new(words)
        .map(LinkOpenerChoice::Command)
        .map_err(|_| invalid())
}

/// What opening a click did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkOpening {
    /// The opener ran and exited successfully.
    Opened,
    /// The opener still ran after [`OPEN_LINK_WAIT_MAX`] and keeps running, as one that started a
    /// browser and waits for it does.
    LeftRunning,
    /// The click named no link, or a path that does not exist, for the platform's opener.
    NothingToOpen,
}

#[derive(Debug, Error)]
pub enum OpenLinkError {
    #[error("starting {program:?} failed: {source}")]
    Spawn {
        program: OsString,
        source: io::Error,
    },
    #[error("no opener is installed, such as xdg-open or gio")]
    NoPlatformOpener,
    #[error("resolving the clicked path {} failed: {source}", path.display())]
    PathUnresolved { path: PathBuf, source: io::Error },
    #[error("waiting for the opener failed: {0}")]
    Wait(io::Error),
    #[error("{program:?} failed: {status}")]
    Failed {
        program: OsString,
        status: ExitStatus,
    },
    #[error(
        "the command `gui.open_link` names, {program:?}, was not started, since \
         {OPEN_LINK_COMMAND_DEPTH_MAX} of them already run inside one another, as when it hands \
         clicks to `mimux tmux open-link` without `--platform-opener`"
    )]
    CommandNestedTooDeep { program: String },
}

/// Where an opener's error output goes. A browser the opener starts inherits it too.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenerErrorOutput {
    /// The caller's, so a failing opener's own message reaches the caller's log.
    Inherited,
    /// Nowhere, for a caller whose error output an opener must not hold open or write into, such
    /// as the output tmux shows for `run-shell`.
    Discarded,
}

/// Opens `click`, made in a terminal at `origin`, through `choice`, and waits up to
/// [`OPEN_LINK_WAIT_MAX`] for the opener to exit.
pub async fn open_link(
    choice: &LinkOpenerChoice,
    click: &LinkClick,
    origin: &LinkClickOrigin,
    error_output: OpenerErrorOutput,
) -> Result<LinkOpening, OpenLinkError> {
    open_link_with_environment(choice, click, origin, error_output, |_| {}).await
}

/// Like [`open_link`], with the caller's environment adjustments applied to each candidate opener.
pub async fn open_link_with_environment(
    choice: &LinkOpenerChoice,
    click: &LinkClick,
    origin: &LinkClickOrigin,
    error_output: OpenerErrorOutput,
    prepare_environment: fn(&mut std::process::Command),
) -> Result<LinkOpening, OpenLinkError> {
    let home = directories::BaseDirs::new().map(|directories| directories.home_dir().to_owned());
    let platform = |target: &OsStr| open::commands(target);
    let openers = Openers {
        home: home.as_deref(),
        platform: &platform,
        wait_max: OPEN_LINK_WAIT_MAX,
        command_depth: CommandDepth::from_environment(),
        error_output,
        prepare_environment,
    };
    openers.open(choice, click, origin).await
}

/// How many configured commands this process runs inside.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CommandDepth(u8);

impl CommandDepth {
    /// The depth [`OPEN_LINK_COMMAND_DEPTH_VARIABLE`] holds, none when it is absent or invalid.
    fn from_environment() -> Self {
        let depth = std::env::var(OPEN_LINK_COMMAND_DEPTH_VARIABLE)
            .ok()
            .and_then(|depth| depth.parse().ok());
        Self(depth.unwrap_or(0))
    }

    /// The depth of a configured command this process starts, none at the bound.
    fn nested(self) -> Option<Self> {
        (self.0 < OPEN_LINK_COMMAND_DEPTH_MAX).then(|| Self(self.0 + 1))
    }
}

/// What opening depends on outside the click.
struct Openers<'a> {
    /// Resolves paths starting with `~/`.
    home: Option<&'a Path>,
    /// The platform's openers for a link or path, each tried in turn until one is installed.
    platform: &'a (dyn Fn(&OsStr) -> Vec<std::process::Command> + Sync),
    wait_max: Duration,
    command_depth: CommandDepth,
    error_output: OpenerErrorOutput,
    prepare_environment: fn(&mut std::process::Command),
}

impl Openers<'_> {
    async fn open(
        &self,
        choice: &LinkOpenerChoice,
        click: &LinkClick,
        origin: &LinkClickOrigin,
    ) -> Result<LinkOpening, OpenLinkError> {
        match choice {
            LinkOpenerChoice::Command(command) => {
                let depth = self.command_depth.nested().ok_or_else(|| {
                    OpenLinkError::CommandNestedTooDeep {
                        program: command.program().to_owned(),
                    }
                })?;
                let mut opener = tokio::process::Command::new(command.program());
                opener
                    .args(command.arguments_for(click, origin))
                    .env(OPEN_LINK_COMMAND_DEPTH_VARIABLE, depth.0.to_string());
                self.run_opener(opener).await
            }
            LinkOpenerChoice::Platform => {
                let Some(target) = click.target(origin, self.home) else {
                    return Ok(LinkOpening::NothingToOpen);
                };
                let Some(resolved) = existing(target).await? else {
                    return Ok(LinkOpening::NothingToOpen);
                };
                self.open_on_platform(&resolved).await
            }
        }
    }

    /// Runs the first of the platform's openers for `target` that is installed.
    async fn open_on_platform(&self, target: &OsStr) -> Result<LinkOpening, OpenLinkError> {
        for opener in (self.platform)(target) {
            match self.run_opener(opener.into()).await {
                Err(OpenLinkError::Spawn { source, .. })
                    if source.kind() == io::ErrorKind::NotFound => {}
                result => return result,
            }
        }
        Err(OpenLinkError::NoPlatformOpener)
    }

    /// Runs `opener` in its own process group, where the signals of whoever clicked do not reach
    /// it, and waits up to `wait_max` for it to exit. Its input and output are the null device,
    /// so a browser it starts holds none of the caller's open; its error output follows
    /// `error_output`.
    async fn run_opener(
        &self,
        mut opener: tokio::process::Command,
    ) -> Result<LinkOpening, OpenLinkError> {
        (self.prepare_environment)(opener.as_std_mut());
        let error_output = match self.error_output {
            OpenerErrorOutput::Inherited => Stdio::inherit(),
            OpenerErrorOutput::Discarded => Stdio::null(),
        };
        opener
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(error_output);
        #[cfg(unix)]
        opener.process_group(0);
        let program = opener.as_std().get_program().to_owned();
        let mut child = match opener.spawn() {
            Ok(child) => child,
            Err(source) => return Err(OpenLinkError::Spawn { program, source }),
        };
        let Ok(waited) = tokio::time::timeout(self.wait_max, child.wait()).await else {
            return Ok(LinkOpening::LeftRunning);
        };
        let status = waited.map_err(OpenLinkError::Wait)?;
        if !status.success() {
            return Err(OpenLinkError::Failed { program, status });
        }
        Ok(LinkOpening::Opened)
    }
}

/// `target` as the platform's opener takes it: a URI as written, or a path made absolute, none
/// when the path does not exist.
async fn existing(target: LinkTarget) -> Result<Option<OsString>, OpenLinkError> {
    match target {
        LinkTarget::Uri(uri) => Ok(Some(OsString::from(uri.as_str()))),
        LinkTarget::Path(path) => match tokio::fs::canonicalize(&path).await {
            Ok(resolved) => Ok(Some(resolved.into_os_string())),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                Ok(None)
            }
            Err(source) => Err(OpenLinkError::PathUnresolved { path, source }),
        },
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::{os::unix::fs::PermissionsExt as _, process::Command};

    use mimux_models::files::AbsolutePath;

    use super::*;

    fn read(contents: &str) -> Result<LinkOpenerChoice, OpenLinkSettingReadError> {
        configured_choice(&contents.parse().unwrap(), Path::new("config.toml"))
    }

    fn command(words: &[&str]) -> LinkOpenerChoice {
        LinkOpenerChoice::Command(
            OpenLinkCommand::try_new(words.iter().map(|word| (*word).to_owned()).collect())
                .unwrap(),
        )
    }

    #[test]
    fn the_platforms_opener_opens_links_until_the_configuration_names_a_command() {
        for absent in [
            "",
            "[server]\nport = 7000\n",
            "[gui]\n",
            "[gui]\nother = 1\n",
        ] {
            assert_eq!(
                read(absent).unwrap(),
                LinkOpenerChoice::Platform,
                "{absent:?}"
            );
        }
        assert_eq!(
            read("[gui]\nopen_link = 'my-opener'\n").unwrap(),
            command(&["my-opener"])
        );
        assert_eq!(
            read("[gui]\nopen_link = ['my-opener', 'desktop', 'open-link']\n").unwrap(),
            command(&["my-opener", "desktop", "open-link"])
        );
        assert!(matches!(
            read("gui = 1\n"),
            Err(OpenLinkSettingReadError::TableInvalid(_))
        ));
        for invalid in [
            "[gui]\nopen_link = 3\n",
            "[gui]\nopen_link = ''\n",
            "[gui]\nopen_link = []\n",
            "[gui]\nopen_link = ['my-opener', 3]\n",
        ] {
            assert!(
                matches!(
                    read(invalid),
                    Err(OpenLinkSettingReadError::CommandInvalid { .. })
                ),
                "{invalid:?}"
            );
        }
    }

    /// A stand-in program at `directory/name` that records its arguments, one per line, and the
    /// depth variable in `directory/name.log`, then runs `rest`.
    fn stand_in(directory: &Path, name: &str, rest: &str) -> PathBuf {
        let program = directory.join(name);
        let recorded = directory.join(format!("{name}.log"));
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" \"depth=${OPEN_LINK_COMMAND_DEPTH_VARIABLE}\" > '{}'\n{rest}\n",
                recorded.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        program
    }

    fn recorded(directory: &Path, name: &str) -> Option<String> {
        std::fs::read_to_string(directory.join(format!("{name}.log"))).ok()
    }

    fn openers<'a>(
        home: &'a Path,
        platform: &'a (dyn Fn(&OsStr) -> Vec<Command> + Sync),
        wait_max: Duration,
    ) -> Openers<'a> {
        Openers {
            home: Some(home),
            platform,
            wait_max,
            command_depth: CommandDepth(0),
            error_output: OpenerErrorOutput::Discarded,
            prepare_environment: |_| {},
        }
    }

    fn click(line: &str, column: u16) -> LinkClick {
        LinkClick {
            hyperlink: None,
            line: line.to_owned(),
            column,
        }
    }

    fn in_folder(folder: &Path) -> LinkClickOrigin {
        LinkClickOrigin::ThisMachine {
            folder: Some(AbsolutePath::try_new(folder.to_owned()).unwrap()),
        }
    }

    #[tokio::test]
    async fn the_platforms_opener_gets_existing_paths_resolved_against_the_terminals_folder() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let folder = root.join("work");
        std::fs::create_dir_all(folder.join("src")).unwrap();
        std::fs::write(folder.join("src/lib.rs"), "").unwrap();
        let opener = stand_in(&root, "platform", "exit 0");
        let platform = |target: &OsStr| {
            let mut missing = Command::new(root.join("missing"));
            missing.arg(target);
            let mut installed = Command::new(&opener);
            installed.arg(target);
            vec![missing, installed]
        };
        let openers = openers(&root, &platform, Duration::from_secs(10));
        let origin = in_folder(&folder);

        let outcome = openers
            .open(
                &LinkOpenerChoice::Platform,
                &click("see ./src/../src/lib.rs.", 6),
                &origin,
            )
            .await
            .unwrap();
        assert_eq!(outcome, LinkOpening::Opened);
        assert_eq!(
            recorded(&root, "platform").unwrap(),
            format!("{}\ndepth=\n", folder.join("src/lib.rs").display())
        );

        std::fs::remove_file(root.join("platform.log")).unwrap();
        for (line, column) in [("see src/gone.rs", 6), ("plain words", 2)] {
            let outcome = openers
                .open(&LinkOpenerChoice::Platform, &click(line, column), &origin)
                .await
                .unwrap();
            assert_eq!(outcome, LinkOpening::NothingToOpen, "{line}");
        }
        let elsewhere = openers
            .open(
                &LinkOpenerChoice::Platform,
                &click("src/lib.rs", 2),
                &LinkClickOrigin::OtherHost,
            )
            .await
            .unwrap();
        assert_eq!(elsewhere, LinkOpening::NothingToOpen);
        assert_eq!(recorded(&root, "platform"), None);

        let web = openers
            .open(
                &LinkOpenerChoice::Platform,
                &click("https://example.com/a", 3),
                &LinkClickOrigin::OtherHost,
            )
            .await
            .unwrap();
        assert_eq!(web, LinkOpening::Opened);
        assert_eq!(
            recorded(&root, "platform").unwrap(),
            "https://example.com/a\ndepth=\n"
        );
    }

    #[tokio::test]
    async fn a_caller_can_restore_the_environment_for_both_kinds_of_opener() {
        let directory = tempfile::tempdir().unwrap();
        let opener = stand_in(
            directory.path(),
            "opener",
            "test \"$DISPLAY_MODE\" = inherited",
        );
        let platform = |_: &OsStr| vec![Command::new(&opener)];
        let openers = Openers {
            prepare_environment: |command| {
                command.env("DISPLAY_MODE", "inherited");
            },
            ..openers(directory.path(), &platform, Duration::from_secs(10))
        };
        for choice in [
            LinkOpenerChoice::Platform,
            command(&[opener.to_str().unwrap()]),
        ] {
            let outcome = openers
                .open(
                    &choice,
                    &click("https://example.com", 2),
                    &LinkClickOrigin::OtherHost,
                )
                .await
                .unwrap();
            assert_eq!(outcome, LinkOpening::Opened);
        }
    }

    #[tokio::test]
    async fn a_configured_command_gets_the_click_in_place_of_the_platforms_opener() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let platform_opener = stand_in(root, "platform", "exit 0");
        let platform = |target: &OsStr| {
            let mut installed = Command::new(&platform_opener);
            installed.arg(target);
            vec![installed]
        };
        let openers = openers(root, &platform, Duration::from_secs(10));
        let configured = stand_in(root, "configured", "exit 0");
        let choice = command(&[configured.to_str().unwrap(), "open-link"]);

        let outcome = openers
            .open(
                &choice,
                &click("plain words", 2),
                &LinkClickOrigin::OtherHost,
            )
            .await
            .unwrap();
        assert_eq!(outcome, LinkOpening::Opened);
        assert_eq!(
            recorded(root, "configured").unwrap(),
            "open-link\n--line=plain words\n--column=2\n--web-only\ndepth=1\n"
        );
        assert_eq!(recorded(root, "platform"), None);
    }

    #[tokio::test]
    async fn configured_commands_inside_one_another_stop_at_the_depth_bound() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let no_platform = |_: &OsStr| Vec::new();
        let configured = stand_in(root, "configured", "exit 0");
        let choice = command(&[configured.to_str().unwrap()]);
        let link = click("https://example.com", 2);
        let at_depth = |depth| Openers {
            command_depth: CommandDepth(depth),
            ..openers(root, &no_platform, Duration::from_secs(10))
        };

        let inner = at_depth(OPEN_LINK_COMMAND_DEPTH_MAX - 1)
            .open(&choice, &link, &LinkClickOrigin::OtherHost)
            .await
            .unwrap();
        assert_eq!(inner, LinkOpening::Opened);
        assert!(
            recorded(root, "configured")
                .unwrap()
                .ends_with(&format!("depth={OPEN_LINK_COMMAND_DEPTH_MAX}\n"))
        );

        std::fs::remove_file(root.join("configured.log")).unwrap();
        let too_deep = at_depth(OPEN_LINK_COMMAND_DEPTH_MAX)
            .open(&choice, &link, &LinkClickOrigin::OtherHost)
            .await;
        assert!(
            matches!(too_deep, Err(OpenLinkError::CommandNestedTooDeep { .. })),
            "{too_deep:?}"
        );
        assert_eq!(recorded(root, "configured"), None);
    }

    #[tokio::test]
    async fn openers_that_fail_or_are_missing_are_reported_and_ones_still_running_are_left() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let no_platform = |_: &OsStr| vec![Command::new("/nonexistent/opener")];
        let openers_waiting_long = openers(root, &no_platform, Duration::from_secs(10));
        let openers_waiting_briefly = openers(root, &no_platform, Duration::from_millis(300));
        let origin = in_folder(root);
        let link = click("https://example.com", 2);

        let failed = openers_waiting_long
            .open(
                &command(&[stand_in(root, "fails", "exit 3").to_str().unwrap()]),
                &link,
                &origin,
            )
            .await;
        assert!(
            matches!(failed, Err(OpenLinkError::Failed { status, .. }) if status.code() == Some(3)),
            "{failed:?}"
        );

        let started = std::time::Instant::now();
        let hangs = stand_in(root, "hangs", "exec sleep 5 2>/dev/null");
        let hung = openers_waiting_briefly
            .open(&command(&[hangs.to_str().unwrap()]), &link, &origin)
            .await;
        assert!(matches!(hung, Ok(LinkOpening::LeftRunning)), "{hung:?}");
        assert!(started.elapsed() < Duration::from_secs(10));

        let missing = openers_waiting_long
            .open(&command(&["/nonexistent/configured"]), &link, &origin)
            .await;
        assert!(
            matches!(missing, Err(OpenLinkError::Spawn { .. })),
            "{missing:?}"
        );

        let uninstalled = openers_waiting_long
            .open(&LinkOpenerChoice::Platform, &link, &origin)
            .await;
        assert!(
            matches!(uninstalled, Err(OpenLinkError::NoPlatformOpener)),
            "{uninstalled:?}"
        );
    }
}
