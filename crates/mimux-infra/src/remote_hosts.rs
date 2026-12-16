//! The other hosts this machine reaches over SSH, listed as `remote.hosts` in the user's
//! `config.toml`, the one among them whose branches this machine's checkouts track,
//! `remote.upstream`, what waking each takes, `remote.wake`, the page that wakes them while none
//! answers, `remote.wake_relay`, and this machine's own name among them, `remote.name`.

use std::{
    ffi::OsString,
    io,
    net::IpAddr,
    path::{Path, PathBuf},
};

use mimux_models::{
    MachineName, RemoteHost, RemoteHostWakeTarget, RemoteHostWakeTargets,
    connections::{HttpsConnectionOrigin, wake_relay::WakeRelayAddress},
    wake_on_lan::MacAddress,
};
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
    #[error("`remote.wake` in `{}` {detail}", path.display())]
    InvalidWake { path: PathBuf, detail: String },
    #[error("`remote.wake_relay` in `{}` {detail}", path.display())]
    InvalidWakeRelay { path: PathBuf, detail: String },
    #[error("`git` in `{}` {detail}", path.display())]
    InvalidGit { path: PathBuf, detail: String },
    #[error("`server` in `{}` {detail}", path.display())]
    InvalidProxy { path: PathBuf, detail: &'static str },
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

/// Reads the configured hosts and upstream; a missing file or list names none.
pub fn read(path: &Path) -> Result<RemoteHostsConfig, RemoteHostsConfigError> {
    let Some(document) = read_document(path)? else {
        return Ok(RemoteHostsConfig::default());
    };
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

/// The HTTPS origin served by a local reverse proxy and the additional address for direct UDP.
#[derive(Debug)]
pub struct ProxyConfig {
    pub origin: HttpsConnectionOrigin,
    pub stream_ip: Option<IpAddr>,
}

pub fn read_proxy(path: &Path) -> Result<Option<ProxyConfig>, RemoteHostsConfigError> {
    let document = read_document(path)?.unwrap_or_default();
    let Some(server) = document.get("server") else {
        return Ok(None);
    };
    let invalid = |detail| RemoteHostsConfigError::InvalidProxy {
        path: path.to_owned(),
        detail,
    };
    let server = server
        .as_table_like()
        .ok_or_else(|| invalid("must be a table"))?;
    let stream_ip = server.get("proxy_stream_ip");
    let Some(origin) = server.get("proxy_origin") else {
        if stream_ip.is_some() {
            return Err(invalid("`proxy_stream_ip` requires `proxy_origin`"));
        }
        return Ok(None);
    };
    let origin = origin
        .as_str()
        .and_then(|value| HttpsConnectionOrigin::try_new(value).ok())
        .ok_or_else(|| invalid("`proxy_origin` must be an HTTPS origin without a path"))?;
    let stream_ip = stream_ip
        .map(|item| {
            item.as_str()
                .and_then(|value| value.parse::<IpAddr>().ok())
                .filter(|ip| {
                    !ip.to_canonical().is_unspecified() && !ip.to_canonical().is_multicast()
                })
                .ok_or_else(|| invalid("`proxy_stream_ip` must name a specific local IP address"))
        })
        .transpose()?;
    Ok(Some(ProxyConfig { origin, stream_ip }))
}

/// Background Git operations configured independently of SSH session access.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GitConfig {
    pub box_sync: bool,
    pub periodic_fetch: bool,
}

pub fn read_git(path: &Path) -> Result<GitConfig, RemoteHostsConfigError> {
    let document = read_document(path)?.unwrap_or_default();
    let invalid = |detail| RemoteHostsConfigError::InvalidGit {
        path: path.to_owned(),
        detail,
    };
    let git = document
        .get("git")
        .map(|item| {
            item.as_table_like()
                .ok_or_else(|| invalid("must be a table".to_owned()))
        })
        .transpose()?;
    let setting = |key: &str, default| {
        git.and_then(|table| table.get(key))
            .map_or(Ok(default), |item| {
                item.as_bool()
                    .ok_or_else(|| invalid(format!("setting `{key}` must be true or false")))
            })
    };
    Ok(GitConfig {
        box_sync: setting("box_sync", false)?,
        periodic_fetch: setting("periodic_fetch", true)?,
    })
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

/// Reads `remote.wake`, the wake target of this machine and of each of `hosts` that has one; a
/// missing file or table names none.
pub fn read_wake_targets(
    path: &Path,
    hosts: &[RemoteHost],
) -> Result<RemoteHostWakeTargets, RemoteHostsConfigError> {
    let Some(document) = read_document(path)? else {
        return Ok(RemoteHostWakeTargets::default());
    };
    parse_wake_targets(&document, hosts).map_err(|detail| RemoteHostsConfigError::InvalidWake {
        path: path.to_owned(),
        detail,
    })
}

/// Reads `remote.wake_relay`, the address of the page that wakes the hosts while none of them
/// answers; a missing file or key names none.
pub fn read_wake_relay(path: &Path) -> Result<Option<WakeRelayAddress>, RemoteHostsConfigError> {
    let Some(document) = read_document(path)? else {
        return Ok(None);
    };
    parse_wake_relay(&document).map_err(|detail| RemoteHostsConfigError::InvalidWakeRelay {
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

/// mimux-cli's `UserConfig::machine_name` accepts the same values for `mimux setup` and
/// `mimux connect`.
fn parse_name(document: &toml_edit::DocumentMut) -> Result<Option<MachineName>, String> {
    let Some(name) = document.get("remote").and_then(|remote| remote.get("name")) else {
        return Ok(None);
    };
    let name = name
        .as_str()
        .ok_or_else(|| "must be this machine's name as a string, such as \"desk\"".to_owned())?;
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

/// `remote.wake_relay` is a string key inside `[remote]`, so a configuration manager that owns
/// the table up to the next header can write it.
fn parse_wake_relay(document: &toml_edit::DocumentMut) -> Result<Option<WakeRelayAddress>, String> {
    let Some(relay) = document
        .get("remote")
        .and_then(|remote| remote.get("wake_relay"))
    else {
        return Ok(None);
    };
    let relay = relay.as_str().ok_or_else(|| {
        "must be the wake page's address as a string, such as \"http://phone:7979/\"".to_owned()
    })?;
    WakeRelayAddress::parse(relay)
        .map(Some)
        .map_err(|error| format!("is `{relay}`, which {error}"))
}

#[cfg(test)]
const WAKE_EXAMPLE_DESKTOP: &str =
    "{ mac = \"00:11:22:33:44:55\", home_gateway_mac = \"66:77:88:99:aa:bb\" }";
const WAKE_EXAMPLE: &str =
    "{ desktop = { mac = \"00:11:22:33:44:55\", home_gateway_mac = \"66:77:88:99:aa:bb\" } }";
const WAKE_MAC: &str = "mac";
const WAKE_HOME_GATEWAY_MAC: &str = "home_gateway_mac";

/// `remote.wake` is a table, usually written inline, from each host, or this machine's `name`, to
/// its card address and its home network's gateway card address.
fn parse_wake_targets(
    document: &toml_edit::DocumentMut,
    hosts: &[RemoteHost],
) -> Result<RemoteHostWakeTargets, String> {
    let Some(wake) = document.get("remote").and_then(|remote| remote.get("wake")) else {
        return Ok(RemoteHostWakeTargets::default());
    };
    let wake = wake.as_table_like().ok_or_else(|| {
        format!("must be a table of each host's wake target, such as `{WAKE_EXAMPLE}`")
    })?;
    let mut targets = Vec::new();
    for (host, target) in wake.iter() {
        let host = RemoteHost::try_new(host.to_owned())
            .map_err(|error| format!("names `{host}`, but {error}"))?;
        let target = target.as_table_like().ok_or_else(|| {
            format!("gives `{host}` a value that is not a table of `{WAKE_MAC}` and `{WAKE_HOME_GATEWAY_MAC}`")
        })?;
        if let Some((field, _)) = target
            .iter()
            .find(|(field, _)| ![WAKE_MAC, WAKE_HOME_GATEWAY_MAC].contains(field))
        {
            return Err(format!(
                "gives `{host}` `{field}`, which is neither `{WAKE_MAC}` nor `{WAKE_HOME_GATEWAY_MAC}`"
            ));
        }
        let mac = |field: &str| -> Result<MacAddress, String> {
            let value = target
                .get(field)
                .ok_or_else(|| format!("gives `{host}` no `{field}`"))?
                .as_str()
                .ok_or_else(|| format!("gives `{host}` a `{field}` that is not a string"))?;
            value
                .parse()
                .map_err(|error| format!("gives `{host}` a `{field}` that {error}"))
        };
        let target = RemoteHostWakeTarget {
            mac: mac(WAKE_MAC)?,
            home_gateway_mac: mac(WAKE_HOME_GATEWAY_MAC)?,
        };
        targets.push((host, target));
    }
    let this_machine = parse_name(document)
        .ok()
        .flatten()
        .map(|name| name.as_remote_host().clone());
    let machines = hosts
        .iter()
        .cloned()
        .chain(this_machine)
        .collect::<Vec<_>>();
    RemoteHostWakeTargets::try_new(targets, &machines).map_err(|error| error.to_string())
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

    #[test]
    fn git_settings_are_independent_of_terminal_peers_and_require_booleans() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("config.toml");
        std::fs::write(&file, "[remote]\nhosts = ['desk']").unwrap();
        assert_eq!(
            read_git(&file).unwrap(),
            GitConfig {
                box_sync: false,
                periodic_fetch: true
            }
        );
        std::fs::write(&file, "[git]\nbox_sync = true\nperiodic_fetch = false").unwrap();
        assert_eq!(
            read_git(&file).unwrap(),
            GitConfig {
                box_sync: true,
                periodic_fetch: false
            }
        );
        for invalid in [
            "git = true",
            "git.box_sync = 1",
            "git.periodic_fetch = 'no'",
        ] {
            std::fs::write(&file, invalid).unwrap();
            assert!(read_git(&file).is_err());
        }
    }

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
    fn wake_targets_are_one_inline_table_inside_remote_keyed_by_configured_host() {
        let targets = |text: &str| {
            let document = text.parse().unwrap();
            let hosts = parse(&document).unwrap();
            parse_wake_targets(&document, &hosts)
        };
        let desktop = RemoteHost::try_new("desktop".to_owned()).unwrap();
        let expected = RemoteHostWakeTarget {
            mac: "00:11:22:33:44:55".parse().unwrap(),
            home_gateway_mac: "66:77:88:99:aa:bb".parse().unwrap(),
        };
        let inline = targets(&format!(
            "[remote]\nname = \"laptop\"\nhosts = [\"desktop\", \"server\"]\nwake = {WAKE_EXAMPLE}\n"
        ))
        .unwrap();
        assert_eq!(inline.get(&desktop), Some(&expected));
        assert_eq!(
            inline.get(&RemoteHost::try_new("server".to_owned()).unwrap()),
            None
        );
        let sub_table = targets(
            "[remote]\nhosts = [\"desktop\"]\n\n[remote.wake.desktop]\nmac = \"00-11-22-33-44-55\"\nhome_gateway_mac = \"66:77:88:99:AA:BB\"\n",
        )
        .unwrap();
        assert_eq!(sub_table.get(&desktop), Some(&expected));
        assert!(
            targets("[remote]\nhosts = [\"desktop\"]\n")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_wake_target_may_name_this_machine_beside_its_hosts() {
        let document = format!(
            "[remote]\nname = \"laptop\"\nhosts = [\"desktop\"]\nwake = {{ laptop = {{ mac = \"00:11:22:33:44:66\", home_gateway_mac = \"66:77:88:99:aa:bb\" }}, desktop = {WAKE_EXAMPLE_DESKTOP} }}\n"
        )
        .parse()
        .unwrap();
        let hosts = parse(&document).unwrap();

        let targets = parse_wake_targets(&document, &hosts).unwrap();

        let laptop = RemoteHost::try_new("laptop".to_owned()).unwrap();
        assert_eq!(
            targets.get(&laptop).map(|target| target.mac.to_string()),
            Some("00:11:22:33:44:66".to_owned())
        );
        assert!(
            targets
                .get(&RemoteHost::try_new("desktop".to_owned()).unwrap())
                .is_some()
        );
    }

    #[test]
    fn a_malformed_wake_target_is_rejected_naming_what_is_wrong() {
        for (wake, detail) in [
            ("\"00:11:22:33:44:55\"", "must be a table"),
            (
                "{ server = { mac = \"00:11:22:33:44:55\", home_gateway_mac = \"66:77:88:99:aa:bb\" } }",
                "neither `remote.name` nor",
            ),
            (
                "{ desktop = \"00:11:22:33:44:55\" }",
                "not a table of `mac`",
            ),
            (
                "{ desktop = { mac = \"00:11:22:33:44:55\" } }",
                "no `home_gateway_mac`",
            ),
            (
                "{ desktop = { mac = \"00:11:22:33:44\", home_gateway_mac = \"66:77:88:99:aa:bb\" } }",
                "`mac` that `00:11:22:33:44` is not a card address",
            ),
            (
                "{ desktop = { mac = 7, home_gateway_mac = \"66:77:88:99:aa:bb\" } }",
                "`mac` that is not a string",
            ),
            (
                "{ desktop = { mac = \"00:11:22:33:44:55\", gateway = \"66:77:88:99:aa:bb\" } }",
                "`gateway`, which is neither",
            ),
        ] {
            let document = format!("[remote]\nhosts = [\"desktop\"]\nwake = {wake}\n")
                .parse()
                .unwrap();
            let hosts = parse(&document).unwrap();
            let error = parse_wake_targets(&document, &hosts).unwrap_err();
            assert!(error.contains(detail), "{wake}: {error}");
        }
    }

    #[test]
    fn the_wake_relay_is_one_address_inside_remote_and_rejected_when_malformed() {
        let relay = |text: &str| {
            parse_wake_relay(&text.parse().unwrap())
                .map(|relay| relay.map(|relay| relay.to_string()))
        };
        assert_eq!(relay("").unwrap(), None);
        assert_eq!(relay("[remote]\nhosts = [\"gus\"]\n").unwrap(), None);
        assert_eq!(
            relay("[remote]\nname = \"tower\"\nwake_relay = \"http://home-phone:7979\"\n").unwrap(),
            Some("http://home-phone:7979/".to_owned())
        );
        for (text, detail) in [
            ("[remote]\nwake_relay = 7979\n", "as a string"),
            (
                "[remote]\nwake_relay = \"home-phone:7979\"\n",
                "is not an `http` or `https` URL",
            ),
            (
                "[remote]\nwake_relay = \"http://user:secret@phone:7979/\"\n",
                "carries a user name or password",
            ),
        ] {
            let error = relay(text).unwrap_err();
            assert!(error.contains(detail), "{text}: {error}");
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
