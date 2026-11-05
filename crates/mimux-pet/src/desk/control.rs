//! How the settings window steers the running pet, and the sessions dashboard has him open a
//! session in mimux-gui. Each sends its request as one datagram to the pet's socket in the
//! runtime directory; the settings window reads the settings the pet publishes beside it,
//! which the pet rewrites whenever a setting changes, from any window, the tray, or the command
//! line. A stopped pet leaves neither file behind.

use std::{
    fs::{self, File},
    io::{self, Read},
    os::unix::net::UnixDatagram,
    path::{Path, PathBuf},
};

use mimux_client::local_server::pet_state::write_atomically;
use mimux_models::HostSession;
use serde::{Deserialize, Serialize};

use super::{
    bounds::{Bounds, Floor, WalkingArea},
    menu::MenuAction,
    scale::Scale,
    usage::{
        accounts_shown::{AccountVisibility, AccountsShown},
        widget::{attachment::Attachment, scale::WidgetScale, tag::WidgetStyle},
    },
    window::DeskInput,
};
use crate::accounts::AccountName;

const SOCKET_FILE_NAME: &str = "desk.sock";
const SETTINGS_FILE_NAME: &str = "desk-settings.json";
/// Far longer than any request the settings window sends.
const REQUEST_BYTES_MAX: usize = 1024;
const REQUESTS_PER_POLL_MAX: usize = 8;
const SETTINGS_BYTES_MAX: u64 = 16 * 1024;

/// A change the settings window asks of the running pet, or a session the dashboard opens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "request",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum DeskRequest {
    SetPetVisible {
        is_visible: bool,
    },
    SetUsageVisible {
        is_visible: bool,
    },
    SetScale {
        scale: Scale,
    },
    SetUsageStyle {
        style: WidgetStyle,
    },
    SetUsageAttachment {
        attachment: Attachment,
    },
    SetUsageFiveHourShown {
        is_shown: bool,
    },
    SetUsageScale {
        scale: WidgetScale,
    },
    /// One account's choice, so a settings window showing older choices changes only it.
    SetUsageAccountVisibility {
        name: AccountName,
        visibility: AccountVisibility,
    },
    ResetUsagePosition,
    ResetPetPosition,
    FloorBottom,
    ChooseFloor,
    WalkDefaultWidth,
    WalkScreen,
    ChooseWalkRange,
    /// Opens `session` in mimux-gui, as his menu does, for a click the X server stamped
    /// `time_ms`.
    OpenSession {
        #[serde(with = "host_session_key")]
        session: HostSession,
        time_ms: Option<u32>,
    },
}

/// A session as its [`HostSession::key`].
mod host_session_key {
    use mimux_models::HostSession;
    use serde::{Deserialize as _, Deserializer, Serializer, de::Error as _};

    pub fn serialize<S: Serializer>(
        session: &HostSession,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&session.key())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<HostSession, D::Error> {
        let key = String::deserialize(deserializer)?;
        HostSession::from_key(&key)
            .ok_or_else(|| D::Error::custom(format!("{key:?} is not a session")))
    }
}

impl From<DeskRequest> for DeskInput {
    fn from(request: DeskRequest) -> Self {
        match request {
            DeskRequest::OpenSession {
                session,
                time_ms: Some(time_ms),
            } => Self::Chosen {
                action: MenuAction::OpenSession(session),
                time_ms,
            },
            request => Self::Action(request.into()),
        }
    }
}

impl From<DeskRequest> for MenuAction {
    fn from(request: DeskRequest) -> Self {
        match request {
            DeskRequest::SetPetVisible { is_visible } => Self::SetPetVisible(is_visible),
            DeskRequest::SetUsageVisible { is_visible } => Self::SetUsageVisible(is_visible),
            DeskRequest::SetScale { scale } => Self::SetScale(scale),
            DeskRequest::SetUsageStyle { style } => Self::SetUsageStyle(style),
            DeskRequest::SetUsageAttachment { attachment } => Self::SetUsageAttachment(attachment),
            DeskRequest::SetUsageFiveHourShown { is_shown } => {
                Self::SetUsageFiveHourShown(is_shown)
            }
            DeskRequest::SetUsageScale { scale } => Self::SetUsageScale(scale),
            DeskRequest::SetUsageAccountVisibility { name, visibility } => {
                Self::SetUsageAccountVisibility(name, visibility)
            }
            DeskRequest::ResetUsagePosition => Self::ResetUsagePosition,
            DeskRequest::ResetPetPosition => Self::ResetPetPosition,
            DeskRequest::FloorBottom => Self::FloorBottom,
            DeskRequest::ChooseFloor => Self::ChooseFloor,
            DeskRequest::WalkDefaultWidth => Self::WalkDefaultWidth,
            DeskRequest::WalkScreen => Self::WalkScreen,
            DeskRequest::ChooseWalkRange => Self::ChooseWalkRange,
            DeskRequest::OpenSession { session, .. } => Self::OpenSession(session),
        }
    }
}

/// Where Clawd's feet rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FloorChoice {
    ScreenBottom,
    /// A height the user picked on the screen.
    Picked,
}

/// Where Clawd walks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WalkingChoice {
    /// His window's own width, where he starts.
    DefaultWidth,
    WholeScreen,
    /// A range the user picked on the screen.
    Picked,
}

impl From<Bounds> for (FloorChoice, WalkingChoice) {
    fn from(bounds: Bounds) -> Self {
        let floor = match bounds.floor {
            Floor::Bottom => FloorChoice::ScreenBottom,
            Floor::At(_) => FloorChoice::Picked,
        };
        let walking = match bounds.walking {
            WalkingArea::Frame => WalkingChoice::DefaultWidth,
            WalkingArea::Screen => WalkingChoice::WholeScreen,
            WalkingArea::Custom(_) => WalkingChoice::Picked,
        };
        (floor, walking)
    }
}

/// The running pet's settings, as the settings window shows them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeskSettings {
    pub is_pet_visible: bool,
    pub is_usage_visible: bool,
    pub scale: Scale,
    pub usage_style: WidgetStyle,
    pub usage_attachment: Attachment,
    /// A pet started before the widget could show the 5-hour window publishes no such field.
    #[serde(default)]
    pub is_usage_five_hour_shown: bool,
    /// A pet started before the widget had a size of its own publishes no such field.
    #[serde(default)]
    pub usage_scale: WidgetScale,
    #[serde(default)]
    pub usage_accounts: AccountsShown,
    /// The accounts eligible for the widget now, by name.
    #[serde(default)]
    pub usage_accounts_drawn: Vec<AccountName>,
    pub floor: FloorChoice,
    pub walking: WalkingChoice,
}

impl DeskSettings {
    /// The settings once the pet carries out `request`, as far as the request alone tells; a
    /// picker's outcome waits for the pet to publish it.
    #[must_use]
    pub fn after(mut self, request: DeskRequest) -> Self {
        match request {
            DeskRequest::SetPetVisible { is_visible } => self.is_pet_visible = is_visible,
            DeskRequest::SetUsageVisible { is_visible } => self.is_usage_visible = is_visible,
            DeskRequest::SetScale { scale } => self.scale = scale,
            DeskRequest::SetUsageStyle { style } => self.usage_style = style,
            DeskRequest::SetUsageAttachment { attachment } => self.usage_attachment = attachment,
            DeskRequest::SetUsageFiveHourShown { is_shown } => {
                self.is_usage_five_hour_shown = is_shown;
            }
            DeskRequest::SetUsageScale { scale } => self.usage_scale = scale,
            DeskRequest::SetUsageAccountVisibility { name, visibility } => {
                self.usage_accounts = self.usage_accounts.with_visibility(name, visibility);
            }
            DeskRequest::ResetUsagePosition => self.usage_attachment = Attachment::Free,
            DeskRequest::ResetPetPosition => {
                self.is_pet_visible = true;
                self.floor = FloorChoice::ScreenBottom;
                self.walking = WalkingChoice::DefaultWidth;
            }
            DeskRequest::FloorBottom => self.floor = FloorChoice::ScreenBottom,
            DeskRequest::WalkDefaultWidth => self.walking = WalkingChoice::DefaultWidth,
            DeskRequest::WalkScreen => self.walking = WalkingChoice::WholeScreen,
            DeskRequest::ChooseFloor | DeskRequest::ChooseWalkRange => {
                self.is_pet_visible = true;
            }
            DeskRequest::OpenSession { .. } => {}
        }
        self
    }
}

/// What the pet publishes: its settings, and how many requests it has carried out, so a client
/// can tell when its request has landed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Publication {
    #[serde(flatten)]
    settings: DeskSettings,
    requests_handled: u64,
}

/// The pet's end: the socket requests arrive on and the settings it publishes. Only the pet
/// holding the single-instance lock opens it; dropping it removes both files.
pub(super) struct DeskControl {
    socket: Option<UnixDatagram>,
    socket_path: PathBuf,
    settings_path: PathBuf,
    /// Requests read from the socket; the pet carries out each in the poll that reads it, before
    /// it next publishes.
    requests_handled: u64,
    published: Option<Publication>,
}

impl DeskControl {
    /// Binds the request socket, replacing one a stopped pet left. A pet that cannot bind it
    /// still runs; the settings window then reports that it cannot reach him.
    pub(super) fn open(runtime_directory: &Path) -> Self {
        let socket_path = runtime_directory.join(SOCKET_FILE_NAME);
        let socket = bind_socket(&socket_path)
            .inspect_err(|error| {
                eprintln!(
                    "the settings window cannot reach Clawd: could not open {}: {error}",
                    socket_path.display()
                );
            })
            .ok();
        Self {
            socket,
            socket_path,
            settings_path: settings_path(runtime_directory),
            requests_handled: 0,
            published: None,
        }
    }

    /// The requests waiting on the socket, a bounded number per poll. One that does not parse is
    /// logged and dropped.
    pub(super) fn poll(&mut self) -> Vec<DeskInput> {
        let Some(socket) = &self.socket else {
            return Vec::new();
        };
        let mut inputs = Vec::new();
        let mut buffer = [0; REQUEST_BYTES_MAX];
        for _ in 0..REQUESTS_PER_POLL_MAX {
            match socket.recv(&mut buffer) {
                Ok(length) => match serde_json::from_slice::<DeskRequest>(&buffer[..length]) {
                    Ok(request) => {
                        self.requests_handled += 1;
                        inputs.push(request.into());
                    }
                    Err(error) => {
                        eprintln!("ignoring a settings request Clawd cannot read: {error}");
                    }
                },
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => {
                    eprintln!("could not read a settings request: {error}");
                    break;
                }
            }
        }
        inputs
    }

    /// Publishes `settings` and the requests carried out when either changed since the last
    /// publication. A failure is logged once per change.
    pub(super) fn publish(&mut self, settings: DeskSettings) {
        let publication = Publication {
            settings,
            requests_handled: self.requests_handled,
        };
        if self.published.as_ref() == Some(&publication) {
            return;
        }
        let written = serde_json::to_vec(&publication)
            .map_err(io::Error::from)
            .and_then(|bytes| write_atomically(&self.settings_path, &bytes));
        if let Err(error) = written {
            eprintln!(
                "could not publish Clawd's settings to {}: {error}",
                self.settings_path.display()
            );
        }
        self.published = Some(publication);
    }
}

impl Drop for DeskControl {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.settings_path);
        if self.socket.is_some() {
            let _ = fs::remove_file(&self.socket_path);
        }
    }
}

fn bind_socket(path: &Path) -> io::Result<UnixDatagram> {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let socket = UnixDatagram::bind(path)?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

fn settings_path(runtime_directory: &Path) -> PathBuf {
    runtime_directory.join(SETTINGS_FILE_NAME)
}

/// Why a request did not reach the pet.
#[derive(Debug, thiserror::Error)]
pub enum SendRequestError {
    #[error("Clawd is not running")]
    NotRunning,
    #[error("could not reach Clawd")]
    Unreachable(#[source] io::Error),
}

/// Sends `request` to the running pet, without waiting on a pet too busy to take it.
pub fn send_request(
    runtime_directory: &Path,
    request: &DeskRequest,
) -> Result<(), SendRequestError> {
    let bytes =
        serde_json::to_vec(request).map_err(|error| SendRequestError::Unreachable(error.into()))?;
    let socket = UnixDatagram::unbound().map_err(SendRequestError::Unreachable)?;
    socket
        .set_nonblocking(true)
        .map_err(SendRequestError::Unreachable)?;
    match socket.send_to(&bytes, runtime_directory.join(SOCKET_FILE_NAME)) {
        Ok(_) => Ok(()),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Err(SendRequestError::NotRunning)
        }
        Err(error) => Err(SendRequestError::Unreachable(error)),
    }
}

/// The running pet's published settings, or `None` while no pet publishes any.
pub fn read_settings(runtime_directory: &Path) -> anyhow::Result<Option<DeskSettings>> {
    let path = settings_path(runtime_directory);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(
                anyhow::Error::from(error).context(format!("could not read {}", path.display()))
            );
        }
    };
    let mut bytes = Vec::new();
    file.take(SETTINGS_BYTES_MAX + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 <= SETTINGS_BYTES_MAX,
        "{} exceeds {SETTINGS_BYTES_MAX} bytes",
        path.display()
    );
    Ok(Some(serde_json::from_slice(&bytes).map_err(|error| {
        anyhow::Error::from(error).context(format!("could not parse {}", path.display()))
    })?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::AccountVisibility;

    fn settings() -> DeskSettings {
        DeskSettings {
            is_pet_visible: true,
            is_usage_visible: true,
            scale: Scale::One,
            usage_style: WidgetStyle::Block,
            is_usage_five_hour_shown: false,
            usage_scale: WidgetScale::ONE,
            usage_accounts: AccountsShown::default().with_visibility(
                AccountName::parse("main").unwrap(),
                AccountVisibility::OnlyWhenCurrent,
            ),
            usage_accounts_drawn: vec![AccountName::parse("main").unwrap()],
            usage_attachment: Attachment::Free,
            floor: FloorChoice::ScreenBottom,
            walking: WalkingChoice::DefaultWidth,
        }
    }

    #[test]
    fn requests_reach_the_pet_in_order_and_unreadable_ones_are_dropped() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let mut control = DeskControl::open(directory.path());
        let socket_path = directory.path().join(SOCKET_FILE_NAME);

        send_request(
            directory.path(),
            &DeskRequest::SetScale { scale: Scale::Two },
        )?;
        UnixDatagram::unbound()?.send_to(b"{\"request\":\"juggle\"}", &socket_path)?;
        send_request(
            directory.path(),
            &DeskRequest::SetUsageStyle {
                style: WidgetStyle::Card,
            },
        )?;

        assert_eq!(
            control.poll(),
            [
                DeskInput::Action(MenuAction::SetScale(Scale::Two)),
                DeskInput::Action(MenuAction::SetUsageStyle(WidgetStyle::Card))
            ]
        );
        assert_eq!(control.poll(), []);
        control.publish(settings());
        let published: serde_json::Value =
            serde_json::from_slice(&fs::read(settings_path(directory.path()))?)?;
        assert_eq!(
            published["requestsHandled"], 2,
            "a client can tell its request landed"
        );
        assert_eq!(read_settings(directory.path())?, Some(settings()));
        Ok(())
    }

    #[test]
    fn an_opened_session_reaches_the_pet_with_the_time_of_its_click() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let mut control = DeskControl::open(directory.path());
        let remote = HostSession::from_key("gus:orchard-2").unwrap();
        let local = HostSession::from_key("garden").unwrap();

        for (session, time_ms) in [(&remote, Some(4_200)), (&local, None)] {
            send_request(
                directory.path(),
                &DeskRequest::OpenSession {
                    session: session.clone(),
                    time_ms,
                },
            )?;
        }
        UnixDatagram::unbound()?.send_to(
            br#"{"request":"open-session","session":"-oProxyCommand=x:a","timeMs":null}"#,
            directory.path().join(SOCKET_FILE_NAME),
        )?;

        assert_eq!(
            control.poll(),
            [
                DeskInput::Chosen {
                    action: MenuAction::OpenSession(remote),
                    time_ms: 4_200
                },
                DeskInput::Action(MenuAction::OpenSession(local)),
            ]
        );
        Ok(())
    }

    #[test]
    fn a_request_reads_as_its_kind_and_named_fields() -> anyhow::Result<()> {
        assert_eq!(
            serde_json::to_value(DeskRequest::SetUsageAttachment {
                attachment: Attachment::PetFeet
            })?,
            serde_json::json!({"request": "set-usage-attachment", "attachment": "pet-feet"})
        );
        assert_eq!(
            serde_json::from_str::<DeskRequest>(
                r#"{"request":"set-pet-visible","isVisible":false}"#
            )?,
            DeskRequest::SetPetVisible { is_visible: false }
        );
        Ok(())
    }

    #[test]
    fn a_stopped_pet_leaves_nothing_to_send_to_or_read() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let mut control = DeskControl::open(directory.path());
        control.publish(settings());
        assert_eq!(read_settings(directory.path())?, Some(settings()));

        drop(control);

        assert_eq!(read_settings(directory.path())?, None);
        assert!(matches!(
            send_request(directory.path(), &DeskRequest::FloorBottom),
            Err(SendRequestError::NotRunning)
        ));
        Ok(())
    }

    #[test]
    fn a_new_pet_replaces_the_socket_a_crashed_one_left() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let crashed = DeskControl::open(directory.path());
        std::mem::forget(crashed);

        let mut control = DeskControl::open(directory.path());
        send_request(directory.path(), &DeskRequest::WalkScreen)?;

        assert_eq!(control.poll(), [DeskInput::Action(MenuAction::WalkScreen)]);
        Ok(())
    }

    #[test]
    fn a_request_changes_only_what_it_names_until_the_pet_publishes() -> anyhow::Result<()> {
        let alt = AccountName::parse("alt").unwrap();
        let request: DeskRequest = serde_json::from_str(
            r#"{"request":"set-usage-account-visibility","name":"alt","visibility":"hide"}"#,
        )?;
        let after = settings()
            .after(DeskRequest::SetUsageVisible { is_visible: false })
            .after(DeskRequest::WalkScreen)
            .after(request);

        assert_eq!(
            after,
            DeskSettings {
                is_usage_visible: false,
                walking: WalkingChoice::WholeScreen,
                usage_accounts: settings()
                    .usage_accounts
                    .with_visibility(alt, AccountVisibility::Hide),
                ..settings()
            }
        );
        Ok(())
    }
}
