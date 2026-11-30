//! herdr-core's framed mode, which `hello {"framed": true}` switches a connection to: each frame
//! is `[channel u32 LE][kind u8][payload length u32 LE][payload]`, as herdr-core's
//! `schema/README.md` describes.

use anyhow::Context as _;

/// Bytes of a frame's header.
pub(super) const FRAME_HEADER_BYTES: usize = 9;
/// herdr-core's own bound on a frame's payload.
pub(super) const FRAME_PAYLOAD_BYTES_MAX: usize = 16 << 20;

/// A channel of one framed connection: channel 0 carries JSON-RPC, and each attachment and event
/// subscription gets a channel of its own.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct FrameChannel(u32);

impl FrameChannel {
    pub(super) const CONTROL: Self = Self(0);

    /// The channel a `terminal.attach` or `events.subscribe` reply names; none when it names none.
    pub(super) fn from_reply(result: &serde_json::Value) -> Option<Self> {
        let channel = u32::try_from(result["channel"].as_u64()?).ok()?;
        (channel != 0).then_some(Self(channel))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FrameKind {
    /// On the control channel, one JSON-RPC message; on a stream, its bytes.
    Data,
    /// The bytes the viewer consumed, as a u32 LE, which lets the core send that many more.
    Credit,
    /// The stream is over: from the core, a JSON reason, or nothing when it answers a viewer's.
    Close,
    /// Columns and rows, each a u16 LE.
    Resize,
    /// The viewer's display facts as JSON.
    Facts,
    /// Viewer input that is not a person's typing, such as a terminal's reply to a query.
    AutomaticInput,
    /// A kind this adapter neither sends nor reads.
    Other(u8),
}

impl FrameKind {
    const fn code(self) -> u8 {
        match self {
            Self::Data => 0,
            Self::Credit => 1,
            Self::Close => 2,
            Self::Resize => 3,
            Self::Facts => 5,
            Self::AutomaticInput => 6,
            Self::Other(code) => code,
        }
    }

    const fn from_code(code: u8) -> Self {
        match code {
            0 => Self::Data,
            1 => Self::Credit,
            2 => Self::Close,
            3 => Self::Resize,
            5 => Self::Facts,
            6 => Self::AutomaticInput,
            other => Self::Other(other),
        }
    }
}

/// A frame's header, read from the core.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct FrameHeader {
    pub(super) channel: FrameChannel,
    pub(super) kind: FrameKind,
    pub(super) payload_bytes: usize,
}

impl FrameHeader {
    /// Returns an error when the payload runs past herdr-core's bound.
    pub(super) fn decode(header: [u8; FRAME_HEADER_BYTES]) -> anyhow::Result<Self> {
        let [c0, c1, c2, c3, kind, l0, l1, l2, l3] = header;
        let payload_bytes = usize::try_from(u32::from_le_bytes([l0, l1, l2, l3]))
            .ok()
            .filter(|length| *length <= FRAME_PAYLOAD_BYTES_MAX)
            .context("herdr-core sent a frame beyond its bound")?;
        Ok(Self {
            channel: FrameChannel(u32::from_le_bytes([c0, c1, c2, c3])),
            kind: FrameKind::from_code(kind),
            payload_bytes,
        })
    }
}

/// Encodes one frame.
///
/// Returns an error when the payload runs past herdr-core's bound.
pub(super) fn encode_frame(
    channel: FrameChannel,
    kind: FrameKind,
    payload: &[u8],
) -> anyhow::Result<Vec<u8>> {
    let length = u32::try_from(payload.len())
        .ok()
        .filter(|_| payload.len() <= FRAME_PAYLOAD_BYTES_MAX)
        .context("a frame exceeds herdr-core's bound")?;
    let mut frame = Vec::with_capacity(FRAME_HEADER_BYTES + payload.len());
    frame.extend_from_slice(&channel.0.to_le_bytes());
    frame.push(kind.code());
    frame.extend_from_slice(&length.to_le_bytes());
    frame.extend_from_slice(payload);
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_their_channel_kind_and_length() {
        let frame = encode_frame(FrameChannel(7), FrameKind::Resize, &[80, 0, 24, 0]).unwrap();
        let header = FrameHeader::decode(frame[..FRAME_HEADER_BYTES].try_into().unwrap()).unwrap();

        assert_eq!(
            header,
            FrameHeader {
                channel: FrameChannel(7),
                kind: FrameKind::Resize,
                payload_bytes: 4
            }
        );
        assert_eq!(&frame[FRAME_HEADER_BYTES..], [80, 0, 24, 0]);
    }

    #[test]
    fn payloads_past_herdr_cores_bound_are_refused_both_ways() {
        let mut header = [0; FRAME_HEADER_BYTES];
        header[5..]
            .copy_from_slice(&(u32::try_from(FRAME_PAYLOAD_BYTES_MAX).unwrap() + 1).to_le_bytes());

        assert!(FrameHeader::decode(header).is_err());
        assert!(
            encode_frame(
                FrameChannel::CONTROL,
                FrameKind::Data,
                &vec![0; FRAME_PAYLOAD_BYTES_MAX + 1]
            )
            .is_err()
        );
    }

    #[test]
    fn attach_replies_name_a_stream_channel() {
        let reply = |channel: serde_json::Value| serde_json::json!({ "channel": channel });

        assert_eq!(
            FrameChannel::from_reply(&reply(3.into())),
            Some(FrameChannel(3))
        );
        assert_eq!(FrameChannel::from_reply(&reply(0.into())), None);
        assert_eq!(FrameChannel::from_reply(&reply("3".into())), None);
    }
}
