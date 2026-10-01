use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};

use crate::process;

const VERSION: &str = "0.9.0";

pub(crate) fn ensure(root: &Path) -> Result<PathBuf> {
    let executable = sqlx_executable_path(root, cfg!(windows));
    let version = if executable.is_file() {
        version_probe(&executable)
    } else {
        VersionProbe::Mismatch
    };
    let sqlite_available = version == VersionProbe::Matches && sqlite_available(&executable)?;

    match installation_action(version, sqlite_available) {
        InstallationAction::Keep => {}
        action => process::run_path(
            "sqlx-cli installation",
            Path::new("cargo"),
            &install_arguments(root, action),
        )?,
    }

    Ok(executable)
}

fn local_tool_root(root: &Path) -> PathBuf {
    root.join(".run")
        .join("tools")
        .join(format!("sqlx-cli-{VERSION}"))
}

fn sqlx_executable_path(root: &Path, windows: bool) -> PathBuf {
    let executable = if windows { "sqlx.exe" } else { "sqlx" };
    local_tool_root(root).join("bin").join(executable)
}

/// What the cached executable reported for `--version`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VersionProbe {
    /// The executable runs and reports the pinned version.
    Matches,
    /// The executable is absent or runs with another version.
    Mismatch,
    /// The executable cannot run or fails the version query; cargo may still
    /// list the pinned version as installed, so only a forced reinstall heals it.
    Broken,
}

fn version_probe(executable: &Path) -> VersionProbe {
    match process::output_path(
        "sqlx-cli version check",
        executable,
        &[OsString::from("--version")],
    ) {
        Ok(output) if output.status.success() => {
            if matches_version(&String::from_utf8_lossy(&output.stdout)) {
                VersionProbe::Matches
            } else {
                VersionProbe::Mismatch
            }
        }
        Ok(_) | Err(_) => VersionProbe::Broken,
    }
}

// `sqlite://` parses a Windows drive as the URL authority.
pub(crate) fn sqlite_url(database_path: &Path) -> String {
    let path = database_path.display().to_string();
    let path = if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path
    };
    format!("sqlite:{path}")
}

fn matches_version(output: &str) -> bool {
    output.split_whitespace().any(|part| part == VERSION)
}

fn sqlite_available(executable: &Path) -> Result<bool> {
    let database_dir = tempfile::tempdir()?;
    let database_path = std::path::absolute(database_dir.path())
        .context("could not resolve SQLx capability probe directory")?
        .join("sqlx-cli-capability.db");
    let database_url = sqlite_url(&database_path);
    let arguments = [
        OsString::from("database"),
        OsString::from("create"),
        OsString::from("--no-dotenv"),
        OsString::from("--database-url"),
        OsString::from(database_url),
        OsString::from("--connect-timeout"),
        OsString::from("10"),
    ];

    Ok(process::run_path("sqlx-cli SQLite capability probe", executable, &arguments).is_ok())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InstallationAction {
    Keep,
    Install,
    Repair,
}

fn installation_action(version: VersionProbe, sqlite_available: bool) -> InstallationAction {
    match (version, sqlite_available) {
        (VersionProbe::Matches, true) => InstallationAction::Keep,
        (VersionProbe::Matches, false) | (VersionProbe::Broken, _) => InstallationAction::Repair,
        (VersionProbe::Mismatch, _) => InstallationAction::Install,
    }
}

fn install_arguments(root: &Path, action: InstallationAction) -> Vec<OsString> {
    let mut arguments = vec![
        OsString::from("install"),
        OsString::from("sqlx-cli"),
        OsString::from("--version"),
        OsString::from(VERSION),
        OsString::from("--no-default-features"),
        OsString::from("--features"),
        OsString::from("sqlite"),
        OsString::from("--root"),
        local_tool_root(root).into_os_string(),
    ];
    if matches!(action, InstallationAction::Repair) {
        arguments.push(OsString::from("--force"));
    }
    arguments
}

#[cfg(test)]
mod tests {
    use std::{ffi::OsString, path::Path};

    use super::*;

    #[test]
    fn tool_paths_are_repository_owned_and_platform_specific() {
        let root = Path::new("workspace");
        let tool_root = Path::new("workspace")
            .join(".run")
            .join("tools")
            .join("sqlx-cli-0.9.0");

        assert_eq!(local_tool_root(root), tool_root);
        assert_eq!(
            sqlx_executable_path(root, false),
            tool_root.join("bin").join("sqlx")
        );
        assert_eq!(
            sqlx_executable_path(root, true),
            tool_root.join("bin").join("sqlx.exe")
        );
    }

    #[test]
    fn installed_version_must_match_exactly() {
        assert!(matches_version("sqlx-cli-sqlx 0.9.0\n"));
        assert!(!matches_version("sqlx-cli-sqlx 0.8.6\n"));
    }

    #[test]
    fn installation_targets_repository_owned_root_with_sqlite_only() {
        assert_eq!(
            install_arguments(Path::new("workspace"), InstallationAction::Install),
            [
                OsString::from("install"),
                OsString::from("sqlx-cli"),
                OsString::from("--version"),
                OsString::from("0.9.0"),
                OsString::from("--no-default-features"),
                OsString::from("--features"),
                OsString::from("sqlite"),
                OsString::from("--root"),
                Path::new("workspace")
                    .join(".run")
                    .join("tools")
                    .join("sqlx-cli-0.9.0")
                    .into_os_string(),
            ]
        );
    }

    #[test]
    fn exact_version_without_sqlite_requires_forced_reinstall() {
        assert_eq!(
            installation_action(VersionProbe::Matches, false),
            InstallationAction::Repair
        );
        assert!(
            install_arguments(Path::new("workspace"), InstallationAction::Repair)
                .ends_with(&[OsString::from("--force")])
        );
        assert!(
            !install_arguments(Path::new("workspace"), InstallationAction::Install)
                .contains(&OsString::from("--force"))
        );
    }

    #[test]
    fn exact_version_with_sqlite_stays_installed() {
        assert_eq!(
            installation_action(VersionProbe::Matches, true),
            InstallationAction::Keep
        );
    }

    #[test]
    fn wrong_version_installs_pinned_sqlite_cli() {
        assert_eq!(
            installation_action(VersionProbe::Mismatch, false),
            InstallationAction::Install
        );
    }

    #[test]
    fn unrunnable_cached_executable_requires_forced_reinstall() {
        let missing = Path::new("does-not-exist").join("sqlx");

        assert_eq!(version_probe(&missing), VersionProbe::Broken);
        assert_eq!(
            installation_action(VersionProbe::Broken, false),
            InstallationAction::Repair
        );
    }
}
