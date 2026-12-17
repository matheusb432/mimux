use bytes::{Buf, Bytes};
pub use mimux_models::terminal::{
    AttachedTerminal, SessionCompanion, TerminalOutputCadence, TerminalView, TerminalVisibility,
    dimensions::{TerminalDimensions, TerminalDimensionsError},
};
use mimux_models::{
    HostSession, RecentFilePath, RecentFiles, RemoteHost, RemoteHostUnavailable, SessionName,
    TerminalMultiplexer, host_path, terminal_activity::TerminalTool,
};
use prost::Message as _;
use thiserror::Error;

use crate::{feed_fingerprint::FeedFingerprint, pb};

pub const TERMINAL_DATA_BYTES_MAX: usize = 64 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalTarget {
    Named(HostSession),
    Picker,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalData(Bytes);

impl TerminalData {
    /// Constructs one bounded, non-empty terminal payload.
    pub fn try_new(data: impl Into<Bytes>) -> Result<Self, TerminalDataError> {
        let data = data.into();
        if data.is_empty() {
            return Err(TerminalDataError::Empty);
        }
        if data.len() > TERMINAL_DATA_BYTES_MAX {
            return Err(TerminalDataError::TooLarge {
                actual_bytes: data.len(),
            });
        }
        Ok(Self(data))
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_ref()
    }

    #[must_use]
    pub fn into_bytes(self) -> Bytes {
        self.0
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Reports whether the payload is empty.
    ///
    /// Valid terminal data is never empty; this method accompanies [`Self::len`] for slice-like
    /// callers and keeps that invariant visible through the conventional API.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum TerminalDataError {
    #[error("terminal data cannot be empty")]
    Empty,
    #[error("terminal data contains {actual_bytes} bytes; the maximum is 65536")]
    TooLarge { actual_bytes: usize },
}

/// Opens a terminal stream as its [`pb::StreamOpen`] request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalHello {
    pub target: TerminalTarget,
    pub dimensions: TerminalDimensions,
    pub visibility: TerminalVisibility,
    pub resize_notifications: bool,
    pub phone: bool,
    /// Absent for output written as soon as it is read.
    pub output_cadence: Option<TerminalOutputCadence>,
    /// The [`recent_files_fingerprint`] of the list the client holds for the session, which the
    /// server leaves out of a new stream when it matches.
    pub held_recent_files: Option<FeedFingerprint>,
}

/// Names a recent files list for [`TerminalHello::held_recent_files`].
#[must_use]
pub fn recent_files_fingerprint(files: &RecentFiles) -> FeedFingerprint {
    FeedFingerprint::from_encoded(&recent_files_to_proto(files, false).encode_to_vec())
}

fn recent_files_to_proto(files: &RecentFiles, prepended: bool) -> pb::TerminalRecentFiles {
    pb::TerminalRecentFiles {
        paths: files
            .iter()
            .map(|path| host_path::to_text(path.as_path()))
            .collect(),
        prepended,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalClientFrame {
    Input(TerminalData),
    AutomaticInput(TerminalData),
    Resize(TerminalDimensions),
    ResumeProbe(u64),
    Visibility(TerminalView),
    /// Shows one of the session's terminals in place of the shown one.
    Show(AttachedTerminal),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalRejection {
    SessionNotFound {
        session_name: SessionName,
    },
    SessionInspectionFailed,
    OpenFailed,
    /// The session's host is not answering, as the serving box last found it.
    HostUnavailable(RemoteHostUnavailable),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalReconnectPolicy {
    Automatic,
    Explicit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalStreamState {
    Fresh,
    Continued,
}

/// A change to the client's recent files for its session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalRecentFilesUpdate {
    Replaced(RecentFiles),
    /// Paths, newest first, to record on top of the client's list.
    Prepended(RecentFiles),
}

impl TerminalRecentFilesUpdate {
    /// Describes `current` relative to `previous`, prepending when recording can produce it.
    #[must_use]
    pub fn between(previous: &RecentFiles, current: &RecentFiles) -> Option<Self> {
        match current.recorded_since(previous) {
            Some(recorded) if recorded.is_empty() => None,
            Some(recorded) => Some(Self::Prepended(recorded)),
            None => Some(Self::Replaced(current.clone())),
        }
    }

    pub fn apply(self, files: &mut RecentFiles) {
        match self {
            Self::Replaced(replacement) => *files = replacement,
            Self::Prepended(recorded) => files.record_newest_first(&recorded),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalServerFrame {
    Hello {
        reconnect_policy: TerminalReconnectPolicy,
        stream_state: TerminalStreamState,
        /// The multiplexer that keeps the session on the server's machine; `None` for a
        /// configured host's session, terminals no multiplexer keeps, and older servers.
        multiplexer: Option<TerminalMultiplexer>,
    },
    Output(TerminalData),
    /// The grid the output following this frame paints.
    Resize(TerminalDimensions),
    RecentFiles(TerminalRecentFilesUpdate),
    ResumeProbeAck(u64),
    Rejected {
        error: TerminalRejection,
    },
    Ended,
    /// The stream shows `AttachedTerminal` from here on.
    Attached(AttachedTerminal),
}

#[derive(Debug, Error)]
pub enum DecodeTerminalFrameError {
    #[error("terminal frame is not valid protobuf")]
    Protobuf(#[from] prost::DecodeError),
    #[error("terminal frame has no payload")]
    MissingPayload,
    #[error("terminal hello has no target")]
    MissingTarget,
    #[error("terminal frame has no dimensions")]
    MissingDimensions,
    #[error("terminal session name is not canonical")]
    InvalidSessionName,
    #[error("terminal hello names an invalid remote host")]
    InvalidHost,
    #[error("terminal rejection has no reason")]
    MissingRejectionReason,
    #[error("terminal rejection names an invalid unavailable host")]
    InvalidUnavailableHost(#[source] crate::DecodeModelError),
    #[error("terminal hello has an unknown reconnect policy")]
    UnknownReconnectPolicy,
    #[error("terminal attached-terminal change names no known terminal")]
    UnknownAttachedTerminal,
    #[error("terminal recent-files frame contains an invalid path")]
    InvalidRecentFilePath,
    #[error("terminal recent-files frame is invalid")]
    InvalidRecentFiles,
    #[error(
        "terminal compressed frame is malformed, nested, out of its stream, or exceeds the frame limit"
    )]
    CompressedFrame,
    #[error(transparent)]
    Dimensions(#[from] TerminalDimensionsError),
    #[error("terminal grid exceeds the rendering limit")]
    GridTooLarge,
    #[error(transparent)]
    Data(#[from] TerminalDataError),
}

#[must_use]
pub fn encode_terminal_client_frame(frame: &TerminalClientFrame) -> Vec<u8> {
    client_frame_to_proto(frame).encode_to_vec()
}

pub fn decode_terminal_client_frame(
    encoded: impl Buf,
) -> Result<TerminalClientFrame, DecodeTerminalFrameError> {
    let frame = pb::TerminalClientFrame::decode(encoded)?;
    let payload = frame
        .payload
        .ok_or(DecodeTerminalFrameError::MissingPayload)?;
    match payload {
        pb::terminal_client_frame::Payload::Input(input) => {
            let data = TerminalData::try_new(input.data)?;
            Ok(if input.automatic {
                TerminalClientFrame::AutomaticInput(data)
            } else {
                TerminalClientFrame::Input(data)
            })
        }
        pb::terminal_client_frame::Payload::Resize(resize) => {
            Ok(TerminalClientFrame::Resize(decode_dimensions(
                resize
                    .dimensions
                    .ok_or(DecodeTerminalFrameError::MissingDimensions)?,
            )?))
        }
        pb::terminal_client_frame::Payload::ResumeProbe(probe) => {
            Ok(TerminalClientFrame::ResumeProbe(probe.nonce))
        }
        pb::terminal_client_frame::Payload::Visibility(change) => {
            Ok(TerminalClientFrame::Visibility(decode_view(change)))
        }
        pb::terminal_client_frame::Payload::Show(show) => Ok(TerminalClientFrame::Show(
            decode_attached_terminal(show.attached)?,
        )),
    }
}

#[must_use]
pub fn encode_terminal_server_frame(frame: &TerminalServerFrame) -> Vec<u8> {
    server_frame_to_proto(frame).encode_to_vec()
}

/// Decodes a frame sent without stream compression.
///
/// Stream clients decode through [`super::TerminalServerFrameDecoder`], which also accepts the
/// compressed frames this function rejects.
pub fn decode_terminal_server_frame(
    encoded: impl Buf,
) -> Result<TerminalServerFrame, DecodeTerminalFrameError> {
    decode_server_frame_proto(pb::TerminalServerFrame::decode(encoded)?)
}

pub(super) fn decode_server_frame_proto(
    frame: pb::TerminalServerFrame,
) -> Result<TerminalServerFrame, DecodeTerminalFrameError> {
    let payload = frame
        .payload
        .ok_or(DecodeTerminalFrameError::MissingPayload)?;
    match payload {
        pb::terminal_server_frame::Payload::Hello(hello) => Ok(TerminalServerFrame::Hello {
            reconnect_policy: decode_reconnect_policy(hello.reconnect_policy)?,
            stream_state: if hello.fresh_screen {
                TerminalStreamState::Fresh
            } else {
                TerminalStreamState::Continued
            },
            multiplexer: decode_multiplexer(hello.multiplexer),
        }),
        pb::terminal_server_frame::Payload::Resize(size) => {
            Ok(TerminalServerFrame::Resize(decode_dimensions(size)?))
        }
        pb::terminal_server_frame::Payload::Output(output) => Ok(TerminalServerFrame::Output(
            TerminalData::try_new(output.data)?,
        )),
        pb::terminal_server_frame::Payload::RecentFiles(recent_files) => {
            let paths = recent_files
                .paths
                .into_iter()
                .map(|path| {
                    RecentFilePath::try_new(path.into())
                        .map_err(|_| DecodeTerminalFrameError::InvalidRecentFilePath)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let files = RecentFiles::try_new(paths)
                .map_err(|_| DecodeTerminalFrameError::InvalidRecentFiles)?;
            Ok(TerminalServerFrame::RecentFiles(
                if recent_files.prepended {
                    TerminalRecentFilesUpdate::Prepended(files)
                } else {
                    TerminalRecentFilesUpdate::Replaced(files)
                },
            ))
        }
        pb::terminal_server_frame::Payload::ResumeProbeAck(probe) => {
            Ok(TerminalServerFrame::ResumeProbeAck(probe.nonce))
        }
        pb::terminal_server_frame::Payload::Deflated(_) => {
            Err(DecodeTerminalFrameError::CompressedFrame)
        }
        pb::terminal_server_frame::Payload::Rejected(rejected) => {
            Ok(TerminalServerFrame::Rejected {
                error: decode_rejection(rejected)?,
            })
        }
        pb::terminal_server_frame::Payload::Ended(_) => Ok(TerminalServerFrame::Ended),
        pb::terminal_server_frame::Payload::Attached(change) => Ok(TerminalServerFrame::Attached(
            decode_attached_terminal(change.attached)?,
        )),
    }
}

fn client_frame_to_proto(frame: &TerminalClientFrame) -> pb::TerminalClientFrame {
    use pb::terminal_client_frame::Payload;

    let payload = match frame {
        TerminalClientFrame::Input(data) | TerminalClientFrame::AutomaticInput(data) => {
            Payload::Input(pb::TerminalInput {
                automatic: matches!(frame, TerminalClientFrame::AutomaticInput(_)),
                data: data.0.clone(),
            })
        }
        TerminalClientFrame::Resize(dimensions) => Payload::Resize(pb::TerminalResize {
            dimensions: Some(dimensions_to_proto(*dimensions)),
        }),
        TerminalClientFrame::ResumeProbe(nonce) => {
            Payload::ResumeProbe(pb::TerminalResumeProbe { nonce: *nonce })
        }
        TerminalClientFrame::Visibility(view) => {
            Payload::Visibility(pb::TerminalVisibilityChange {
                visibility: encode_visibility(view.visibility()).into(),
                output_withheld: *view == TerminalView::Withheld,
            })
        }
        TerminalClientFrame::Show(attached) => Payload::Show(pb::TerminalShowAttached {
            attached: encode_attached_terminal(*attached).into(),
        }),
    };
    pb::TerminalClientFrame {
        payload: Some(payload),
    }
}

pub(super) fn server_frame_to_proto(frame: &TerminalServerFrame) -> pb::TerminalServerFrame {
    use pb::terminal_server_frame::Payload;

    let payload = match frame {
        TerminalServerFrame::Hello {
            reconnect_policy,
            stream_state,
            multiplexer,
        } => Payload::Hello(pb::TerminalServerHello {
            reconnect_policy: encode_reconnect_policy(*reconnect_policy).into(),
            fresh_screen: *stream_state == TerminalStreamState::Fresh,
            multiplexer: multiplexer
                .map_or(pb::TerminalMultiplexer::Unspecified, Into::into)
                .into(),
        }),
        TerminalServerFrame::Resize(size) => Payload::Resize(dimensions_to_proto(*size)),
        TerminalServerFrame::Output(data) => Payload::Output(pb::TerminalOutput {
            data: data.0.clone(),
        }),
        TerminalServerFrame::RecentFiles(update) => {
            let (files, prepended) = match update {
                TerminalRecentFilesUpdate::Replaced(files) => (files, false),
                TerminalRecentFilesUpdate::Prepended(files) => (files, true),
            };
            Payload::RecentFiles(recent_files_to_proto(files, prepended))
        }
        TerminalServerFrame::ResumeProbeAck(nonce) => {
            Payload::ResumeProbeAck(pb::TerminalResumeProbe { nonce: *nonce })
        }
        TerminalServerFrame::Rejected { error } => Payload::Rejected(rejection_to_proto(error)),
        TerminalServerFrame::Ended => Payload::Ended(pb::TerminalEnded {}),
        TerminalServerFrame::Attached(attached) => Payload::Attached(pb::TerminalAttachedChange {
            attached: encode_attached_terminal(*attached).into(),
        }),
    };
    pb::TerminalServerFrame {
        payload: Some(payload),
    }
}

fn encode_attached_terminal(attached: AttachedTerminal) -> pb::TerminalAttached {
    match attached {
        AttachedTerminal::Session => pb::TerminalAttached::Session,
        AttachedTerminal::Companion(SessionCompanion::Scratch) => pb::TerminalAttached::Scratch,
        AttachedTerminal::Companion(SessionCompanion::Tool(TerminalTool::Pwf)) => {
            pb::TerminalAttached::Pwf
        }
        AttachedTerminal::Companion(SessionCompanion::Tool(TerminalTool::Gtl)) => {
            pb::TerminalAttached::Gtl
        }
    }
}

fn decode_attached_terminal(attached: i32) -> Result<AttachedTerminal, DecodeTerminalFrameError> {
    match pb::TerminalAttached::try_from(attached) {
        Ok(pb::TerminalAttached::Session) => Ok(AttachedTerminal::Session),
        Ok(pb::TerminalAttached::Scratch) => Ok(AttachedTerminal::SCRATCH),
        Ok(pb::TerminalAttached::Pwf) => Ok(AttachedTerminal::Companion(SessionCompanion::Tool(
            TerminalTool::Pwf,
        ))),
        Ok(pb::TerminalAttached::Gtl) => Ok(AttachedTerminal::Companion(SessionCompanion::Tool(
            TerminalTool::Gtl,
        ))),
        Ok(pb::TerminalAttached::Unspecified) | Err(_) => {
            Err(DecodeTerminalFrameError::UnknownAttachedTerminal)
        }
    }
}

impl From<TerminalMultiplexer> for pb::TerminalMultiplexer {
    fn from(multiplexer: TerminalMultiplexer) -> Self {
        match multiplexer {
            TerminalMultiplexer::Tmux => Self::Tmux,
            TerminalMultiplexer::HerdrCore => Self::HerdrCore,
        }
    }
}

/// A multiplexer this client does not know, as a newer server may name, counts as none.
fn decode_multiplexer(value: i32) -> Option<TerminalMultiplexer> {
    match pb::TerminalMultiplexer::try_from(value).ok()? {
        pb::TerminalMultiplexer::Tmux => Some(TerminalMultiplexer::Tmux),
        pb::TerminalMultiplexer::HerdrCore => Some(TerminalMultiplexer::HerdrCore),
        pb::TerminalMultiplexer::Unspecified => None,
    }
}

fn encode_reconnect_policy(policy: TerminalReconnectPolicy) -> pb::TerminalReconnectPolicy {
    match policy {
        TerminalReconnectPolicy::Automatic => pb::TerminalReconnectPolicy::Automatic,
        TerminalReconnectPolicy::Explicit => pb::TerminalReconnectPolicy::Explicit,
    }
}

fn decode_reconnect_policy(
    value: i32,
) -> Result<TerminalReconnectPolicy, DecodeTerminalFrameError> {
    match pb::TerminalReconnectPolicy::try_from(value)
        .map_err(|_| DecodeTerminalFrameError::UnknownReconnectPolicy)?
    {
        pb::TerminalReconnectPolicy::Unspecified => {
            Err(DecodeTerminalFrameError::UnknownReconnectPolicy)
        }
        pb::TerminalReconnectPolicy::Automatic => Ok(TerminalReconnectPolicy::Automatic),
        pb::TerminalReconnectPolicy::Explicit => Ok(TerminalReconnectPolicy::Explicit),
    }
}

fn encode_visibility(visibility: TerminalVisibility) -> pb::TerminalVisibility {
    match visibility {
        TerminalVisibility::Shown => pb::TerminalVisibility::Shown,
        TerminalVisibility::Hidden => pb::TerminalVisibility::Hidden,
    }
}

fn decode_visibility(value: i32) -> TerminalVisibility {
    if value == i32::from(pb::TerminalVisibility::Hidden) {
        TerminalVisibility::Hidden
    } else {
        TerminalVisibility::Shown
    }
}

fn decode_view(change: pb::TerminalVisibilityChange) -> TerminalView {
    match decode_visibility(change.visibility) {
        TerminalVisibility::Shown => TerminalView::Shown,
        TerminalVisibility::Hidden if change.output_withheld => TerminalView::Withheld,
        TerminalVisibility::Hidden => TerminalView::Hidden,
    }
}

fn dimensions_to_proto(dimensions: TerminalDimensions) -> pb::TerminalDimensions {
    pb::TerminalDimensions {
        columns: u32::from(dimensions.columns()),
        rows: u32::from(dimensions.rows()),
    }
}

fn decode_dimensions(
    dimensions: pb::TerminalDimensions,
) -> Result<TerminalDimensions, DecodeTerminalFrameError> {
    let size = TerminalDimensions::try_new(dimensions.columns, dimensions.rows)?;
    if !size.fits_renderer() {
        return Err(DecodeTerminalFrameError::GridTooLarge);
    }
    Ok(size)
}

#[must_use]
pub fn encode_terminal_hello(hello: &TerminalHello) -> pb::TerminalClientHello {
    let host = match &hello.target {
        TerminalTarget::Named(session) => session.host().map(ToString::to_string),
        TerminalTarget::Picker => None,
    };
    pb::TerminalClientHello {
        phone: hello.phone,
        resize_notifications: hello.resize_notifications,
        held_recent_files_fingerprint: hello.held_recent_files.map(FeedFingerprint::to_wire),
        host,
        target: Some(match &hello.target {
            TerminalTarget::Named(session) => {
                pb::terminal_client_hello::Target::SessionName(session.name().as_ref().to_owned())
            }
            TerminalTarget::Picker => {
                pb::terminal_client_hello::Target::Picker(pb::TerminalPickerTarget {})
            }
        }),
        dimensions: Some(dimensions_to_proto(hello.dimensions)),
        visibility: encode_visibility(hello.visibility).into(),
        output_cadence_ms: hello.output_cadence.map(TerminalOutputCadence::interval_ms),
    }
}

pub fn decode_terminal_hello(
    hello: pb::TerminalClientHello,
) -> Result<TerminalHello, DecodeTerminalFrameError> {
    let target = match hello
        .target
        .ok_or(DecodeTerminalFrameError::MissingTarget)?
    {
        pb::terminal_client_hello::Target::SessionName(raw) => {
            let session_name = SessionName::try_new(raw)
                .map_err(|_| DecodeTerminalFrameError::InvalidSessionName)?;
            TerminalTarget::Named(match hello.host {
                Some(host) => HostSession::remote(
                    RemoteHost::try_new(host).map_err(|_| DecodeTerminalFrameError::InvalidHost)?,
                    session_name,
                ),
                None => HostSession::local(session_name),
            })
        }
        pb::terminal_client_hello::Target::Picker(_) => TerminalTarget::Picker,
    };
    let dimensions = decode_dimensions(
        hello
            .dimensions
            .ok_or(DecodeTerminalFrameError::MissingDimensions)?,
    )?;
    Ok(TerminalHello {
        target,
        dimensions,
        visibility: decode_visibility(hello.visibility),
        phone: hello.phone,
        resize_notifications: hello.resize_notifications,
        output_cadence: hello
            .output_cadence_ms
            .map(TerminalOutputCadence::from_interval_ms_clamped),
        held_recent_files: hello
            .held_recent_files_fingerprint
            .map(FeedFingerprint::from_wire),
    })
}

fn rejection_to_proto(rejection: &TerminalRejection) -> pb::TerminalRejected {
    use pb::terminal_rejected::Reason;

    let reason = match rejection {
        TerminalRejection::SessionNotFound { session_name } => {
            Reason::SessionNotFound(pb::TerminalSessionNotFound {
                session_name: session_name.as_ref().to_owned(),
            })
        }
        TerminalRejection::SessionInspectionFailed => {
            Reason::SessionInspectionFailed(pb::TerminalSessionInspectionFailed {})
        }
        TerminalRejection::OpenFailed => Reason::OpenFailed(pb::TerminalOpenFailed {}),
        TerminalRejection::HostUnavailable(unavailable) => {
            Reason::HostUnavailable(unavailable.clone().into())
        }
    };
    pb::TerminalRejected {
        reason: Some(reason),
    }
}

fn decode_rejection(
    rejected: pb::TerminalRejected,
) -> Result<TerminalRejection, DecodeTerminalFrameError> {
    match rejected
        .reason
        .ok_or(DecodeTerminalFrameError::MissingRejectionReason)?
    {
        pb::terminal_rejected::Reason::SessionNotFound(not_found) => {
            let raw = not_found.session_name;
            let session_name = SessionName::try_new(raw)
                .map_err(|_| DecodeTerminalFrameError::InvalidSessionName)?;
            Ok(TerminalRejection::SessionNotFound { session_name })
        }
        pb::terminal_rejected::Reason::SessionInspectionFailed(_) => {
            Ok(TerminalRejection::SessionInspectionFailed)
        }
        pb::terminal_rejected::Reason::OpenFailed(_) => Ok(TerminalRejection::OpenFailed),
        pb::terminal_rejected::Reason::HostUnavailable(unavailable) => {
            RemoteHostUnavailable::try_from(unavailable)
                .map(TerminalRejection::HostUnavailable)
                .map_err(DecodeTerminalFrameError::InvalidUnavailableHost)
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{RemoteHostConnection, RemoteHostTime};

    use super::*;

    fn dimensions() -> TerminalDimensions {
        TerminalDimensions::try_new(120, 40).unwrap()
    }

    fn session_name() -> SessionName {
        SessionName::try_new("work".to_owned()).unwrap()
    }

    #[test]
    fn hellos_round_trip() {
        for (target, visibility) in [
            (
                TerminalTarget::Named(HostSession::local(session_name())),
                TerminalVisibility::Hidden,
            ),
            (
                TerminalTarget::Named(HostSession::remote(
                    RemoteHost::try_new("notebook".to_owned()).unwrap(),
                    session_name(),
                )),
                TerminalVisibility::Shown,
            ),
            (TerminalTarget::Picker, TerminalVisibility::Shown),
        ] {
            let hello = TerminalHello {
                target,
                dimensions: dimensions(),
                visibility,
                output_cadence: (visibility == TerminalVisibility::Shown)
                    .then(|| TerminalOutputCadence::try_from_interval_ms(250).unwrap()),
                phone: visibility == TerminalVisibility::Hidden,
                resize_notifications: visibility == TerminalVisibility::Shown,
                held_recent_files: (visibility == TerminalVisibility::Hidden)
                    .then(|| FeedFingerprint::from_wire(9)),
            };

            assert_eq!(
                decode_terminal_hello(encode_terminal_hello(&hello)).unwrap(),
                hello
            );
        }
    }

    #[test]
    fn terminal_data_is_non_empty_and_bounded() {
        assert_eq!(
            TerminalData::try_new(Vec::new()),
            Err(TerminalDataError::Empty)
        );
        assert!(TerminalData::try_new(vec![0; TERMINAL_DATA_BYTES_MAX]).is_ok());
        assert_eq!(
            TerminalData::try_new(vec![0; TERMINAL_DATA_BYTES_MAX + 1]),
            Err(TerminalDataError::TooLarge {
                actual_bytes: TERMINAL_DATA_BYTES_MAX + 1,
            })
        );
    }

    #[test]
    fn terminal_dimensions_are_non_zero_and_bounded() {
        assert_eq!(TerminalDimensions::default().columns(), 80);
        assert_eq!(TerminalDimensions::default().rows(), 24);
        assert!(TerminalDimensions::try_new(0, 24).is_err());
        assert!(TerminalDimensions::try_new(80, 0).is_err());
        assert!(TerminalDimensions::try_new(u32::from(u16::MAX) + 1, 24).is_err());
        let huge = TerminalDimensions::try_new(65_535, 65_535).unwrap();
        let client = encode_terminal_client_frame(&TerminalClientFrame::Resize(huge));
        let server = encode_terminal_server_frame(&TerminalServerFrame::Resize(huge));
        assert!(matches!(
            decode_terminal_client_frame(client.as_slice()),
            Err(DecodeTerminalFrameError::GridTooLarge)
        ));
        assert!(matches!(
            decode_terminal_server_frame(server.as_slice()),
            Err(DecodeTerminalFrameError::GridTooLarge)
        ));
    }

    #[test]
    fn data_and_control_frames_round_trip() {
        let client_frames = [
            TerminalClientFrame::Input(TerminalData::try_new(b"input".as_slice()).unwrap()),
            TerminalClientFrame::AutomaticInput(
                TerminalData::try_new(b"reply".as_slice()).unwrap(),
            ),
            TerminalClientFrame::Resize(dimensions()),
            TerminalClientFrame::ResumeProbe(u64::MAX),
            TerminalClientFrame::Visibility(TerminalView::Hidden),
            TerminalClientFrame::Visibility(TerminalView::Withheld),
            TerminalClientFrame::Visibility(TerminalView::Shown),
            TerminalClientFrame::Show(AttachedTerminal::Session),
            TerminalClientFrame::Show(AttachedTerminal::Companion(SessionCompanion::Tool(
                TerminalTool::Pwf,
            ))),
        ];
        for frame in client_frames {
            assert_eq!(
                decode_terminal_client_frame(encode_terminal_client_frame(&frame).as_slice())
                    .unwrap(),
                frame
            );
        }

        let server_frames = [
            TerminalServerFrame::Hello {
                reconnect_policy: TerminalReconnectPolicy::Automatic,
                stream_state: TerminalStreamState::Fresh,
                multiplexer: None,
            },
            TerminalServerFrame::Hello {
                reconnect_policy: TerminalReconnectPolicy::Explicit,
                stream_state: TerminalStreamState::Continued,
                multiplexer: Some(TerminalMultiplexer::Tmux),
            },
            TerminalServerFrame::Hello {
                reconnect_policy: TerminalReconnectPolicy::Automatic,
                stream_state: TerminalStreamState::Fresh,
                multiplexer: Some(TerminalMultiplexer::HerdrCore),
            },
            TerminalServerFrame::Resize(dimensions()),
            TerminalServerFrame::Output(TerminalData::try_new(b"output".as_slice()).unwrap()),
            TerminalServerFrame::RecentFiles(TerminalRecentFilesUpdate::Replaced(
                RecentFiles::try_new(vec![
                    RecentFilePath::try_new("/srv/notes.md".into()).unwrap(),
                    RecentFilePath::try_new("/tmp/spec.md".into()).unwrap(),
                ])
                .unwrap(),
            )),
            TerminalServerFrame::RecentFiles(TerminalRecentFilesUpdate::Prepended(
                RecentFiles::try_new(vec![RecentFilePath::try_new("/srv/new.md".into()).unwrap()])
                    .unwrap(),
            )),
            TerminalServerFrame::ResumeProbeAck(u64::MAX),
            TerminalServerFrame::Rejected {
                error: TerminalRejection::SessionNotFound {
                    session_name: session_name(),
                },
            },
            TerminalServerFrame::Rejected {
                error: TerminalRejection::SessionInspectionFailed,
            },
            TerminalServerFrame::Rejected {
                error: TerminalRejection::OpenFailed,
            },
            TerminalServerFrame::Rejected {
                error: TerminalRejection::HostUnavailable(RemoteHostUnavailable::new(
                    RemoteHost::try_new("notebook".to_owned()).unwrap(),
                    "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
                    mimux_models::RemoteHostUnavailableCause::AsleepOrOff,
                    RemoteHostConnection::try_new(
                        Some(RemoteHostTime::from_unix_millis(1_000)),
                        Some(RemoteHostTime::from_unix_millis(2_000)),
                        None,
                    )
                    .unwrap(),
                )),
            },
            TerminalServerFrame::Ended,
            TerminalServerFrame::Attached(AttachedTerminal::SCRATCH),
            TerminalServerFrame::Attached(AttachedTerminal::Companion(SessionCompanion::Tool(
                TerminalTool::Gtl,
            ))),
            TerminalServerFrame::Attached(AttachedTerminal::Session),
        ];
        for frame in server_frames {
            assert_eq!(
                decode_terminal_server_frame(encode_terminal_server_frame(&frame).as_slice())
                    .unwrap(),
                frame
            );
        }
    }

    #[test]
    fn withheld_output_only_qualifies_a_hidden_terminal() {
        let decode = |visibility: pb::TerminalVisibility, output_withheld| {
            let frame = pb::TerminalClientFrame {
                payload: Some(pb::terminal_client_frame::Payload::Visibility(
                    pb::TerminalVisibilityChange {
                        visibility: visibility.into(),
                        output_withheld,
                    },
                )),
            };
            decode_terminal_client_frame(frame.encode_to_vec().as_slice()).unwrap()
        };

        assert_eq!(
            decode(pb::TerminalVisibility::Shown, true),
            TerminalClientFrame::Visibility(TerminalView::Shown)
        );
        assert_eq!(
            decode(pb::TerminalVisibility::Hidden, false),
            TerminalClientFrame::Visibility(TerminalView::Hidden)
        );
    }

    #[test]
    fn malformed_or_incomplete_frames_are_rejected() {
        assert!(decode_terminal_client_frame([0xff].as_slice()).is_err());
        assert!(decode_terminal_client_frame([].as_slice()).is_err());

        let noncanonical = pb::TerminalClientHello {
            target: Some(pb::terminal_client_hello::Target::SessionName(
                "bad name".to_owned(),
            )),
            dimensions: Some(dimensions_to_proto(dimensions())),
            ..Default::default()
        };
        assert!(matches!(
            decode_terminal_hello(noncanonical),
            Err(DecodeTerminalFrameError::InvalidSessionName)
        ));
        let option_like_host = pb::TerminalClientHello {
            target: Some(pb::terminal_client_hello::Target::SessionName(
                "work".to_owned(),
            )),
            host: Some("-oProxyCommand=x".to_owned()),
            dimensions: Some(dimensions_to_proto(dimensions())),
            ..Default::default()
        };
        assert!(matches!(
            decode_terminal_hello(option_like_host),
            Err(DecodeTerminalFrameError::InvalidHost)
        ));
        let rejected = |unavailable: pb::TerminalHostUnavailable| {
            pb::TerminalServerFrame {
                payload: Some(pb::terminal_server_frame::Payload::Rejected(
                    pb::TerminalRejected {
                        reason: Some(pb::terminal_rejected::Reason::HostUnavailable(unavailable)),
                    },
                )),
            }
            .encode_to_vec()
        };
        assert!(matches!(
            decode_terminal_server_frame(
                rejected(pb::TerminalHostUnavailable {
                    host: "-oProxyCommand=x".to_owned(),
                    ..Default::default()
                })
                .as_slice()
            ),
            Err(DecodeTerminalFrameError::InvalidUnavailableHost(
                crate::DecodeModelError::InvalidField("host_unavailable.host")
            ))
        ));
        assert!(matches!(
            decode_terminal_server_frame(
                rejected(pb::TerminalHostUnavailable {
                    unavailability: None,
                    host: "notebook".to_owned(),
                    reason: String::new(),
                    connection: Some(pb::RemoteHostConnection {
                        unavailable_since_unix_millis: None,
                        last_seen_unix_millis: Some(2),
                        disconnected_since_unix_millis: Some(1),
                        last_sleep: None,
                    }),
                })
                .as_slice()
            ),
            Err(DecodeTerminalFrameError::InvalidUnavailableHost(
                crate::DecodeModelError::InvalidField("remote_hosts.connection")
            ))
        ));

        let unspecified_reconnect_policy = pb::TerminalServerFrame {
            payload: Some(pb::terminal_server_frame::Payload::Hello(
                pb::TerminalServerHello {
                    reconnect_policy: pb::TerminalReconnectPolicy::Unspecified.into(),
                    fresh_screen: false,
                    multiplexer: pb::TerminalMultiplexer::Unspecified.into(),
                },
            )),
        }
        .encode_to_vec();
        assert!(matches!(
            decode_terminal_server_frame(unspecified_reconnect_policy.as_slice()),
            Err(DecodeTerminalFrameError::UnknownReconnectPolicy)
        ));
    }

    #[test]
    fn a_multiplexer_this_client_does_not_know_reads_as_none() {
        let hello = pb::TerminalServerFrame {
            payload: Some(pb::terminal_server_frame::Payload::Hello(
                pb::TerminalServerHello {
                    reconnect_policy: pb::TerminalReconnectPolicy::Automatic.into(),
                    fresh_screen: true,
                    multiplexer: 99,
                },
            )),
        }
        .encode_to_vec();
        assert_eq!(
            decode_terminal_server_frame(hello.as_slice()).unwrap(),
            TerminalServerFrame::Hello {
                reconnect_policy: TerminalReconnectPolicy::Automatic,
                stream_state: TerminalStreamState::Fresh,
                multiplexer: None,
            }
        );
    }

    #[test]
    fn unknown_fields_are_tolerated() {
        let mut encoded = encode_terminal_server_frame(&TerminalServerFrame::Ended);
        encoded.extend([0x78, 0x01]);

        assert_eq!(
            decode_terminal_server_frame(encoded.as_slice()).unwrap(),
            TerminalServerFrame::Ended
        );
    }

    #[test]
    fn recent_file_updates_prepend_only_what_recording_can_reproduce() {
        let path = |name: &str| RecentFilePath::try_new(format!("/srv/{name}").into()).unwrap();
        let files =
            |names: &[&str]| RecentFiles::try_new(names.iter().map(|name| path(name)).collect());
        let previous = files(&["b", "a"]).unwrap();

        assert_eq!(
            TerminalRecentFilesUpdate::between(&previous, &previous),
            None
        );
        let gained = files(&["c", "b", "a"]).unwrap();
        let update = TerminalRecentFilesUpdate::between(&previous, &gained).unwrap();
        assert_eq!(
            update,
            TerminalRecentFilesUpdate::Prepended(files(&["c"]).unwrap())
        );
        let mut applied = previous.clone();
        update.apply(&mut applied);
        assert_eq!(applied, gained);

        let pruned = files(&["a"]).unwrap();
        assert_eq!(
            TerminalRecentFilesUpdate::between(&previous, &pruned),
            Some(TerminalRecentFilesUpdate::Replaced(pruned))
        );
    }

    #[test]
    fn old_hellos_show_the_terminal_with_output_as_read() {
        let mut hello = encode_terminal_hello(&TerminalHello {
            phone: false,
            resize_notifications: false,
            held_recent_files: None,
            target: TerminalTarget::Picker,
            dimensions: dimensions(),
            visibility: TerminalVisibility::Hidden,
            output_cadence: Some(TerminalOutputCadence::try_from_interval_ms(250).unwrap()),
        });
        hello.output_cadence_ms = None;
        for offered in [0, 99] {
            hello.visibility = offered;
            let decoded = decode_terminal_hello(hello.clone()).unwrap();
            assert_eq!(decoded.visibility, TerminalVisibility::Shown);
            assert_eq!(decoded.output_cadence, None);
        }
    }

    #[test]
    fn hellos_outside_the_supported_cadences_get_the_nearest_one() {
        let mut hello = encode_terminal_hello(&TerminalHello {
            phone: false,
            resize_notifications: false,
            held_recent_files: None,
            target: TerminalTarget::Picker,
            dimensions: dimensions(),
            visibility: TerminalVisibility::Shown,
            output_cadence: None,
        });
        for (asked_ms, interval_ms) in [
            (0, TerminalOutputCadence::INTERVAL_MS_MIN),
            (
                TerminalOutputCadence::INTERVAL_MS_MAX + 1,
                TerminalOutputCadence::INTERVAL_MS_MAX,
            ),
        ] {
            hello.output_cadence_ms = Some(asked_ms);
            let decoded = decode_terminal_hello(hello.clone()).unwrap();
            assert_eq!(
                decoded
                    .output_cadence
                    .map(TerminalOutputCadence::interval_ms),
                Some(interval_ms)
            );
        }
    }
}
