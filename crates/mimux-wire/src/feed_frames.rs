//! Feed stream updates, compressed across the stream when the client asks, through
//! [`crate::stream_deflate`].

use bytes::Bytes;
use prost::Message;
use thiserror::Error;

use crate::{
    pb,
    stream_deflate::{COMPRESSION_BYTES_MIN, DeflateStreamError, StreamDeflater, StreamInflater},
    streaming::FRAME_BYTES_MAX,
};

/// How a feed stream frames its updates, as its `StreamOpen` asked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FeedCompression {
    /// Each frame is the update's message.
    Off,
    /// Each frame is a `FeedFrame` continuing one compression history.
    StreamDeflate,
}

impl FeedCompression {
    /// What a client asked for in the stream's first frame.
    #[must_use]
    pub const fn requested(open: &pb::StreamOpen) -> Self {
        Self::from_flag(open.feed_compression)
    }

    /// What a client asks for on a session whose bootstrap offered compression or did not.
    #[must_use]
    pub const fn offered(bootstrap: &pb::OpenStreamConnectionResponse) -> Self {
        Self::from_flag(bootstrap.feed_compression)
    }

    const fn from_flag(flag: bool) -> Self {
        if flag { Self::StreamDeflate } else { Self::Off }
    }

    /// The `StreamOpen.feed_compression` flag that asks for this.
    #[must_use]
    pub const fn is_requested(self) -> bool {
        matches!(self, Self::StreamDeflate)
    }
}

/// Encodes one feed stream's updates; create one per stream.
pub struct FeedFrameEncoder(Option<StreamDeflater>);

impl FeedFrameEncoder {
    #[must_use]
    pub fn new(compression: FeedCompression) -> Self {
        Self(match compression {
            FeedCompression::Off => None,
            FeedCompression::StreamDeflate => Some(StreamDeflater::default()),
        })
    }

    /// Compresses updates of at least [`COMPRESSION_BYTES_MIN`] bytes on a compressed stream.
    ///
    /// # Errors
    ///
    /// A failed compression leaves the stream's history unknown to its peer, so the stream must
    /// end.
    pub fn encode(&mut self, update: &impl Message) -> Result<Bytes, DeflateStreamError> {
        let message = update.encode_to_vec();
        let Some(deflater) = &mut self.0 else {
            return Ok(message.into());
        };
        let payload = if message.len() < COMPRESSION_BYTES_MIN {
            pb::feed_frame::Payload::Update(message)
        } else {
            pb::feed_frame::Payload::Deflated(deflater.deflate(&message)?)
        };
        Ok(pb::FeedFrame {
            payload: Some(payload),
        }
        .encode_to_vec()
        .into())
    }
}

/// A feed frame that is malformed, holds an invalid update, or a compressed update that expands
/// past the frame limit or needs a history this stream does not hold.
#[derive(Debug, Error)]
#[error("feed stream frame is invalid")]
pub struct DecodeFeedFrameError;

/// Decodes one feed stream's updates; create one per stream, since a replacement stream starts
/// a new history.
pub struct FeedFrameDecoder(Option<StreamInflater>);

impl FeedFrameDecoder {
    #[must_use]
    pub fn new(compression: FeedCompression) -> Self {
        Self(match compression {
            FeedCompression::Off => None,
            FeedCompression::StreamDeflate => Some(StreamInflater::default()),
        })
    }

    /// Decodes the update one frame carries.
    ///
    /// # Errors
    ///
    /// After an error the history is unusable, so the stream must end.
    pub fn decode<T: Message + Default>(
        &mut self,
        frame: Bytes,
    ) -> Result<T, DecodeFeedFrameError> {
        T::decode(self.decode_encoded(frame)?).map_err(|_| DecodeFeedFrameError)
    }

    /// The encoded update one frame carries, as the server encoded it before framing, which
    /// [`crate::feed_fingerprint::FeedFingerprint`]s are computed over.
    ///
    /// # Errors
    ///
    /// After an error the history is unusable, so the stream must end.
    pub fn decode_encoded(&mut self, frame: Bytes) -> Result<Bytes, DecodeFeedFrameError> {
        let Some(inflater) = &mut self.0 else {
            return Ok(frame);
        };
        match pb::FeedFrame::decode(frame)
            .map_err(|_| DecodeFeedFrameError)?
            .payload
        {
            Some(pb::feed_frame::Payload::Update(message)) => Ok(message.into()),
            Some(pb::feed_frame::Payload::Deflated(deflated)) => inflater
                .inflate(&deflated, FRAME_BYTES_MAX)
                .map(Bytes::from)
                .map_err(|_| DecodeFeedFrameError),
            None => Err(DecodeFeedFrameError),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts(count: usize) -> pb::WatchRemoteHostsResponse {
        pb::WatchRemoteHostsResponse {
            remote_hosts: (0..count)
                .map(|index| pb::RemoteHostSessions {
                    host: format!("notebook-{index}"),
                    last_known_session_names: vec![
                        format!("project-{index}"),
                        "scratch".to_owned(),
                    ],
                    ..pb::RemoteHostSessions::default()
                })
                .collect(),
            unchanged: false,
        }
    }

    fn round_trip(
        compression: FeedCompression,
        updates: &[pb::WatchRemoteHostsResponse],
    ) -> (Vec<Bytes>, Vec<pb::WatchRemoteHostsResponse>) {
        let mut encoder = FeedFrameEncoder::new(compression);
        let mut decoder = FeedFrameDecoder::new(compression);
        let frames: Vec<_> = updates
            .iter()
            .map(|update| encoder.encode(update).unwrap())
            .collect();
        let updates_received = frames
            .iter()
            .map(|frame| decoder.decode(frame.clone()).unwrap())
            .collect();
        (frames, updates_received)
    }

    #[test]
    fn a_compressed_stream_shrinks_repeated_updates_and_decodes_them_exactly() {
        let updates = vec![
            hosts(40),
            hosts(41),
            hosts(40),
            pb::WatchRemoteHostsResponse::default(),
        ];

        let (frames, decoded) = round_trip(FeedCompression::StreamDeflate, &updates);

        assert_eq!(decoded, updates);
        let repeat = frames[2].len();
        let plain = updates[2].encoded_len();
        assert!(repeat * 10 < plain, "{repeat} of {plain} bytes");
    }

    #[test]
    fn an_uncompressed_stream_sends_each_message_as_it_is() {
        let updates = vec![hosts(3)];

        let (frames, decoded) = round_trip(FeedCompression::Off, &updates);

        assert_eq!(decoded, updates);
        assert_eq!(frames[0], Bytes::from(updates[0].encode_to_vec()));
    }

    #[test]
    fn a_compressed_frame_without_its_history_or_past_the_frame_limit_is_rejected() {
        let mut encoder = FeedFrameEncoder::new(FeedCompression::StreamDeflate);
        let _first = encoder.encode(&hosts(40)).unwrap();
        let second = encoder.encode(&hosts(40)).unwrap();
        let mut decoder = FeedFrameDecoder::new(FeedCompression::StreamDeflate);
        assert!(
            decoder
                .decode::<pb::WatchRemoteHostsResponse>(second)
                .is_err()
        );

        let bomb = StreamDeflater::default()
            .deflate(&vec![0; FRAME_BYTES_MAX + 1])
            .unwrap();
        let frame = pb::FeedFrame {
            payload: Some(pb::feed_frame::Payload::Deflated(bomb)),
        };
        let mut decoder = FeedFrameDecoder::new(FeedCompression::StreamDeflate);
        assert!(
            decoder
                .decode::<pb::WatchRemoteHostsResponse>(frame.encode_to_vec().into())
                .is_err()
        );
    }
}
