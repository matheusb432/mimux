//! Locates the socket of the core `hc` reaches from this process, as hc 0.1.21 does, so a
//! process's `HC_TERMINAL_SOCKET` tells whether it runs in one of this core's terminals.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

const DEFAULT_SESSION: &str = "default";

/// The socket `hc` reaches with this process's environment: `HC_SOCKET`, else `socket` in hc's
/// configuration, else `<session>.sock` in `herdr-core` of the runtime directory, or beside the
/// session's state without one.
#[must_use]
pub fn default_core_socket_path() -> PathBuf {
    core_socket_path(
        &|name| std::env::var_os(name).filter(|value| !value.is_empty()),
        user_runtime_directory(),
    )
}

/// `/run/user/<uid>`, which hc takes when `XDG_RUNTIME_DIR` is unset and it exists.
fn user_runtime_directory() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        // SAFETY: `getuid` has no preconditions and cannot fail.
        let user = unsafe { libc::getuid() };
        Some(PathBuf::from(format!("/run/user/{user}"))).filter(|directory| directory.is_dir())
    }
    #[cfg(not(unix))]
    None
}

fn core_socket_path(
    variable: &dyn Fn(&str) -> Option<OsString>,
    user_runtime: Option<PathBuf>,
) -> PathBuf {
    let session = variable("HC_SESSION")
        .and_then(|session| session.into_string().ok())
        .map(|session| session.trim().to_owned())
        .filter(|session| !session.is_empty())
        .unwrap_or_else(|| DEFAULT_SESSION.to_owned());
    if let Some(socket) = variable("HC_SOCKET") {
        return socket.into();
    }
    let home = variable("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    let configuration = variable("XDG_CONFIG_HOME")
        .map_or_else(|| home.join(".config"), PathBuf::from)
        .join("herdr-core/config.toml");
    if let Some(socket) = configured_socket(&configuration) {
        return socket;
    }
    let file_name = format!("{session}.sock");
    match variable("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .or(user_runtime)
    {
        Some(runtime) => runtime.join("herdr-core").join(file_name),
        None => variable("XDG_STATE_HOME")
            .map_or_else(|| home.join(".local/state"), PathBuf::from)
            .join("herdr-core")
            .join(&session)
            .join(file_name),
    }
}

/// The `socket` key of hc's configuration; an unreadable or invalid file names none, as hc then
/// refuses to start rather than choosing another socket.
fn configured_socket(configuration: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(configuration).ok()?;
    let document = text.parse::<toml_edit::DocumentMut>().ok()?;
    document.get("socket")?.as_str().map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn socket_of(variables: &[(&str, &str)], user_runtime: Option<&str>) -> PathBuf {
        let variables = variables
            .iter()
            .map(|(name, value)| ((*name).to_owned(), OsString::from(*value)))
            .collect::<HashMap<_, _>>();
        core_socket_path(
            &|name| variables.get(name).cloned(),
            user_runtime.map(PathBuf::from),
        )
    }

    #[test]
    fn the_socket_lives_in_the_runtime_directory_under_its_session() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path().to_str().unwrap();
        assert_eq!(
            socket_of(&[("HOME", home), ("XDG_RUNTIME_DIR", "/run/user/7")], None),
            PathBuf::from("/run/user/7/herdr-core/default.sock")
        );
        assert_eq!(
            socket_of(
                &[("HOME", home), ("HC_SESSION", " dev ")],
                Some("/run/user/7")
            ),
            PathBuf::from("/run/user/7/herdr-core/dev.sock")
        );
        assert_eq!(
            socket_of(&[("HOME", home), ("XDG_STATE_HOME", "/state")], None),
            PathBuf::from("/state/herdr-core/default/default.sock")
        );
        assert_eq!(
            socket_of(&[("HOME", home)], None),
            Path::new(home).join(".local/state/herdr-core/default/default.sock")
        );
    }

    #[test]
    fn hc_socket_and_then_the_configuration_choose_another_socket() {
        let configuration = tempfile::tempdir().unwrap();
        let config_home = configuration.path().to_str().unwrap();
        std::fs::create_dir(configuration.path().join("herdr-core")).unwrap();
        std::fs::write(
            configuration.path().join("herdr-core/config.toml"),
            "shell = [\"zsh\"]\nsocket = \"/tmp/hc/configured.sock\"\n",
        )
        .unwrap();
        let runtime = ("XDG_RUNTIME_DIR", "/run/user/7");

        assert_eq!(
            socket_of(&[("XDG_CONFIG_HOME", config_home), runtime], None),
            PathBuf::from("/tmp/hc/configured.sock")
        );
        assert_eq!(
            socket_of(
                &[
                    ("XDG_CONFIG_HOME", config_home),
                    ("HC_SOCKET", "/tmp/hc/chosen.sock"),
                    runtime
                ],
                None
            ),
            PathBuf::from("/tmp/hc/chosen.sock")
        );
    }
}
