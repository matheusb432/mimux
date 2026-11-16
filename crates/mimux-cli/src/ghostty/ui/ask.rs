//! The Ask section: the Claude Code launcher that starts the Ask window's next conversation,
//! saved as `ask.launcher` in Mimux's configuration.

use std::{
    ffi::OsStr,
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
};

use mimux_client::local_server::{
    self,
    ask::{read_ask_launcher, set_ask_launcher},
};
use mimux_models::ask::AskLauncher;

/// Launchers the section lists at most, which bounds a `PATH` holding many `claude-*` programs.
const LAUNCHERS_MAX: usize = 64;
/// Directories of `PATH` the section reads at most.
const PATH_DIRECTORIES_MAX: usize = 64;
/// Entries the section reads at most in each `PATH` directory.
const DIRECTORY_ENTRIES_MAX: usize = 16_384;
const LAUNCHER_PREFIX: &str = "claude";

pub(super) struct AskSection {
    configuration: PathBuf,
    /// The `claude` and `claude-*` programs on `PATH`, sorted.
    on_path: Vec<AskLauncher>,
    pub(super) launcher: Option<AskLauncher>,
    pub(super) failure: Option<String>,
}

impl AskSection {
    pub(super) const fn new(configuration: PathBuf, on_path: Vec<AskLauncher>) -> Self {
        Self {
            configuration,
            on_path,
            launcher: None,
            failure: None,
        }
    }

    /// Reads the configured launcher; true when what the section shows changed.
    pub(super) fn refresh(&mut self) -> bool {
        let (launcher, failure) = match read_ask_launcher(&self.configuration) {
            Ok(launcher) => (Some(launcher), None),
            Err(error) => (None, Some(error.to_string())),
        };
        let changed = launcher != self.launcher || failure != self.failure;
        self.launcher = launcher;
        self.failure = failure;
        changed
    }

    /// Whether the conversation's shell finds the configured launcher, as far as the picker's
    /// `PATH` tells.
    pub(super) fn is_found(&self) -> bool {
        self.launcher.as_ref().is_some_and(|launcher| {
            if launcher.as_str().contains('/') {
                is_executable(Path::new(launcher.as_str()))
            } else {
                self.on_path.contains(launcher)
            }
        })
    }

    /// Saves the launcher after or before the configured one among those on `PATH`.
    pub(super) fn cycle(&mut self, forward: bool) -> anyhow::Result<()> {
        let Some(launcher) = super::cycle(&self.launchers(), self.launcher.as_ref(), forward)
        else {
            anyhow::bail!("no `claude` or `claude-*` program is on PATH");
        };
        let mut document = local_server::read_configuration(&self.configuration)?;
        set_ask_launcher(&mut document, &launcher, &self.configuration)?;
        crate::config::persist(&self.configuration, &document.to_string())?;
        self.launcher = Some(launcher);
        self.failure = None;
        Ok(())
    }

    /// The launchers on `PATH` and the configured one, sorted.
    fn launchers(&self) -> Vec<AskLauncher> {
        let mut launchers = self.on_path.clone();
        if let Some(launcher) = &self.launcher
            && !launchers.contains(launcher)
        {
            launchers.push(launcher.clone());
            launchers.sort();
        }
        launchers
    }
}

/// The `claude` and `claude-*` executables in the directories of `path_variable`, sorted.
pub(super) fn path_launchers(path_variable: &OsStr) -> Vec<AskLauncher> {
    let mut launchers: Vec<AskLauncher> = std::env::split_paths(path_variable)
        .take(PATH_DIRECTORIES_MAX)
        .filter_map(|directory| fs::read_dir(directory).ok())
        .flat_map(|entries| entries.take(DIRECTORY_ENTRIES_MAX).flatten())
        .filter(|entry| {
            let name = entry.file_name();
            name.to_str().is_some_and(|name| {
                name == LAUNCHER_PREFIX
                    || name
                        .strip_prefix(LAUNCHER_PREFIX)
                        .is_some_and(|rest| rest.starts_with('-'))
            })
        })
        .filter(|entry| is_executable(&entry.path()))
        .filter_map(|entry| AskLauncher::try_new(entry.file_name().into_string().ok()?).ok())
        .collect();
    launchers.sort();
    launchers.dedup();
    launchers.truncate(LAUNCHERS_MAX);
    launchers
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launcher(name: &str) -> AskLauncher {
        AskLauncher::try_new(name.to_owned()).unwrap()
    }

    fn program(directory: &Path, name: &str, mode: u32) -> anyhow::Result<()> {
        let path = directory.join(name);
        fs::write(&path, "#!/bin/sh\n")?;
        fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
        Ok(())
    }

    #[test]
    fn path_lists_executable_claude_programs_once_each() -> anyhow::Result<()> {
        let first = tempfile::tempdir()?;
        let second = tempfile::tempdir()?;
        program(first.path(), "claude", 0o755)?;
        program(first.path(), "claude-wrk", 0o755)?;
        program(second.path(), "claude-alt", 0o700)?;
        program(second.path(), "claude", 0o755)?;
        program(second.path(), "claude-notes.txt", 0o644)?;
        program(second.path(), "claudette", 0o755)?;
        fs::create_dir(second.path().join("claude-dir"))?;
        let path_variable = std::env::join_paths([first.path(), second.path()])?;
        assert_eq!(
            path_launchers(&path_variable),
            [
                launcher("claude"),
                launcher("claude-alt"),
                launcher("claude-wrk")
            ]
        );
        Ok(())
    }

    #[test]
    fn cycling_saves_each_launcher_and_keeps_the_rest_of_the_configuration() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let configuration = directory.path().join("config.toml");
        fs::write(&configuration, "[ask]\nmodel = 'opus'\n")?;
        let mut section = AskSection::new(
            configuration.clone(),
            vec![launcher("claude"), launcher("claude-alt")],
        );
        section.refresh();
        assert_eq!(section.launcher, Some(launcher("claude")));
        assert!(section.is_found());

        section.cycle(true)?;
        assert_eq!(
            fs::read_to_string(&configuration)?,
            "[ask]\nmodel = 'opus'\nlauncher = \"claude-alt\"\n"
        );
        section.cycle(true)?;
        assert_eq!(section.launcher, Some(launcher("claude")));

        fs::write(&configuration, "[ask]\nlauncher = 'claude-gone'\n")?;
        assert!(section.refresh());
        assert!(!section.is_found());
        section.cycle(false)?;
        assert_eq!(section.launcher, Some(launcher("claude-alt")));

        fs::write(&configuration, "[ask]\nlauncher = 'HOME=/tmp'\n")?;
        section.refresh();
        assert!(
            section
                .failure
                .as_deref()
                .is_some_and(|failure| failure.contains("ask.launcher"))
        );
        section.cycle(true)?;
        assert_eq!(section.launcher, Some(launcher("claude")));
        assert!(section.failure.is_none());
        Ok(())
    }

    #[test]
    fn without_launchers_on_path_a_cycle_says_so_and_saves_nothing() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let configuration = directory.path().join("config.toml");
        let mut section = AskSection::new(configuration.clone(), Vec::new());
        section.failure = Some("unread".to_owned());
        section.launcher = None;
        assert!(section.cycle(true).is_err());
        assert!(!configuration.exists());
        Ok(())
    }
}
