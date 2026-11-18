//! Local apps: programs on this computer that serve HTTP on their own Unix socket, which mimux
//! opens in a sandboxed frame and proxies to. `docs/agents/apps.md` owns the contract.

use std::{
    fmt::{self, Display, Formatter},
    time::Duration,
};

use thiserror::Error;

pub mod items;

/// How many apps one configuration may list.
pub const LOCAL_APPS_MAX: usize = 8;
/// How long a start command may run; it returns once its app serves.
pub const APP_START_COMMAND_DURATION_MAX: Duration = Duration::from_secs(30);
/// How long an app's socket may take to accept a connection after its start command returns.
pub const APP_START_SOCKET_WAIT_MAX: Duration = Duration::from_secs(15);
/// An app grant lapses this long after the last request it authorized.
pub const APP_GRANT_IDLE_LIFETIME: Duration = Duration::from_hours(2);
/// An app grant lapses this long after it was issued, however much it is used.
pub const APP_GRANT_LIFETIME_MAX: Duration = Duration::from_hours(24);

/// Names an app in RPCs and browser routes: 1 to 32 lowercase ASCII letters, digits, or hyphens.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AppId(String);

impl AppId {
    pub const BYTES_MAX: usize = 32;

    pub fn try_new(value: String) -> Result<Self, AppIdError> {
        let is_id = (1..=Self::BYTES_MAX).contains(&value.len())
            && value
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if is_id {
            Ok(Self(value))
        } else {
            Err(AppIdError)
        }
    }
}

impl AsRef<str> for AppId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Display for AppId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("an app ID is 1 to 32 lowercase ASCII letters, digits, or hyphens")]
pub struct AppIdError;

/// What the user sees an app called: 1 to 40 characters without control characters.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppName(String);

impl AppName {
    pub const CHARS_MAX: usize = 40;

    pub fn try_new(value: String) -> Result<Self, AppNameError> {
        let is_name = (1..=Self::CHARS_MAX).contains(&value.chars().count())
            && !value.chars().any(char::is_control);
        if is_name {
            Ok(Self(value))
        } else {
            Err(AppNameError)
        }
    }
}

impl AsRef<str> for AppName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Display for AppName {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("an app name is 1 to 40 characters without control characters")]
pub struct AppNameError;

/// The absolute path of the Unix socket an app serves HTTP on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppSocketPath(String);

impl AppSocketPath {
    pub fn try_new(value: String) -> Result<Self, AppSocketPathError> {
        if value.starts_with('/') && !value.contains('\0') {
            Ok(Self(value))
        } else {
            Err(AppSocketPathError)
        }
    }
}

impl AsRef<str> for AppSocketPath {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Display for AppSocketPath {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("an app socket is an absolute path")]
pub struct AppSocketPathError;

/// The argv mimux runs, never through a shell, when the user opens an app whose socket does not
/// answer: 1 to 16 non-empty arguments, the first an absolute path or a bare program name looked
/// up on mimux's `PATH`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppStartCommand(Vec<String>);

impl AppStartCommand {
    pub const ARGUMENTS_MAX: usize = 16;

    pub fn try_new(arguments: Vec<String>) -> Result<Self, AppStartCommandError> {
        let Some(program) = arguments.first() else {
            return Err(AppStartCommandError);
        };
        let names_program = program.starts_with('/') || !program.contains('/');
        let is_command = arguments.len() <= Self::ARGUMENTS_MAX
            && names_program
            && arguments
                .iter()
                .all(|argument| !argument.is_empty() && !argument.contains('\0'));
        if is_command {
            Ok(Self(arguments))
        } else {
            Err(AppStartCommandError)
        }
    }

    #[must_use]
    pub fn program(&self) -> &str {
        &self.0[0]
    }

    #[must_use]
    pub fn arguments(&self) -> &[String] {
        &self.0[1..]
    }

    /// The program followed by its arguments.
    #[must_use]
    pub fn argv(&self) -> &[String] {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error(
    "a start command is 1 to 16 non-empty arguments, the first an absolute path or a bare program name"
)]
pub struct AppStartCommandError;

/// One configured app.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalApp {
    pub id: AppId,
    pub name: AppName,
    pub socket: AppSocketPath,
    pub start: Option<AppStartCommand>,
}

/// The configured apps in configuration order: at most [`LOCAL_APPS_MAX`], each ID once.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LocalApps(Vec<LocalApp>);

impl LocalApps {
    pub fn try_new(apps: Vec<LocalApp>) -> Result<Self, LocalAppsError> {
        if apps.len() > LOCAL_APPS_MAX {
            return Err(LocalAppsError::TooMany);
        }
        for (index, app) in apps.iter().enumerate() {
            if apps[..index].iter().any(|listed| listed.id == app.id) {
                return Err(LocalAppsError::DuplicateId(app.id.clone()));
            }
        }
        Ok(Self(apps))
    }

    #[must_use]
    pub fn get(&self, id: &AppId) -> Option<&LocalApp> {
        self.0.iter().find(|app| &app.id == id)
    }

    pub fn iter(&self) -> std::slice::Iter<'_, LocalApp> {
        self.0.iter()
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<'apps> IntoIterator for &'apps LocalApps {
    type Item = &'apps LocalApp;
    type IntoIter = std::slice::Iter<'apps, LocalApp>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum LocalAppsError {
    #[error("lists more than 8 apps")]
    TooMany,
    #[error("lists the app ID `{0}` twice")]
    DuplicateId(AppId),
}

/// Where inside an app a frame opens: a relative-path reference from the app's root, at most
/// 1024 printable ASCII bytes, with no scheme, no leading `/`, no backslash, and no `..` segment,
/// including its percent-encoded spellings browsers also resolve; empty means the root.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct AppLink(String);

impl AppLink {
    pub const BYTES_MAX: usize = 1024;

    pub fn try_new(value: String) -> Result<Self, AppLinkError> {
        let path = value.split(['?', '#']).next().unwrap_or_default();
        let first_segment = path.split('/').next().unwrap_or_default();
        let is_link = value.len() <= Self::BYTES_MAX
            && value
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && byte != b'\\')
            && !value.starts_with('/')
            && !first_segment.contains(':')
            && !path.split('/').any(is_parent_segment);
        if is_link {
            Ok(Self(value))
        } else {
            Err(AppLinkError)
        }
    }
}

/// Browsers resolve `.%2e`, `%2e.` and `%2e%2e` as `..` too.
fn is_parent_segment(segment: &str) -> bool {
    ["..", ".%2e", "%2e.", "%2e%2e"]
        .iter()
        .any(|parent| segment.eq_ignore_ascii_case(parent))
}

impl AsRef<str> for AppLink {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Display for AppLink {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error(
    "an app link is a relative path of up to 1024 printable ASCII bytes without a scheme, a leading `/` or a `..` segment"
)]
pub struct AppLinkError;

/// An xdg-activation token the compositor gave mimux-gui's window for the user's click, which lets
/// the app's own window come forward on Wayland: 1 to 256 bytes without whitespace or control
/// characters, as Heron accepts it.
#[derive(Clone, Eq, PartialEq)]
pub struct AppActivationToken(String);

impl AppActivationToken {
    pub const BYTES_MAX: usize = 256;

    pub fn try_new(value: String) -> Result<Self, AppActivationTokenError> {
        let is_token = (1..=Self::BYTES_MAX).contains(&value.len())
            && !value
                .chars()
                .any(|character| character.is_whitespace() || character.is_control());
        if is_token {
            Ok(Self(value))
        } else {
            Err(AppActivationTokenError)
        }
    }
}

impl AsRef<str> for AppActivationToken {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Leaves the token out of logs: it grants focus while it is fresh.
impl fmt::Debug for AppActivationToken {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str("AppActivationToken(..)")
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("an activation token is 1 to 256 bytes without whitespace or control characters")]
pub struct AppActivationTokenError;

/// An absolute path as apps and mimux compare them, normalized lexically without touching the
/// filesystem, since it may name another computer's files: repeated `/` collapse, and `.`
/// segments and a trailing `/` go. A `..` segment is refused rather than resolved.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AppPath(String);

impl AppPath {
    pub const BYTES_MAX: usize = 4096;

    pub fn normalize(path: &str) -> Result<Self, AppPathError> {
        if !path.starts_with('/') || path.len() > Self::BYTES_MAX || path.contains('\0') {
            return Err(AppPathError::Invalid);
        }
        let mut normalized = String::with_capacity(path.len());
        for segment in path
            .split('/')
            .filter(|segment| !matches!(*segment, "" | "."))
        {
            if segment == ".." {
                return Err(AppPathError::ParentSegment);
            }
            normalized.push('/');
            normalized.push_str(segment);
        }
        if normalized.is_empty() {
            normalized.push('/');
        }
        Ok(Self(normalized))
    }

    /// Whether `path` is this path or lies under it, by whole components.
    #[must_use]
    pub fn contains(&self, path: &Self) -> bool {
        let Some(rest) = path.0.strip_prefix(&self.0) else {
            return false;
        };
        rest.is_empty() || rest.starts_with('/') || self.0 == "/"
    }

    /// How many components the path has; the root has none.
    #[must_use]
    pub fn depth(&self) -> usize {
        if self.0 == "/" {
            0
        } else {
            self.0.matches('/').count()
        }
    }
}

impl AsRef<str> for AppPath {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Display for AppPath {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AppPathError {
    #[error("an app path is an absolute path of up to 4096 bytes")]
    Invalid,
    #[error("an app path has no `..` segment")]
    ParentSegment,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_ids_are_short_lowercase_slugs() {
        for id in ["heron", "a", "app-2", &"a".repeat(32)] {
            assert!(AppId::try_new(id.to_owned()).is_ok(), "{id}");
        }
        for id in ["", "Heron", "app_2", "app 2", "é", &"a".repeat(33)] {
            assert!(AppId::try_new(id.to_owned()).is_err(), "{id}");
        }
    }

    #[test]
    fn activation_tokens_are_short_visible_strings_kept_out_of_logs() {
        for token in ["gnome-shell/Mimux/1234-5-host_TIME67", &"a".repeat(256)] {
            assert!(
                AppActivationToken::try_new(token.to_owned()).is_ok(),
                "{token}"
            );
        }
        for token in ["", "two words", "line\n", "tab\t", &"a".repeat(257)] {
            assert!(
                AppActivationToken::try_new(token.to_owned()).is_err(),
                "{token}"
            );
        }
        let token = AppActivationToken::try_new("secret".to_owned()).unwrap();
        assert!(!format!("{token:?}").contains("secret"));
    }

    #[test]
    fn app_names_are_short_single_lines() {
        for name in ["Heron", "Café ☕", &"é".repeat(40)] {
            assert!(AppName::try_new(name.to_owned()).is_ok(), "{name}");
        }
        for name in ["", "Two\nlines", &"a".repeat(41)] {
            assert!(AppName::try_new(name.to_owned()).is_err(), "{name}");
        }
    }

    #[test]
    fn start_commands_name_an_absolute_or_bare_program_and_non_empty_arguments() {
        let command = |arguments: &[&str]| {
            AppStartCommand::try_new(
                arguments
                    .iter()
                    .map(|&argument| argument.to_owned())
                    .collect(),
            )
        };
        let start = command(&["/usr/bin/heron", "server", "start"]).unwrap();
        assert_eq!(start.program(), "/usr/bin/heron");
        assert_eq!(start.arguments(), ["server", "start"]);
        assert!(command(&["heron"]).is_ok());
        assert!(command(&["a"; 16]).is_ok());
        for arguments in [
            &[][..],
            &["bin/heron"],
            &["./heron"],
            &["heron", ""],
            &[""],
            &["a"; 17],
        ] {
            assert!(command(arguments).is_err(), "{arguments:?}");
        }
    }

    #[test]
    fn local_apps_hold_at_most_eight_distinct_ids() {
        let app = |id: &str| LocalApp {
            id: AppId::try_new(id.to_owned()).unwrap(),
            name: AppName::try_new("App".to_owned()).unwrap(),
            socket: AppSocketPath::try_new("/run/app.sock".to_owned()).unwrap(),
            start: None,
        };
        let apps = LocalApps::try_new(vec![app("a"), app("b")]).unwrap();
        assert_eq!(
            apps.get(&AppId::try_new("b".to_owned()).unwrap())
                .map(|app| app.id.as_ref()),
            Some("b")
        );
        assert_eq!(
            LocalApps::try_new(vec![app("a"), app("a")]),
            Err(LocalAppsError::DuplicateId(
                AppId::try_new("a".to_owned()).unwrap()
            ))
        );
        let nine = (0..9).map(|index| app(&format!("app-{index}"))).collect();
        assert_eq!(LocalApps::try_new(nine), Err(LocalAppsError::TooMany));
    }

    #[test]
    fn app_paths_normalize_lexically_and_refuse_parent_segments() {
        for (path, normalized) in [
            ("/home/ana/games", "/home/ana/games"),
            ("/home//ana/./games/", "/home/ana/games"),
            ("/", "/"),
            ("//", "/"),
            ("/home/ana/café 2", "/home/ana/café 2"),
        ] {
            assert_eq!(
                AppPath::normalize(path).unwrap().as_ref(),
                normalized,
                "{path}"
            );
        }
        for (path, error) in [
            ("", AppPathError::Invalid),
            ("home/ana", AppPathError::Invalid),
            (&format!("/{}", "a".repeat(4096)), AppPathError::Invalid),
            ("/home/ana/../bob", AppPathError::ParentSegment),
            ("/..", AppPathError::ParentSegment),
        ] {
            assert_eq!(AppPath::normalize(path), Err(error), "{path}");
        }
    }

    #[test]
    fn app_paths_contain_themselves_and_paths_under_them_by_whole_components() {
        let path = |value: &str| AppPath::normalize(value).unwrap();
        let games = path("/home/ana/games");
        assert!(games.contains(&path("/home/ana/games/")));
        assert!(games.contains(&path("/home/ana/games/birdsong")));
        assert!(!games.contains(&path("/home/ana/games-old")));
        assert!(!games.contains(&path("/home/ana")));
        assert!(path("/").contains(&games));
        assert_eq!((path("/").depth(), games.depth()), (0, 3));
    }

    #[test]
    fn app_links_are_relative_paths_that_stay_under_the_app_root() {
        for link in [
            "",
            "rounds/dawn-chorus/2@gus/",
            "rounds/a/2/?view=grid#top",
            "./rounds",
            "a/b:c",
            "?q=1",
            "a?next=../b",
            "%2e%2e%2fsecret",
            &"a".repeat(1024),
        ] {
            assert!(AppLink::try_new(link.to_owned()).is_ok(), "{link}");
        }
        for link in [
            "/rounds",
            "//evil.example/",
            "https://evil.example/",
            "javascript:alert(1)",
            "..",
            "rounds/../../secret",
            "rounds/.%2E/secret",
            "%2e./secret",
            "a\\..\\b",
            "a b",
            "a\tb",
            "café",
            &"a".repeat(1025),
        ] {
            assert!(AppLink::try_new(link.to_owned()).is_err(), "{link}");
        }
    }
}
