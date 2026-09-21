use bytes::{Buf, Bytes};
pub use mimux_models::terminal::dimensions::{TerminalDimensions, TerminalDimensionsError};
use mimux_models::{RecentFilePath, RecentFiles, SessionName};
use prost::Message as _;
use thiserror::Error;

use crate::pb;

pub const TERMINAL_DATA_BYTES_MAX: usize = 64 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalTarget {
    Named(SessionName),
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalClientFrame {
    Hello {
        target: TerminalTarget,
        dimensions: TerminalDimensions,
    },
    Input(TerminalData),
    Resize(TerminalDimensions),
    HeartbeatAck,
    ResumeProbe(u64),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalRejection {
    SessionNotFound { session_name: SessionName },
    SessionInspectionFailed,
    OpenFailed,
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalServerFrame {
    Hello {
        reconnect_policy: TerminalReconnectPolicy,
        stream_state: TerminalStreamState,
        resume_probe_supported: bool,
    },
    Output(TerminalData),
    RecentFiles(RecentFiles),
    Heartbeat,
    ResumeProbeAck(u64),
    Rejected {
        error: TerminalRejection,
    },
    Ended,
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
    #[error("terminal rejection has no reason")]
    MissingRejectionReason,
    #[error("terminal hello has an unknown reconnect policy")]
    UnknownReconnectPolicy,
    #[error("terminal recent-files frame contains an invalid path")]
    InvalidRecentFilePath,
    #[error("terminal recent-files frame is invalid")]
    InvalidRecentFiles,
    #[error(transparent)]
    Dimensions(#[from] TerminalDimensionsError),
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
        pb::terminal_client_frame::Payload::Hello(hello) => decode_client_hello(hello),
        pb::terminal_client_frame::Payload::Input(input) => Ok(TerminalClientFrame::Input(
            TerminalData::try_new(input.data)?,
        )),
        pb::terminal_client_frame::Payload::Resize(resize) => {
            Ok(TerminalClientFrame::Resize(decode_dimensions(
                resize
                    .dimensions
                    .ok_or(DecodeTerminalFrameError::MissingDimensions)?,
            )?))
        }
        pb::terminal_client_frame::Payload::HeartbeatAck(_) => {
            Ok(TerminalClientFrame::HeartbeatAck)
        }
        pb::terminal_client_frame::Payload::ResumeProbe(probe) => {
            Ok(TerminalClientFrame::ResumeProbe(probe.nonce))
        }
    }
}

#[must_use]
pub fn encode_terminal_server_frame(frame: &TerminalServerFrame) -> Vec<u8> {
    server_frame_to_proto(frame).encode_to_vec()
}

pub fn decode_terminal_server_frame(
    encoded: impl Buf,
) -> Result<TerminalServerFrame, DecodeTerminalFrameError> {
    let frame = pb::TerminalServerFrame::decode(encoded)?;
    let payload = frame
        .payload
        .ok_or(DecodeTerminalFrameError::MissingPayload)?;
    match payload {
        pb::terminal_server_frame::Payload::Hello(hello) => Ok(TerminalServerFrame::Hello {
            reconnect_policy: decode_reconnect_policy(hello.reconnect_policy)?,
            resume_probe_supported: hello.resume_probe_supported,
            stream_state: if hello.fresh_screen {
                TerminalStreamState::Fresh
            } else {
                TerminalStreamState::Continued
            },
        }),
        pb::terminal_server_frame::Payload::Output(output) => Ok(TerminalServerFrame::Output(
            TerminalData::try_new(output.data)?,
        )),
        pb::terminal_server_frame::Payload::RecentFiles(recent_files) => {
            let paths = recent_files
                .paths
                .into_iter()
                .map(|path| {
                    RecentFilePath::try_new(path)
                        .map_err(|_| DecodeTerminalFrameError::InvalidRecentFilePath)
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(TerminalServerFrame::RecentFiles(
                RecentFiles::try_new(paths)
                    .map_err(|_| DecodeTerminalFrameError::InvalidRecentFiles)?,
            ))
        }
        pb::terminal_server_frame::Payload::Heartbeat(_) => Ok(TerminalServerFrame::Heartbeat),
        pb::terminal_server_frame::Payload::ResumeProbeAck(probe) => {
            Ok(TerminalServerFrame::ResumeProbeAck(probe.nonce))
        }
        pb::terminal_server_frame::Payload::Rejected(rejected) => {
            Ok(TerminalServerFrame::Rejected {
                error: decode_rejection(rejected)?,
            })
        }
        pb::terminal_server_frame::Payload::Ended(_) => Ok(TerminalServerFrame::Ended),
    }
}

fn client_frame_to_proto(frame: &TerminalClientFrame) -> pb::TerminalClientFrame {
    use pb::terminal_client_frame::Payload;

    let payload = match frame {
        TerminalClientFrame::Hello { target, dimensions } => {
            Payload::Hello(pb::TerminalClientHello {
                target: Some(match target {
                    TerminalTarget::Named(session_name) => {
                        pb::terminal_client_hello::Target::SessionName(
                            session_name.as_ref().to_owned(),
                        )
                    }
                    TerminalTarget::Picker => {
                        pb::terminal_client_hello::Target::Picker(pb::TerminalPickerTarget {})
                    }
                }),
                dimensions: Some(dimensions_to_proto(*dimensions)),
            })
        }
        TerminalClientFrame::Input(data) => Payload::Input(pb::TerminalInput {
            data: data.0.clone(),
        }),
        TerminalClientFrame::Resize(dimensions) => Payload::Resize(pb::TerminalResize {
            dimensions: Some(dimensions_to_proto(*dimensions)),
        }),
        TerminalClientFrame::HeartbeatAck => Payload::HeartbeatAck(pb::TerminalHeartbeatAck {}),
        TerminalClientFrame::ResumeProbe(nonce) => {
            Payload::ResumeProbe(pb::TerminalResumeProbe { nonce: *nonce })
        }
    };
    pb::TerminalClientFrame {
        payload: Some(payload),
    }
}

fn server_frame_to_proto(frame: &TerminalServerFrame) -> pb::TerminalServerFrame {
    use pb::terminal_server_frame::Payload;

    let payload = match frame {
        TerminalServerFrame::Hello {
            reconnect_policy,
            stream_state,
            resume_probe_supported,
        } => Payload::Hello(pb::TerminalServerHello {
            reconnect_policy: encode_reconnect_policy(*reconnect_policy).into(),
            fresh_screen: *stream_state == TerminalStreamState::Fresh,
            resume_probe_supported: *resume_probe_supported,
        }),
        TerminalServerFrame::Output(data) => Payload::Output(pb::TerminalOutput {
            data: data.0.clone(),
        }),
        TerminalServerFrame::RecentFiles(recent_files) => {
            Payload::RecentFiles(pb::TerminalRecentFiles {
                paths: recent_files.iter().map(ToString::to_string).collect(),
            })
        }
        TerminalServerFrame::Heartbeat => Payload::Heartbeat(pb::TerminalHeartbeat {}),
        TerminalServerFrame::ResumeProbeAck(nonce) => {
            Payload::ResumeProbeAck(pb::TerminalResumeProbe { nonce: *nonce })
        }
        TerminalServerFrame::Rejected { error } => Payload::Rejected(rejection_to_proto(error)),
        TerminalServerFrame::Ended => Payload::Ended(pb::TerminalEnded {}),
    };
    pb::TerminalServerFrame {
        payload: Some(payload),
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

fn dimensions_to_proto(dimensions: TerminalDimensions) -> pb::TerminalDimensions {
    pb::TerminalDimensions {
        columns: u32::from(dimensions.columns()),
        rows: u32::from(dimensions.rows()),
    }
}

fn decode_dimensions(
    dimensions: pb::TerminalDimensions,
) -> Result<TerminalDimensions, TerminalDimensionsError> {
    TerminalDimensions::try_new(dimensions.columns, dimensions.rows)
}

fn decode_client_hello(
    hello: pb::TerminalClientHello,
) -> Result<TerminalClientFrame, DecodeTerminalFrameError> {
    let target = match hello
        .target
        .ok_or(DecodeTerminalFrameError::MissingTarget)?
    {
        pb::terminal_client_hello::Target::SessionName(raw) => {
            let session_name = SessionName::try_new(raw.clone())
                .map_err(|_| DecodeTerminalFrameError::InvalidSessionName)?;
            if session_name.as_ref() != raw {
                return Err(DecodeTerminalFrameError::InvalidSessionName);
            }
            TerminalTarget::Named(session_name)
        }
        pb::terminal_client_hello::Target::Picker(_) => TerminalTarget::Picker,
    };
    let dimensions = decode_dimensions(
        hello
            .dimensions
            .ok_or(DecodeTerminalFrameError::MissingDimensions)?,
    )?;
    Ok(TerminalClientFrame::Hello { target, dimensions })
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
            let session_name = SessionName::try_new(raw.clone())
                .map_err(|_| DecodeTerminalFrameError::InvalidSessionName)?;
            if session_name.as_ref() != raw {
                return Err(DecodeTerminalFrameError::InvalidSessionName);
            }
            Ok(TerminalRejection::SessionNotFound { session_name })
        }
        pb::terminal_rejected::Reason::SessionInspectionFailed(_) => {
            Ok(TerminalRejection::SessionInspectionFailed)
        }
        pb::terminal_rejected::Reason::OpenFailed(_) => Ok(TerminalRejection::OpenFailed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dimensions() -> TerminalDimensions {
        TerminalDimensions::try_new(120, 40).unwrap()
    }

    fn session_name() -> SessionName {
        SessionName::try_new("work").unwrap()
    }

    #[test]
    fn named_hello_round_trips() {
        let frame = TerminalClientFrame::Hello {
            target: TerminalTarget::Named(session_name()),
            dimensions: dimensions(),
        };

        let encoded = encode_terminal_client_frame(&frame);

        assert_eq!(
            decode_terminal_client_frame(encoded.as_slice()).unwrap(),
            frame
        );
    }

    #[test]
    fn picker_hello_round_trips() {
        let frame = TerminalClientFrame::Hello {
            target: TerminalTarget::Picker,
            dimensions: dimensions(),
        };

        assert_eq!(
            decode_terminal_client_frame(encode_terminal_client_frame(&frame).as_slice()).unwrap(),
            frame
        );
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
    }

    #[test]
    fn data_and_control_frames_round_trip() {
        let client_frames = [
            TerminalClientFrame::Input(TerminalData::try_new(b"input".as_slice()).unwrap()),
            TerminalClientFrame::Resize(dimensions()),
            TerminalClientFrame::HeartbeatAck,
            TerminalClientFrame::ResumeProbe(u64::MAX),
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
                resume_probe_supported: true,
            },
            TerminalServerFrame::Output(TerminalData::try_new(b"output".as_slice()).unwrap()),
            TerminalServerFrame::RecentFiles(
                RecentFiles::try_new(vec![
                    RecentFilePath::try_new("/srv/notes.md").unwrap(),
                    RecentFilePath::try_new("/tmp/spec.md").unwrap(),
                ])
                .unwrap(),
            ),
            TerminalServerFrame::Heartbeat,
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
            TerminalServerFrame::Ended,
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
    fn malformed_or_incomplete_frames_are_rejected() {
        assert!(decode_terminal_client_frame([0xff].as_slice()).is_err());
        assert!(decode_terminal_client_frame([].as_slice()).is_err());

        let noncanonical = pb::TerminalClientFrame {
            payload: Some(pb::terminal_client_frame::Payload::Hello(
                pb::TerminalClientHello {
                    target: Some(pb::terminal_client_hello::Target::SessionName(
                        "bad name".to_owned(),
                    )),
                    dimensions: Some(dimensions_to_proto(dimensions())),
                },
            )),
        }
        .encode_to_vec();
        assert!(matches!(
            decode_terminal_client_frame(noncanonical.as_slice()),
            Err(DecodeTerminalFrameError::InvalidSessionName)
        ));

        let unspecified_reconnect_policy = pb::TerminalServerFrame {
            payload: Some(pb::terminal_server_frame::Payload::Hello(
                pb::TerminalServerHello {
                    reconnect_policy: pb::TerminalReconnectPolicy::Unspecified.into(),
                    fresh_screen: false,
                    resume_probe_supported: false,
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
    fn older_server_hello_does_not_enable_resume_probes() {
        // Hello { reconnect_policy: Automatic, fresh_screen: true }, before field 3 existed.
        let frame = decode_terminal_server_frame([10, 4, 8, 1, 16, 1].as_slice()).unwrap();
        assert_eq!(
            frame,
            TerminalServerFrame::Hello {
                reconnect_policy: TerminalReconnectPolicy::Automatic,
                stream_state: TerminalStreamState::Fresh,
                resume_probe_supported: false,
            }
        );
    }

    #[test]
    fn unknown_fields_are_tolerated() {
        let mut encoded = encode_terminal_server_frame(&TerminalServerFrame::Heartbeat);
        encoded.extend([0x78, 0x01]);

        assert_eq!(
            decode_terminal_server_frame(encoded.as_slice()).unwrap(),
            TerminalServerFrame::Heartbeat
        );
    }
}
