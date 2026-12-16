//! Receives settings changes from the GUI picker and publishes Mimo's current choices.

use std::{
    fs, io,
    os::unix::net::UnixDatagram,
    path::{Path, PathBuf},
};

use mimux_client::local_server::{
    pet_control::{MONITOR_WAIT_FILE_NAME, SETTINGS_FILE_NAME, SOCKET_FILE_NAME},
    pet_state::write_atomically,
};
use mimux_wire::pet::{DeskRequest, DeskSettings, FloorChoice, WalkingChoice};
use serde::Serialize;

use super::{
    bounds::{Bounds, Floor, WalkingArea},
    menu::MenuAction,
    window::DeskInput,
};

const REQUEST_BYTES_MAX: usize = 1024;
const REQUESTS_PER_POLL_MAX: usize = 8;

impl From<DeskRequest> for DeskInput {
    fn from(request: DeskRequest) -> Self {
        Self::Action(request.into())
    }
}

impl From<DeskRequest> for MenuAction {
    fn from(request: DeskRequest) -> Self {
        match request {
            DeskRequest::SetPetVisible { is_visible } => Self::SetPetVisible(is_visible),
            DeskRequest::SetUsageVisible { is_visible } => Self::SetUsageVisible(is_visible),
            DeskRequest::SetScale { scale } => Self::SetScale(scale),
            DeskRequest::SetLook { look } => Self::SetLook(look),
            DeskRequest::SetUsageStyle { style } => Self::SetUsageStyle(style),
            DeskRequest::SetUsageAttachment { attachment } => Self::SetUsageAttachment(attachment),
            DeskRequest::SetUsageFiveHourShown { is_shown } => {
                Self::SetUsageFiveHourShown(is_shown)
            }
            DeskRequest::SetUsageScale { scale } => Self::SetUsageScale(scale),
            DeskRequest::ResetUsagePosition => Self::ResetUsagePosition,
            DeskRequest::ResetPetPosition => Self::ResetPetPosition,
            DeskRequest::FloorBottom => Self::FloorBottom,
            DeskRequest::ChooseFloor => Self::ChooseFloor,
            DeskRequest::WalkDefaultWidth => Self::WalkDefaultWidth,
            DeskRequest::WalkScreen => Self::WalkScreen,
            DeskRequest::ChooseWalkRange => Self::ChooseWalkRange,
        }
    }
}

pub(super) fn bounds_choices(bounds: Bounds) -> (FloorChoice, WalkingChoice) {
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

/// Tells the GUI settings picker that Mimo waits for a monitor to wake, until dropped.
pub(super) struct MonitorWaitNotice {
    path: PathBuf,
}

impl MonitorWaitNotice {
    pub(super) fn publish(runtime_directory: &Path) -> io::Result<Self> {
        let path = runtime_directory.join(MONITOR_WAIT_FILE_NAME);
        write_atomically(&path, std::process::id().to_string().as_bytes())?;
        Ok(Self { path })
    }
}

impl Drop for MonitorWaitNotice {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(&self.path)
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!("could not remove {}: {error}", self.path.display());
        }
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
    /// still runs; the GUI settings picker then reports that it cannot reach him.
    pub(super) fn open(runtime_directory: &Path) -> Self {
        let socket_path = runtime_directory.join(SOCKET_FILE_NAME);
        let socket = bind_socket(&socket_path)
            .inspect_err(|error| {
                eprintln!(
                    "the GUI settings picker cannot reach Mimo: could not open {}: {error}",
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
                        eprintln!("ignoring a settings request Mimo cannot read: {error}");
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
                "could not publish Mimo's settings to {}: {error}",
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

#[cfg(test)]
mod tests {
    use mimux_client::local_server::pet_control::{SendRequestError, read_settings, send_request};
    use mimux_wire::pet::{Attachment, PetLook, Scale, WidgetScale, WidgetStyle};

    use super::*;

    fn settings() -> DeskSettings {
        DeskSettings {
            is_pet_visible: true,
            is_usage_visible: true,
            scale: Scale::One,
            look: PetLook::MintSprout,
            usage_style: WidgetStyle::Block,
            is_usage_five_hour_shown: false,
            usage_scale: WidgetScale::ONE,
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
            DeskRequest::SetScale { scale: Scale::Two },
        )?;
        UnixDatagram::unbound()?.send_to(b"{\"request\":\"juggle\"}", &socket_path)?;
        UnixDatagram::unbound()?
            .send_to(br#"{"request":"set-look","look":"unknown"}"#, &socket_path)?;
        send_request(
            directory.path(),
            DeskRequest::SetLook {
                look: PetLook::CoralOwl,
            },
        )?;
        send_request(
            directory.path(),
            DeskRequest::SetUsageStyle {
                style: WidgetStyle::Card,
            },
        )?;

        assert_eq!(
            control.poll(),
            [
                DeskInput::Action(MenuAction::SetScale(Scale::Two)),
                DeskInput::Action(MenuAction::SetLook(PetLook::CoralOwl)),
                DeskInput::Action(MenuAction::SetUsageStyle(WidgetStyle::Card))
            ]
        );
        assert_eq!(control.poll(), []);
        control.publish(settings());
        let published: serde_json::Value =
            serde_json::from_slice(&fs::read(settings_path(directory.path()))?)?;
        assert_eq!(
            published["requestsHandled"], 3,
            "a client can tell its request landed"
        );
        assert_eq!(read_settings(directory.path())?, Some(settings()));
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
            send_request(directory.path(), DeskRequest::FloorBottom),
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
        send_request(directory.path(), DeskRequest::WalkScreen)?;

        assert_eq!(control.poll(), [DeskInput::Action(MenuAction::WalkScreen)]);
        Ok(())
    }
}
