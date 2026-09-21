//! Bounded message framing shared by browser and native WebTransport adapters.

use bytes::{Buf as _, Bytes, BytesMut};
use prost::Message as _;

use crate::pb;

pub const FRAME_BYTES_MAX: usize = 1024 * 1024;
pub const QUEUE_BYTES_MAX: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("invalid stream packet length")]
    InvalidLength,
    #[error("stream packet exceeds its limit")]
    TooLarge,
    #[error("stream packet has no payload")]
    MissingPayload,
    #[error(transparent)]
    Protobuf(#[from] prost::DecodeError),
}

#[derive(Clone, Debug, PartialEq)]
pub enum StreamMessage {
    Binary(Bytes),
    Close(Option<pb::StreamClose>),
    Error(pb::StreamError),
}

impl StreamMessage {
    #[must_use]
    pub fn binary(bytes: impl Into<Bytes>) -> Self {
        Self::Binary(bytes.into())
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let payload = match self {
            Self::Binary(bytes) => pb::stream_packet::Payload::Data(bytes.to_vec()),
            Self::Close(close) => {
                pb::stream_packet::Payload::Close(close.clone().unwrap_or_default())
            }
            Self::Error(error) => pb::stream_packet::Payload::Error(error.clone()),
        };
        pb::StreamPacket {
            payload: Some(payload),
        }
        .encode_to_vec()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, FrameError> {
        if bytes.len() > FRAME_BYTES_MAX {
            return Err(FrameError::TooLarge);
        }
        match pb::StreamPacket::decode(bytes)?.payload {
            Some(pb::stream_packet::Payload::Data(bytes)) => Ok(Self::Binary(bytes.into())),
            Some(pb::stream_packet::Payload::Close(close)) => Ok(Self::Close(Some(close))),
            Some(pb::stream_packet::Payload::Error(error)) => Ok(Self::Error(error)),
            None => Err(FrameError::MissingPayload),
        }
    }
}

pub fn decode_frame(source: &mut BytesMut) -> Result<Option<StreamMessage>, FrameError> {
    let Some(header) = source.first_chunk::<4>() else {
        return Ok(None);
    };
    let length = u32::from_be_bytes(*header) as usize;
    if length == 0 || length > FRAME_BYTES_MAX {
        return Err(FrameError::InvalidLength);
    }
    if source.len() < length + 4 {
        return Ok(None);
    }
    source.advance(4);
    StreamMessage::decode(&source.split_to(length)).map(Some)
}

#[cfg(not(target_arch = "wasm32"))]
pub mod codec {
    use std::io;

    use bytes::{BufMut as _, BytesMut};
    use tokio_util::codec::{Decoder, Encoder};

    use super::{FRAME_BYTES_MAX, StreamMessage};

    #[derive(Default)]
    pub struct FrameCodec;

    impl Decoder for FrameCodec {
        type Item = StreamMessage;
        type Error = io::Error;

        fn decode(&mut self, source: &mut BytesMut) -> io::Result<Option<Self::Item>> {
            super::decode_frame(source).map_err(io::Error::other)
        }
    }

    impl Encoder<StreamMessage> for FrameCodec {
        type Error = io::Error;

        fn encode(&mut self, item: StreamMessage, destination: &mut BytesMut) -> io::Result<()> {
            let bytes = item.encode();
            if bytes.len() > FRAME_BYTES_MAX {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "stream packet exceeds its limit",
                ));
            }
            destination.put_u32(u32::try_from(bytes.len()).map_err(io::Error::other)?);
            destination.extend_from_slice(&bytes);
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn partial_and_combined_reads_preserve_message_boundaries() {
            let mut codec = FrameCodec;
            let mut encoded = BytesMut::new();
            codec
                .encode(StreamMessage::binary(b"one".to_vec()), &mut encoded)
                .unwrap();
            codec
                .encode(StreamMessage::binary(b"two".to_vec()), &mut encoded)
                .unwrap();
            let mut partial = encoded.split_to(5);
            assert!(codec.decode(&mut partial).unwrap().is_none());
            partial.extend_from_slice(&encoded);
            assert_eq!(
                codec.decode(&mut partial).unwrap(),
                Some(StreamMessage::binary(b"one".to_vec()))
            );
            assert_eq!(
                codec.decode(&mut partial).unwrap(),
                Some(StreamMessage::binary(b"two".to_vec()))
            );
            assert!(partial.is_empty());
        }

        #[test]
        fn oversized_lengths_are_rejected_before_reading_payload() {
            let mut source = BytesMut::from(&u32::MAX.to_be_bytes()[..]);
            assert!(FrameCodec.decode(&mut source).is_err());
        }
    }
}
