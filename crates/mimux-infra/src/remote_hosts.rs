//! The other hosts this machine reaches over SSH, listed as `remote.hosts` in the user's
//! `config.toml`, the one among them whose branches this machine's checkouts track,
//! `remote.upstream`, and this machine's own name among them, `remote.name`.

use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
};

use mimux_models::{MachineName, RemoteHost};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RemoteHostsConfigError {
    #[error("reading `{}`", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("`{}` is not valid TOML: {detail}", path.display())]
    Syntax { path: PathBuf, detail: String },
    #[error("`remote.hosts` in `{}` {detail}", path.display())]
    Invalid { path: PathBuf, detail: String },
    #[error("`remote.name` in `{}` {detail}", path.display())]
    InvalidName { path: PathBuf, detail: String },
    #[error("`remote.upstream` in `{}` {detail}", path.display())]
    InvalidUpstream { path: PathBuf, detail: String },
    #[error(
        "`ghostty.hosts` in `{}` moved to `remote.hosts`; move the list under a `[remote]` table",
        path.display()
    )]
    MovedGhosttyHosts { path: PathBuf },
    #[error("the platform user configuration directory is unavailable; set MIMUX_CONFIG")]
    NoConfigDirectory,
}

/// `MIMUX_CONFIG`, or `mimux/config.toml` in the platform configuration directory.
pub fn config_path(override_path: Option<OsString>) -> Result<PathBuf, RemoteHostsConfigError> {
    if let Some(path) = override_path.filter(|path| !path.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    dirs::config_dir()
        .map(|directory| directory.join("mimux").join("config.toml"))
        .ok_or(RemoteHostsConfigError::NoConfigDirectory)
}

/// The configured hosts in configuration order and the one this machine's checkouts track.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RemoteHostsConfig {
    pub hosts: Vec<RemoteHost>,
    /// One of `hosts`, when configured.
    pub upstream: Option<RemoteHost>,
}

/// Reads the configured hosts and upstream; a missing file or list names none. The list's former
/// `ghostty.hosts` location is rejected rather than ignored, so hosts configured there cannot
/// silently disappear.
pub fn read(path: &Path) -> Result<RemoteHostsConfig, RemoteHostsConfigError> {
    let Some(document) = read_document(path)? else {
        return Ok(RemoteHostsConfig::default());
    };
    if document
        .get("ghostty")
        .and_then(|ghostty| ghostty.get("hosts"))
        .is_some()
    {
        return Err(RemoteHostsConfigError::MovedGhosttyHosts {
            path: path.to_owned(),
        });
    }
    let hosts = parse(&document).map_err(|detail| RemoteHostsConfigError::Invalid {
        path: path.to_owned(),
        detail,
    })?;
    let upstream = parse_upstream(&document, &hosts).map_err(|detail| {
        RemoteHostsConfigError::InvalidUpstream {
            path: path.to_owned(),
            detail,
        }
    })?;
    Ok(RemoteHostsConfig { hosts, upstream })
}

/// Reads `remote.name`, the name this machine's peers' SSH aliases give it; a missing file or key
/// names none.
pub fn read_name(path: &Path) -> Result<Option<MachineName>, RemoteHostsConfigError> {
    let Some(document) = read_document(path)? else {
        return Ok(None);
    };
    parse_name(&document).map_err(|detail| RemoteHostsConfigError::InvalidName {
        path: path.to_owned(),
        detail,
    })
}

fn read_document(path: &Path) -> Result<Option<toml_edit::DocumentMut>, RemoteHostsConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(RemoteHostsConfigError::Read {
                path: path.to_owned(),
                source,
            });
        }
    };
    text.parse::<toml_edit::DocumentMut>()
        .map(Some)
        .map_err(|error| RemoteHostsConfigError::Syntax {
            path: path.to_owned(),
            detail: error.to_string(),
        })
}

fn parse_name(document: &toml_edit::DocumentMut) -> Result<Option<MachineName>, String> {
    let Some(name) = document.get("remote").and_then(|remote| remote.get("name")) else {
        return Ok(None);
    };
    let name = name
        .as_str()
        .ok_or_else(|| "must be this machine's name as a string, such as \"tower\"".to_owned())?;
    MachineName::try_new(name.to_owned())
        .map(Some)
        .map_err(|error| format!("is `{name}`, but {error}"))
}

fn parse_upstream(
    document: &toml_edit::DocumentMut,
    hosts: &[RemoteHost],
) -> Result<Option<RemoteHost>, String> {
    let Some(upstream) = document
        .get("remote")
        .and_then(|remote| remote.get("upstream"))
    else {
        return Ok(None);
    };
    let upstream = upstream
        .as_str()
        .ok_or_else(|| "must name one of `remote.hosts` as a string".to_owned())?;
    let upstream = RemoteHost::try_new(upstream.to_owned())
        .map_err(|error| format!("is `{upstream}`, but {error}"))?;
    if !hosts.contains(&upstream) {
        return Err(format!(
            "is `{upstream}`, which `remote.hosts` does not list"
        ));
    }
    Ok(Some(upstream))
}

fn parse(document: &toml_edit::DocumentMut) -> Result<Vec<RemoteHost>, String> {
    const NOT_A_LIST: &str = "must be an array of SSH host aliases";
    let Some(hosts) = document
        .get("remote")
        .and_then(|remote| remote.get("hosts"))
    else {
        return Ok(Vec::new());
    };
    let hosts = hosts.as_array().ok_or_else(|| NOT_A_LIST.to_owned())?;
    let mut parsed: Vec<RemoteHost> = Vec::with_capacity(hosts.len());
    for host in hosts {
        let host = host.as_str().ok_or_else(|| NOT_A_LIST.to_owned())?;
        let host = RemoteHost::try_new(host.to_owned())
            .map_err(|error| format!("lists `{host}`, but {error}"))?;
        if parsed.contains(&host) {
            return Err(format!("lists `{host}` twice"));
        }
        parsed.push(host);
    }
    Ok(parsed)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    fn hosts(text: &str) -> Result<Vec<String>, String> {
        parse(&text.parse().unwrap()).map(|hosts| hosts.iter().map(ToString::to_string).collect())
    }

    #[test]
    fn hosts_keep_configuration_order_and_reject_malformed_or_repeated_entries() {
        assert_eq!(hosts("").unwrap(), Vec::<String>::new());
        assert_eq!(
            hosts("[remote]\nhosts = [\"notebook\", \"rig\"]\n").unwrap(),
            ["notebook", "rig"]
        );
        for text in [
            "[remote]\nhosts = \"notebook\"\n",
            "[remote]\nhosts = [1]\n",
            "[remote]\nhosts = [\"-oProxyCommand=x\"]\n",
            "[remote]\nhosts = [\"rig\", \"rig\"]\n",
        ] {
            assert!(hosts(text).is_err(), "{text}");
        }
    }

    #[test]
    fn hosts_left_in_their_former_ghostty_table_are_rejected_with_their_new_location() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        for text in [
            "[ghostty]\nhosts = [\"notebook\"]\n",
            "[ghostty]\nhosts = [\"notebook\"]\n\n[remote]\nhosts = [\"notebook\"]\n",
        ] {
            std::fs::write(&path, text).unwrap();
            let error = read(&path).unwrap_err();
            assert!(
                matches!(error, RemoteHostsConfigError::MovedGhosttyHosts { .. }),
                "{text}"
            );
            assert!(
                error.to_string().contains("moved to `remote.hosts`"),
                "{error}"
            );
        }
        std::fs::write(&path, "[ghostty]\nbinary = \"ghostty\"\n").unwrap();
        assert_eq!(read(&path).unwrap(), RemoteHostsConfig::default());
    }

    #[test]
    fn the_upstream_must_name_a_configured_host() {
        let upstream = |text: &str| {
            let document = text.parse().unwrap();
            let hosts = parse(&document).unwrap();
            parse_upstream(&document, &hosts).map(|host| host.map(|host| host.to_string()))
        };
        assert_eq!(upstream("[remote]\nhosts = [\"gus\"]\n").unwrap(), None);
        assert_eq!(
            upstream("[remote]\nhosts = [\"gus\"]\nupstream = \"gus\"\n").unwrap(),
            Some("gus".to_owned())
        );
        for text in [
            "[remote]\nhosts = [\"gus\"]\nupstream = \"tower\"\n",
            "[remote]\nupstream = \"gus\"\n",
            "[remote]\nhosts = [\"gus\"]\nupstream = 1\n",
        ] {
            assert!(upstream(text).is_err(), "{text}");
        }
    }

    #[test]
    fn the_machines_name_is_read_beside_its_hosts_and_rejected_when_malformed() {
        let name = |text: &str| {
            parse_name(&text.parse().unwrap()).map(|name| name.map(|name| name.to_string()))
        };
        assert_eq!(name("").unwrap(), None);
        assert_eq!(name("[remote]\nhosts = [\"gus\"]\n").unwrap(), None);
        assert_eq!(
            name("[remote]\nname = \"tower\"\nhosts = [\"gus\"]\n").unwrap(),
            Some("tower".to_owned())
        );
        for text in ["[remote]\nname = 7\n", "[remote]\nname = \"-tower\"\n"] {
            assert!(name(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_missing_file_names_no_hosts() {
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(
            read(&directory.path().join("config.toml")).unwrap(),
            RemoteHostsConfig::default()
        );
    }
}
