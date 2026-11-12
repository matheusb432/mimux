//! Where the quake window docks: `edge`, `width_percent`, `height_percent`, `monitor`, and
//! `autohide` under `[quake]` in Mimux's configuration, each defaulting when absent.

use std::path::{Path, PathBuf};

use mimux_models::quake::placement::{
    QuakeEdge, QuakeMonitorPolicy, QuakePlacement, QuakeSize, WorkAreaFraction,
};
use thiserror::Error;
use toml_edit::{DocumentMut, Item};

use crate::local_server::{LocalServerError, read_configuration};

#[derive(Debug, Error)]
pub enum QuakePlacementReadError {
    #[error(transparent)]
    Configuration(#[from] LocalServerError),
    #[error("`quake.{key}` in `{}` must be {expected}", configuration.display())]
    SettingInvalid {
        key: &'static str,
        expected: &'static str,
        configuration: PathBuf,
    },
}

/// Reads the quake's placement from the configuration at `configuration`. It reads a file, so
/// call it where blocking is allowed.
pub fn read_quake_placement(
    configuration: &Path,
) -> Result<QuakePlacement, QuakePlacementReadError> {
    configured_placement(&read_configuration(configuration)?, configuration)
}

const EDGE_EXPECTED: &str = "`top`, `right`, `bottom`, or `left`";
const MONITOR_EXPECTED: &str = "`primary`, `pointer`, or `focus`";
const PERCENT_EXPECTED: &str = "a whole percent of the work area from 10 to 100";

fn configured_placement(
    document: &DocumentMut,
    configuration: &Path,
) -> Result<QuakePlacement, QuakePlacementReadError> {
    let invalid = |key, expected| QuakePlacementReadError::SettingInvalid {
        key,
        expected,
        configuration: configuration.to_owned(),
    };
    let Some(quake) = document.get("quake") else {
        return Ok(QuakePlacement::default());
    };
    let quake = quake
        .as_table_like()
        .ok_or_else(|| invalid("edge", "a table holding the quake's settings"))?;
    let edge = match quake.get("edge") {
        None => QuakeEdge::default(),
        Some(item) => item
            .as_str()
            .and_then(|text| text.parse().ok())
            .ok_or_else(|| invalid("edge", EDGE_EXPECTED))?,
    };
    let percent = |key, item: Option<&Item>, default| match item {
        None => Ok(default),
        Some(item) => item
            .as_integer()
            .and_then(|percent| u16::try_from(percent).ok())
            .and_then(|percent| WorkAreaFraction::try_from_percent(percent).ok())
            .ok_or_else(|| invalid(key, PERCENT_EXPECTED)),
    };
    let default_size = QuakeSize::default_for(edge);
    let size = QuakeSize {
        width: percent(
            "width_percent",
            quake.get("width_percent"),
            default_size.width,
        )?,
        height: percent(
            "height_percent",
            quake.get("height_percent"),
            default_size.height,
        )?,
    };
    let monitor = match quake.get("monitor") {
        None => QuakeMonitorPolicy::default(),
        Some(item) => item
            .as_str()
            .and_then(|text| text.parse().ok())
            .ok_or_else(|| invalid("monitor", MONITOR_EXPECTED))?,
    };
    let autohide = match quake.get("autohide") {
        None => false,
        Some(item) => item
            .as_bool()
            .ok_or_else(|| invalid("autohide", "`true` or `false`"))?,
    };
    Ok(QuakePlacement {
        edge,
        size,
        monitor,
        autohide,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(contents: &str) -> Result<QuakePlacement, QuakePlacementReadError> {
        configured_placement(&contents.parse().unwrap(), Path::new("config.toml"))
    }

    fn share(percent: u16) -> WorkAreaFraction {
        WorkAreaFraction::try_from_percent(percent).unwrap()
    }

    #[test]
    fn an_unconfigured_quake_docks_by_default() {
        for absent in [
            "",
            "[server]\nport = 7000\n",
            "[quake]\nstartup_projects = []\n",
        ] {
            assert_eq!(
                read(absent).unwrap(),
                QuakePlacement::default(),
                "{absent:?}"
            );
        }
    }

    #[test]
    fn configured_keys_replace_their_defaults_and_the_edge_picks_the_size_defaults() {
        let placement = read(
            "[quake]\nedge = 'left'\nwidth_percent = 55\nmonitor = 'pointer'\nautohide = true\n",
        )
        .unwrap();
        assert_eq!(placement.edge, QuakeEdge::Left);
        assert_eq!(placement.size.width, share(55));
        assert_eq!(placement.size.height, share(100));
        assert_eq!(placement.monitor, QuakeMonitorPolicy::Pointer);
        assert!(placement.autohide);

        let top = read("[quake]\nedge = 'top'\n").unwrap();
        assert_eq!(top.size, QuakeSize::default_for(QuakeEdge::Top));
    }

    #[test]
    fn an_invalid_value_names_its_key() {
        for (contents, key) in [
            ("quake = 1\n", "edge"),
            ("[quake]\nedge = 'middle'\n", "edge"),
            ("[quake]\nedge = 3\n", "edge"),
            ("[quake]\nwidth_percent = 5\n", "width_percent"),
            ("[quake]\nheight_percent = 101\n", "height_percent"),
            ("[quake]\nheight_percent = '50'\n", "height_percent"),
            ("[quake]\nwidth_percent = -40\n", "width_percent"),
            ("[quake]\nmonitor = 'mouse'\n", "monitor"),
            ("[quake]\nautohide = 'yes'\n", "autohide"),
        ] {
            let found = match read(contents) {
                Err(QuakePlacementReadError::SettingInvalid { key, .. }) => Some(key),
                _ => None,
            };
            assert_eq!(found, Some(key), "{contents}");
        }
    }
}
