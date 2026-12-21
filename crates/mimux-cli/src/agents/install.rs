//! Registers, and with `uninstall` removes, what connects a Claude Code and a Codex home to
//! mimux: the hooks that report their agents and the mimux and pwf MCP servers, keeping every
//! other setting as written.
//!
//! Entries the user's own configuration wrote count as registered when they run the same
//! commands, so registering again changes nothing.

mod claude_mcp;
mod codex_config;
mod hooks;
mod ordered_object;
mod registered;

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use clap::Args;

use self::registered::{InstalledPrograms, McpServerEntry, ReportHarness};
use crate::error::Error;

const CLAUDE_SETTINGS_FILE_NAME: &str = "settings.json";
const CLAUDE_STATE_FILE_NAME: &str = ".claude.json";
const CODEX_HOOKS_FILE_NAME: &str = "hooks.json";
const CODEX_CONFIG_FILE_NAME: &str = "config.toml";

#[derive(Debug, Args)]
pub(super) struct Arguments {
    /// The Claude Code home; defaults to an absolute `CLAUDE_CONFIG_DIR`, else `~/.claude`.
    #[arg(long, visible_alias = "home")]
    claude_home: Option<PathBuf>,
    /// The Codex home; defaults to an absolute `CODEX_HOME`, else `~/.codex`.
    #[arg(long)]
    codex_home: Option<PathBuf>,
    /// Print what would change without writing anything.
    #[arg(long)]
    dry_run: bool,
}

/// The Claude Code and Codex homes `mimux uninstall` edits, without the `--home` alias of
/// `--claude-home` that `agents` commands take, which beside `uninstall` would read as the
/// user's home folder.
#[derive(Debug, Args)]
pub(crate) struct Homes {
    /// The Claude Code home; defaults to an absolute `CLAUDE_CONFIG_DIR`, else `~/.claude`.
    #[arg(long)]
    claude_home: Option<PathBuf>,
    /// The Codex home; defaults to an absolute `CODEX_HOME`, else `~/.codex`.
    #[arg(long)]
    codex_home: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Direction {
    Install,
    Uninstall,
}

/// What an edit adds to or removes from one file's MCP servers.
#[derive(Debug, Default)]
struct McpServersEdit {
    contents: Option<String>,
    /// The entries added or removed, by name.
    changed: Vec<String>,
    /// The names of the entries that already run a server `install` would add.
    present: Vec<String>,
    /// The names `install` left to the entries that run something else under them.
    taken: Vec<&'static str>,
    /// The servers `install` left out because this computer lacks their programs.
    not_installed: Vec<&'static McpServerEntry>,
}

/// A harness whose home the command edits.
struct Harness {
    name: &'static str,
    flag: &'static str,
    variable: &'static str,
    default_home_name: &'static str,
}

const CLAUDE_CODE: Harness = Harness {
    name: "Claude Code",
    flag: "--claude-home",
    variable: "CLAUDE_CONFIG_DIR",
    default_home_name: ".claude",
};

const CODEX: Harness = Harness {
    name: "Codex",
    flag: "--codex-home",
    variable: "CODEX_HOME",
    default_home_name: ".codex",
};

/// What named a harness's home.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HomeSource {
    /// The harness's flag, such as `--claude-home`.
    Flag,
    /// The harness's variable, such as `CLAUDE_CONFIG_DIR`.
    Variable,
    /// The default home under the home directory.
    Default,
}

/// A harness's home, which the command edits unless it defaulted to one that does not exist.
enum Home {
    Edited(PathBuf, HomeSource),
    Missing(PathBuf),
}

impl Harness {
    /// The home `named` gives, else `variable`'s when absolute, else the default under the home
    /// directory, with what named it.
    fn chosen_home(
        &self,
        named: Option<PathBuf>,
        variable: Option<OsString>,
        home_directory: Option<&Path>,
    ) -> Result<(PathBuf, HomeSource), Error> {
        if let Some(home) = named {
            return Ok((home, HomeSource::Flag));
        }
        if let Some(home) = variable
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())
        {
            return Ok((home, HomeSource::Variable));
        }
        let directory = home_directory.ok_or_else(|| {
            Error::Unavailable(format!("no home directory is known; pass {}", self.flag))
        })?;
        Ok((directory.join(self.default_home_name), HomeSource::Default))
    }

    /// The home to edit, created when a flag named it, or the one that does not exist.
    fn home(&self, named: Option<PathBuf>, home_directory: Option<&Path>) -> Result<Home, Error> {
        let (home, source) =
            self.chosen_home(named, std::env::var_os(self.variable), home_directory)?;
        Ok(if source == HomeSource::Flag || home.is_dir() {
            Home::Edited(home, source)
        } else {
            Home::Missing(home)
        })
    }
}

/// The files an invocation writes, all planned before any is written, and its report.
#[derive(Default)]
struct Plan {
    writes: Vec<(PathBuf, String)>,
    lines: Vec<String>,
}

#[derive(Clone, Copy)]
struct Wording {
    direction: Direction,
    dry_run: bool,
}

impl Wording {
    const fn change(self) -> (&'static str, &'static str) {
        match (self.direction, self.dry_run) {
            (Direction::Install, false) => ("Added", "to"),
            (Direction::Install, true) => ("Would add", "to"),
            (Direction::Uninstall, false) => ("Removed", "from"),
            (Direction::Uninstall, true) => ("Would remove", "from"),
        }
    }
}

pub(super) fn run(direction: Direction, arguments: Arguments) -> Result<String, Error> {
    let homes = Homes {
        claude_home: arguments.claude_home,
        codex_home: arguments.codex_home,
    };
    edit(direction, homes, arguments.dry_run)
}

/// Removes what `install` registers from `homes`, or with `dry_run` says what it would remove,
/// as `mimux uninstall` does, and reports it.
pub(crate) fn uninstall(homes: Homes, dry_run: bool) -> Result<String, Error> {
    edit(Direction::Uninstall, homes, dry_run)
}

fn edit(direction: Direction, homes: Homes, dry_run: bool) -> Result<String, Error> {
    let home_directory = std::env::home_dir();
    let wording = Wording { direction, dry_run };
    let programs = installed_programs();
    let mut plan = Plan::default();
    match CLAUDE_CODE.home(homes.claude_home, home_directory.as_deref())? {
        Home::Edited(home, source) => {
            let state_path = claude_state_path(&home, source, home_directory.as_deref());
            plan_claude_code(&mut plan, &home, &state_path, programs, wording)?;
        }
        Home::Missing(home) => plan.skip(&CLAUDE_CODE, &home),
    }
    match CODEX.home(homes.codex_home, home_directory.as_deref())? {
        Home::Edited(home, _) => plan_codex(&mut plan, &home, programs, wording)?,
        Home::Missing(home) => plan.skip(&CODEX, &home),
    }
    if !dry_run && !plan.writes.is_empty() {
        for (path, contents) in &plan.writes {
            crate::config::persist(path, contents)?;
        }
        plan.lines
            .push("Restart running agent sessions to load the changes.".to_owned());
    }
    let mut report = plan.lines.join("\n");
    report.push('\n');
    Ok(report)
}

/// What `install` would register in Claude Code's and Codex's homes, those it would edit without
/// flags, for `mimux doctor`.
pub(crate) struct Registrations {
    pub(crate) claude_code: Result<RegistrationHome, Error>,
    pub(crate) codex: Result<RegistrationHome, Error>,
}

pub(crate) enum RegistrationHome {
    /// The home defaulted to a directory that does not exist, so the harness is not set up here.
    Missing(PathBuf),
    Present {
        hooks: Result<HooksRegistration, Error>,
        mcp_servers: Result<McpServersRegistration, Error>,
    },
}

pub(crate) struct HooksRegistration {
    pub(crate) file: PathBuf,
    /// The events `install` would add a report hook to.
    pub(crate) missing_events: Vec<String>,
    /// The Codex configuration that turns every hook off, when one does.
    pub(crate) turned_off_by: Option<PathBuf>,
}

pub(crate) struct McpServersRegistration {
    pub(crate) file: PathBuf,
    /// The servers `install` would add.
    pub(crate) missing: Vec<String>,
    /// The names an entry running another command holds, so `install` adds no server there.
    pub(crate) taken: Vec<&'static str>,
    /// The servers `install` would leave out because this computer lacks their programs.
    pub(crate) not_installed: Vec<&'static str>,
}

fn installed_programs() -> InstalledPrograms {
    InstalledPrograms::on_path(std::env::var_os("PATH").as_deref())
}

/// The harnesses set up for this user that `install` would add report hooks to.
pub(crate) fn unreported_harnesses() -> Vec<&'static str> {
    let Registrations { claude_code, codex } = registrations();
    [(&CLAUDE_CODE, claude_code), (&CODEX, codex)]
        .into_iter()
        .filter(|(_, home)| {
            matches!(
                home,
                Ok(RegistrationHome::Present { hooks: Ok(hooks), .. })
                    if !hooks.missing_events.is_empty()
            )
        })
        .map(|(harness, _)| harness.name)
        .collect()
}

pub(crate) fn registrations() -> Registrations {
    let home_directory = std::env::home_dir();
    let programs = installed_programs();
    let claude_code = CLAUDE_CODE
        .home(None, home_directory.as_deref())
        .map(|home| match home {
            Home::Missing(home) => RegistrationHome::Missing(home),
            Home::Edited(home, source) => RegistrationHome::Present {
                hooks: hooks_registration(
                    &home.join(CLAUDE_SETTINGS_FILE_NAME),
                    &hooks::CLAUDE_CODE,
                    None,
                ),
                mcp_servers: mcp_servers_registration(
                    &claude_state_path(&home, source, home_directory.as_deref()),
                    |text| claude_mcp::install(text, programs),
                ),
            },
        });
    let codex = CODEX
        .home(None, home_directory.as_deref())
        .map(|home| match home {
            Home::Missing(home) => RegistrationHome::Missing(home),
            Home::Edited(home, _) => {
                let config_path = home.join(CODEX_CONFIG_FILE_NAME);
                RegistrationHome::Present {
                    hooks: hooks_registration(
                        &home.join(CODEX_HOOKS_FILE_NAME),
                        &hooks::CODEX,
                        Some(&config_path),
                    ),
                    mcp_servers: mcp_servers_registration(&config_path, |text| {
                        codex_config::install(text, programs)
                    }),
                }
            }
        });
    Registrations { claude_code, codex }
}

/// The hooks file at `path` as `install` reads it, and whether the Codex configuration at
/// `switch_path`, when given, turns hooks off.
fn hooks_registration(
    path: &Path,
    hooks: &hooks::ReportHooks,
    switch_path: Option<&Path>,
) -> Result<HooksRegistration, Error> {
    let edit =
        hooks::install(read(path)?.as_deref(), hooks).map_err(|error| invalid(path, &error))?;
    let turned_off_by = match switch_path {
        Some(switch_path) if codex_config::hooks_disabled(read(switch_path)?.as_deref()) => {
            Some(switch_path.to_owned())
        }
        _ => None,
    };
    Ok(HooksRegistration {
        file: path.to_owned(),
        missing_events: edit.events,
        turned_off_by,
    })
}

fn mcp_servers_registration<E: std::error::Error>(
    path: &Path,
    install: impl FnOnce(Option<&str>) -> Result<McpServersEdit, E>,
) -> Result<McpServersRegistration, Error> {
    let edit = install(read(path)?.as_deref()).map_err(|error| invalid(path, &error))?;
    Ok(McpServersRegistration {
        file: path.to_owned(),
        missing: edit.changed,
        taken: edit.taken,
        not_installed: edit.not_installed.iter().map(|entry| entry.name).collect(),
    })
}

fn plan_claude_code(
    plan: &mut Plan,
    home: &Path,
    state_path: &Path,
    programs: InstalledPrograms,
    wording: Wording,
) -> Result<(), Error> {
    let settings_path = home.join(CLAUDE_SETTINGS_FILE_NAME);
    let settings = read(&settings_path)?;
    let edit = match wording.direction {
        Direction::Install => hooks::install(settings.as_deref(), &hooks::CLAUDE_CODE),
        Direction::Uninstall => hooks::uninstall(settings.as_deref(), ReportHarness::ClaudeCode),
    }
    .map_err(|error| uneditable(&settings_path, &error))?;
    plan.hooks(&settings_path, edit, wording);
    match (wording.direction, hooks::status_line_reports(settings.as_deref())) {
        (Direction::Install, false) => plan.lines.push(format!(
            "Its status line does not report to mimux: pipe the status line command's input to `{}`.",
            hooks::STATUS_LINE_REPORT_COMMAND
        )),
        (Direction::Uninstall, true) => plan.lines.push(format!(
            "Its status line still pipes its input to `{}`: take that out of the status line command.",
            hooks::STATUS_LINE_REPORT_COMMAND
        )),
        _ => {}
    }
    let state = read(state_path)?;
    let edit = match wording.direction {
        Direction::Install => claude_mcp::install(state.as_deref(), programs),
        Direction::Uninstall => claude_mcp::uninstall(state.as_deref()),
    }
    .map_err(|error| uneditable(state_path, &error))?;
    plan.mcp_servers(state_path, edit, wording);
    Ok(())
}

fn plan_codex(
    plan: &mut Plan,
    home: &Path,
    programs: InstalledPrograms,
    wording: Wording,
) -> Result<(), Error> {
    let hooks_path = home.join(CODEX_HOOKS_FILE_NAME);
    let hooks_text = read(&hooks_path)?;
    let edit = match wording.direction {
        Direction::Install => hooks::install(hooks_text.as_deref(), &hooks::CODEX),
        Direction::Uninstall => hooks::uninstall(hooks_text.as_deref(), ReportHarness::Codex),
    }
    .map_err(|error| uneditable(&hooks_path, &error))?;
    let trust_needed = wording.direction == Direction::Install && !edit.events.is_empty();
    plan.hooks(&hooks_path, edit, wording);
    if trust_needed {
        plan.lines
            .push("Codex runs new hooks once you trust them in its hooks review.".to_owned());
    }
    let config_path = home.join(CODEX_CONFIG_FILE_NAME);
    let config = read(&config_path)?;
    if wording.direction == Direction::Install && codex_config::hooks_disabled(config.as_deref()) {
        plan.lines.push(format!(
            "{} turns Codex's hooks off with `features.hooks = false`, so Codex runs none of them.",
            config_path.display()
        ));
    }
    let edit = match wording.direction {
        Direction::Install => codex_config::install(config.as_deref(), programs),
        Direction::Uninstall => codex_config::uninstall(config.as_deref()),
    }
    .map_err(|error| uneditable(&config_path, &error))?;
    plan.mcp_servers(&config_path, edit, wording);
    Ok(())
}

impl Plan {
    fn skip(&mut self, harness: &Harness, home: &Path) {
        self.lines.push(format!(
            "Skipped {}: {} does not exist; pass {} to name its home.",
            harness.name,
            home.display(),
            harness.flag
        ));
    }

    fn hooks(&mut self, path: &Path, edit: hooks::HooksEdit, wording: Wording) {
        let path_text = path.display();
        let (verb, preposition) = wording.change();
        self.lines.push(if !edit.events.is_empty() {
            format!(
                "{verb} mimux's {} hooks {preposition} {path_text}.",
                edit.events.join(", ")
            )
        } else if wording.direction == Direction::Install {
            format!("{path_text} already reports every hook to mimux.")
        } else {
            format!("{path_text} has no mimux hooks.")
        });
        if let Some(contents) = edit.contents {
            self.writes.push((path.to_owned(), contents));
        }
    }

    fn mcp_servers(&mut self, path: &Path, edit: McpServersEdit, wording: Wording) {
        let path_text = path.display();
        let (verb, preposition) = wording.change();
        if !edit.present.is_empty() {
            self.lines.push(format!(
                "{path_text} already registers the {} MCP {}.",
                quoted_list(&edit.present),
                servers_noun(edit.present.len())
            ));
        }
        for name in edit.taken {
            self.lines.push(format!(
                "{path_text} has an MCP server named `{name}` that runs another command, so mimux leaves it and adds no `{name}` server there."
            ));
        }
        for entry in edit.not_installed {
            let line = format!(
                "Left out the `{}` MCP server: `{}` is not on your PATH. Once it is, run `mimux agents install` again.",
                entry.name, entry.command
            );
            if !self.lines.contains(&line) {
                self.lines.push(line);
            }
        }
        if !edit.changed.is_empty() {
            self.lines.push(format!(
                "{verb} the {} MCP {} {preposition} {path_text}.",
                quoted_list(&edit.changed),
                servers_noun(edit.changed.len())
            ));
        } else if wording.direction == Direction::Uninstall {
            self.lines.push(format!(
                "{path_text} registers neither the mimux nor the pwf MCP server."
            ));
        }
        if let Some(contents) = edit.contents {
            self.writes.push((path.to_owned(), contents));
        }
    }
}

/// Where Claude Code keeps a home's user-scope MCP servers: in the home directory for the default
/// home, defaulted to or named by the flag, which Claude Code reads while `CLAUDE_CONFIG_DIR` is
/// unset, and inside any other home or one that variable names, since Claude Code then reads the
/// file there even when the variable names the default.
fn claude_state_path(home: &Path, source: HomeSource, home_directory: Option<&Path>) -> PathBuf {
    match (source, home_directory) {
        (HomeSource::Default, Some(directory)) => directory.join(CLAUDE_STATE_FILE_NAME),
        (HomeSource::Flag, Some(directory))
            if names_same_directory(home, &directory.join(CLAUDE_CODE.default_home_name)) =>
        {
            directory.join(CLAUDE_STATE_FILE_NAME)
        }
        _ => home.join(CLAUDE_STATE_FILE_NAME),
    }
}

/// Whether two paths name one directory, resolving a relative path from the working directory
/// and following the symbolic links of a path that exists.
fn names_same_directory(left: &Path, right: &Path) -> bool {
    let resolved = |path: &Path| std::fs::canonicalize(path).or_else(|_| std::path::absolute(path));
    matches!((resolved(left), resolved(right)), (Ok(left), Ok(right)) if left == right)
}

fn read(path: &Path) -> Result<Option<String>, Error> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::Unavailable(format!(
            "reading `{}` failed: {error}",
            path.display()
        ))),
    }
}

fn invalid(path: &Path, error: &dyn std::error::Error) -> Error {
    Error::InvalidInvocation(format!("`{}` is not valid: {error}", path.display()))
}

fn uneditable(path: &Path, error: &dyn std::error::Error) -> Error {
    Error::InvalidInvocation(format!(
        "`{}` cannot be edited, so nothing was changed: {error}",
        path.display()
    ))
}

fn quoted_list(names: &[impl AsRef<str>]) -> String {
    let quoted: Vec<String> = names
        .iter()
        .map(|name| format!("`{}`", name.as_ref()))
        .collect();
    match quoted.as_slice() {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} and {second}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

const fn servers_noun(count: usize) -> &'static str {
    if count == 1 { "server" } else { "servers" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_codes_state_lies_in_the_home_directory_only_for_a_home_claude_code_reads_from_there()
    {
        let directory = std::env::current_dir().unwrap();
        let state_path = |named: Option<&str>, variable: Option<&Path>| {
            let (home, source) = CLAUDE_CODE
                .chosen_home(
                    named.map(PathBuf::from),
                    variable.map(OsString::from),
                    Some(&directory),
                )
                .unwrap();
            claude_state_path(&home, source, Some(&directory))
        };
        let default_home = directory.join(".claude");
        let beside_default_home = directory.join(".claude.json");
        assert_eq!(state_path(None, None), beside_default_home);
        assert_eq!(state_path(Some(".claude"), None), beside_default_home);
        assert_eq!(
            state_path(None, Some(Path::new(".claude"))),
            beside_default_home,
            "a relative variable names no home"
        );
        assert_eq!(
            state_path(None, Some(&default_home)),
            default_home.join(".claude.json")
        );
        assert_eq!(
            state_path(Some("work"), Some(&default_home)),
            Path::new("work/.claude.json")
        );
    }
}
