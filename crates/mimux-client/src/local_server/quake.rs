//! The projects the quake window opens at launch: `quake.startup_projects` in Mimux's
//! configuration, else none; [`placement`] reads where it docks.

pub mod placement;

use std::path::{Path, PathBuf};

use mimux_models::quake::{QUAKE_STARTUP_PROJECTS_MAX, QuakeStartupProjects};
use thiserror::Error;
use toml_edit::DocumentMut;

use super::{LocalServerError, read_configuration};

#[derive(Debug, Error)]
pub enum QuakeStartupProjectsReadError {
    #[error(transparent)]
    Configuration(#[from] LocalServerError),
    #[error(
        "`quake.startup_projects` in `{}` must list up to {QUAKE_STARTUP_PROJECTS_MAX} project IDs \
         or names, such as `[\"work\", \"notes\"]`",
        configuration.display()
    )]
    SettingInvalid { configuration: PathBuf },
}

/// Reads `quake.startup_projects` from the configuration at `configuration`. It reads a file, so
/// call it where blocking is allowed.
pub fn read_quake_startup_projects(
    configuration: &Path,
) -> Result<QuakeStartupProjects, QuakeStartupProjectsReadError> {
    configured_startup_projects(&read_configuration(configuration)?, configuration)
}

fn configured_startup_projects(
    document: &DocumentMut,
    configuration: &Path,
) -> Result<QuakeStartupProjects, QuakeStartupProjectsReadError> {
    let invalid = || QuakeStartupProjectsReadError::SettingInvalid {
        configuration: configuration.to_owned(),
    };
    let Some(quake) = document.get("quake") else {
        return Ok(QuakeStartupProjects::default());
    };
    let Some(projects) = quake
        .as_table_like()
        .ok_or_else(invalid)?
        .get("startup_projects")
    else {
        return Ok(QuakeStartupProjects::default());
    };
    let entries = projects
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|entry| entry.as_str().map(str::to_owned).ok_or_else(invalid))
        .collect::<Result<Vec<_>, _>>()?;
    QuakeStartupProjects::try_new(entries).map_err(|_| invalid())
}

#[cfg(test)]
mod tests {
    use mimux_models::ProjectReference;

    use super::*;

    #[test]
    fn startup_projects_are_empty_until_the_configuration_lists_valid_ones() {
        let path = Path::new("config.toml");
        let read = |contents: &str| configured_startup_projects(&contents.parse().unwrap(), path);
        for absent in [
            "",
            "[server]\nport = 7000\n",
            "[quake]\n",
            "[quake]\nother = 1\n",
            "[quake]\nstartup_projects = []\n",
        ] {
            assert_eq!(
                read(absent).unwrap(),
                QuakeStartupProjects::default(),
                "{absent:?}"
            );
        }
        let listed = read("[quake]\nstartup_projects = ['orca', \"deep-notes\"]\n").unwrap();
        let texts: Vec<_> = listed
            .as_slice()
            .iter()
            .map(ProjectReference::as_str)
            .collect();
        assert_eq!(texts, ["orca", "deep-notes"]);
        let too_many = format!(
            "[quake]\nstartup_projects = [{}]\n",
            vec!["'work'"; QUAKE_STARTUP_PROJECTS_MAX + 1].join(", ")
        );
        for invalid in [
            "quake = 1\n",
            "[quake]\nstartup_projects = 'orca'\n",
            "[quake]\nstartup_projects = ['orca', 5]\n",
            "[quake]\nstartup_projects = ['']\n",
            &too_many,
        ] {
            assert!(
                matches!(
                    read(invalid),
                    Err(QuakeStartupProjectsReadError::SettingInvalid { .. })
                ),
                "{invalid}"
            );
        }
    }
}
