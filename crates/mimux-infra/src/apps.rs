//! Local apps, listed as `[[apps]]` in the user's `config.toml`, and their Unix sockets.

use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use mimux_application::ports::{AppSocketError, LocalAppSockets};
use mimux_models::apps::{AppId, AppName, AppSocketPath, AppStartCommand, LocalApp, LocalApps};
use thiserror::Error;
use toml_edit::{Item, TableLike, Value};

mod start;

pub use start::LocalAppProcesses;

/// How long connecting to an app's socket may take.
pub const APP_SOCKET_CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

const APP_KEYS: [&str; 4] = ["id", "name", "socket", "start"];

#[derive(Debug, Error)]
pub enum AppsConfigError {
    #[error("reading `{}`", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("`{}` is not valid TOML: {detail}", path.display())]
    Syntax { path: PathBuf, detail: String },
    #[error("`apps` in `{}` {detail}", path.display())]
    Invalid { path: PathBuf, detail: String },
}

/// Reads the configured apps in configuration order; a missing file or list names none.
pub fn read(path: &Path) -> Result<LocalApps, AppsConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(LocalApps::default()),
        Err(source) => {
            return Err(AppsConfigError::Read {
                path: path.to_owned(),
                source,
            });
        }
    };
    let document =
        text.parse::<toml_edit::DocumentMut>()
            .map_err(|error| AppsConfigError::Syntax {
                path: path.to_owned(),
                detail: error.to_string(),
            })?;
    parse(&document).map_err(|detail| AppsConfigError::Invalid {
        path: path.to_owned(),
        detail,
    })
}

fn parse(document: &toml_edit::DocumentMut) -> Result<LocalApps, String> {
    const NOT_A_LIST: &str = "must be an array of tables, as `[[apps]]` writes them";
    let Some(apps) = document.get("apps") else {
        return Ok(LocalApps::default());
    };
    let entries: Vec<&dyn TableLike> = match apps {
        Item::ArrayOfTables(tables) => tables.iter().map(|table| table as &dyn TableLike).collect(),
        Item::Value(Value::Array(array)) => array
            .iter()
            .map(|value| {
                value
                    .as_inline_table()
                    .map(|table| table as &dyn TableLike)
                    .ok_or_else(|| NOT_A_LIST.to_owned())
            })
            .collect::<Result<_, _>>()?,
        _ => return Err(NOT_A_LIST.to_owned()),
    };
    let apps = entries
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            parse_app(entry).map_err(|detail| format!("entry {}: {detail}", index + 1))
        })
        .collect::<Result<Vec<_>, _>>()?;
    LocalApps::try_new(apps).map_err(|error| error.to_string())
}

fn parse_app(entry: &dyn TableLike) -> Result<LocalApp, String> {
    if let Some((key, _)) = entry.iter().find(|(key, _)| !APP_KEYS.contains(key)) {
        return Err(format!("has the unknown key `{key}`"));
    }
    let text = |key: &str| {
        entry
            .get(key)
            .ok_or_else(|| format!("has no `{key}`"))?
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("gives `{key}` a value that is not a string"))
    };
    let id = text("id")?;
    let id =
        AppId::try_new(id.clone()).map_err(|error| format!("gives the ID `{id}`, but {error}"))?;
    let name =
        AppName::try_new(text("name")?).map_err(|error| format!("names `{id}`, but {error}"))?;
    let socket = AppSocketPath::try_new(text("socket")?)
        .map_err(|error| format!("gives `{id}` a socket that is not absolute: {error}"))?;
    let start = entry
        .get("start")
        .map(|start| {
            let arguments = start
                .as_array()
                .and_then(|arguments| {
                    arguments
                        .iter()
                        .map(|argument| argument.as_str().map(str::to_owned))
                        .collect::<Option<Vec<_>>>()
                })
                .ok_or_else(|| format!("gives `{id}` a `start` that is not an array of strings"))?;
            AppStartCommand::try_new(arguments)
                .map_err(|error| format!("gives `{id}` a `start` command, but {error}"))
        })
        .transpose()?;
    Ok(LocalApp {
        id,
        name,
        socket,
        start,
    })
}

/// Connects to apps' sockets directly.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalAppSocketClient;

impl LocalAppSockets for LocalAppSocketClient {
    async fn probe(&self, socket: &AppSocketPath) -> Result<(), AppSocketError> {
        connect(socket).await.map(drop)
    }
}

/// Connects to the app's socket within [`APP_SOCKET_CONNECT_TIMEOUT`] and refuses a peer that
/// runs as another user, since the socket's permissions are the app's only authentication.
#[cfg(unix)]
pub async fn connect(socket: &AppSocketPath) -> Result<tokio::net::UnixStream, AppSocketError> {
    let stream = tokio::time::timeout(
        APP_SOCKET_CONNECT_TIMEOUT,
        tokio::net::UnixStream::connect(socket.as_ref()),
    )
    .await
    .map_err(|_| AppSocketError::Unreachable(io::ErrorKind::TimedOut.into()))?
    .map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => AppSocketError::Missing,
        io::ErrorKind::ConnectionRefused => AppSocketError::Refused,
        _ => AppSocketError::Unreachable(error),
    })?;
    let peer = stream.peer_cred()?.uid();
    // `getuid` has no preconditions and cannot fail.
    let own = unsafe { libc::getuid() };
    if peer != own {
        return Err(AppSocketError::ForeignPeer { uid: peer });
    }
    Ok(stream)
}

/// Apps serve on Unix sockets, which this platform's server does not reach; the stream type only
/// meets callers' I/O bounds, since no stream is ever returned.
#[cfg(not(unix))]
pub async fn connect(_socket: &AppSocketPath) -> Result<tokio::io::DuplexStream, AppSocketError> {
    Err(AppSocketError::Unreachable(
        io::ErrorKind::Unsupported.into(),
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    fn apps(text: &str) -> Result<LocalApps, String> {
        parse(&text.parse().unwrap())
    }

    const HERON: &str = "[[apps]]\nid = \"heron\"\nname = \"Heron\"\n\
                           socket = \"/run/user/1000/heron/web.sock\"\n\
                           start = [\"/home/ana/.local/bin/heron\", \"server\", \"start\"]\n";

    #[test]
    fn apps_keep_configuration_order_with_optional_start_commands() {
        assert!(apps("").unwrap().is_empty());
        let listed = apps(&format!(
            "{HERON}\n[[apps]]\nid = \"notes\"\nname = \"Notes\"\nsocket = \"/tmp/notes.sock\"\n"
        ))
        .unwrap();
        let summary: Vec<_> = listed
            .iter()
            .map(|app| {
                (
                    app.id.as_ref(),
                    app.name.as_ref(),
                    app.socket.as_ref(),
                    app.start.as_ref().map(AppStartCommand::argv),
                )
            })
            .collect();
        let heron_start = [
            "/home/ana/.local/bin/heron".to_owned(),
            "server".to_owned(),
            "start".to_owned(),
        ];
        assert_eq!(
            summary,
            [
                (
                    "heron",
                    "Heron",
                    "/run/user/1000/heron/web.sock",
                    Some(&heron_start[..])
                ),
                ("notes", "Notes", "/tmp/notes.sock", None),
            ]
        );
        assert_eq!(
            apps("apps = [{ id = \"a\", name = \"A\", socket = \"/a.sock\" }]\n")
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn unknown_keys_duplicates_and_invalid_values_are_rejected() {
        let app = |extra: &str| {
            format!("[[apps]]\nid = \"a\"\nname = \"A\"\nsocket = \"/a.sock\"\n{extra}")
        };
        let nine = (0..9)
            .map(|index| {
                format!("[[apps]]\nid = \"a{index}\"\nname = \"A\"\nsocket = \"/a.sock\"\n")
            })
            .collect::<Vec<_>>()
            .concat();
        for (text, detail) in [
            ("apps = \"heron\"\n".to_owned(), "array of tables"),
            ("[apps]\nid = \"a\"\n".to_owned(), "array of tables"),
            (app("port = 80\n"), "unknown key `port`"),
            (app("") + &app(""), "`a` twice"),
            (nine, "more than 8"),
            (
                "[[apps]]\nname = \"A\"\nsocket = \"/a.sock\"\n".to_owned(),
                "no `id`",
            ),
            (
                "[[apps]]\nid = \"A\"\nname = \"A\"\nsocket = \"/a.sock\"\n".to_owned(),
                "ID `A`",
            ),
            (
                "[[apps]]\nid = \"a\"\nname = \"A\"\nsocket = \"run/a.sock\"\n".to_owned(),
                "not absolute",
            ),
            (
                "[[apps]]\nid = \"a\"\nname = \"\"\nsocket = \"/a.sock\"\n".to_owned(),
                "names `a`",
            ),
            (app("start = []\n"), "`start` command"),
            (app("start = [\"heron\", \"\"]\n"), "`start` command"),
            (app("start = [\"bin/heron\"]\n"), "`start` command"),
            (
                app("start = \"heron server start\"\n"),
                "array of strings",
            ),
        ] {
            let error = apps(&text).unwrap_err();
            assert!(error.contains(detail), "{text}: {error}");
        }
    }

    #[test]
    fn a_missing_file_names_no_apps() {
        let directory = tempfile::tempdir().unwrap();
        assert!(
            read(&directory.path().join("config.toml"))
                .unwrap()
                .is_empty()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_probe_tells_a_missing_or_refusing_socket_from_one_that_answers() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("app.sock");
        let socket = AppSocketPath::try_new(path.to_str().unwrap().to_owned()).unwrap();
        assert!(matches!(
            LocalAppSocketClient.probe(&socket).await,
            Err(AppSocketError::Missing)
        ));
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        assert!(LocalAppSocketClient.probe(&socket).await.is_ok());
        drop(listener);
        assert!(matches!(
            LocalAppSocketClient.probe(&socket).await,
            Err(AppSocketError::Refused)
        ));
    }
}
