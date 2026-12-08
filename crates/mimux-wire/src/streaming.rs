//! Bounded message framing shared by browser and native WebTransport adapters.
//!
//! Each frame is an unsigned 32-bit big-endian payload length followed by one message: Protobuf on
//! the servers' streams, JSON on the phone relay's. Each protocol caps its frames.
//! A finished stream ends normally; a reset stream ends abnormally.

use bytes::{Buf as _, BufMut as _, Bytes, BytesMut};

/// The frame cap of the servers' streams.
pub const FRAME_BYTES_MAX: usize = 1024 * 1024;
pub const QUEUE_BYTES_MAX: usize = 1024 * 1024;

const FRAME_LENGTH_BYTES: usize = 4;

#[derive(Debug, thiserror::Error)]
#[error("stream frame exceeds {frame_bytes_max} bytes")]
pub struct FrameTooLarge {
    frame_bytes_max: usize,
}

/// Removes the next complete frame payload from `source`, refusing one longer than
/// `frame_bytes_max` before its payload arrives.
pub fn decode_frame(
    source: &mut BytesMut,
    frame_bytes_max: usize,
) -> Result<Option<Bytes>, FrameTooLarge> {
    let Some(header) = source.first_chunk::<FRAME_LENGTH_BYTES>() else {
        return Ok(None);
    };
    let length = u32::from_be_bytes(*header) as usize;
    if length > frame_bytes_max {
        return Err(FrameTooLarge { frame_bytes_max });
    }
    if source.len() < FRAME_LENGTH_BYTES + length {
        return Ok(None);
    }
    source.advance(FRAME_LENGTH_BYTES);
    Ok(Some(source.split_to(length).freeze()))
}

/// Appends one length-prefixed frame to `destination`, refusing a payload longer than
/// `frame_bytes_max`.
pub fn encode_frame(
    payload: &[u8],
    destination: &mut BytesMut,
    frame_bytes_max: usize,
) -> Result<(), FrameTooLarge> {
    let too_large = FrameTooLarge { frame_bytes_max };
    if payload.len() > frame_bytes_max {
        return Err(too_large);
    }
    let length = u32::try_from(payload.len()).map_err(|_| too_large)?;
    destination.reserve(FRAME_LENGTH_BYTES + payload.len());
    destination.put_u32(length);
    destination.extend_from_slice(payload);
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
pub mod codec {
    use std::io;

    use bytes::{Bytes, BytesMut};
    use tokio_util::codec::{Decoder, Encoder};

    /// Frames a byte stream, refusing frames longer than its cap.
    pub struct FrameCodec {
        frame_bytes_max: usize,
    }

    impl FrameCodec {
        #[must_use]
        pub const fn new(frame_bytes_max: usize) -> Self {
            Self { frame_bytes_max }
        }
    }

    impl Decoder for FrameCodec {
        type Item = Bytes;
        type Error = io::Error;

        fn decode(&mut self, source: &mut BytesMut) -> io::Result<Option<Self::Item>> {
            super::decode_frame(source, self.frame_bytes_max)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        }
    }

    impl Encoder<Bytes> for FrameCodec {
        type Error = io::Error;

        fn encode(&mut self, payload: Bytes, destination: &mut BytesMut) -> io::Result<()> {
            super::encode_frame(&payload, destination, self.frame_bytes_max)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::{super::FRAME_BYTES_MAX, *};

        #[test]
        fn partial_and_combined_reads_preserve_message_boundaries() {
            let mut codec = FrameCodec::new(FRAME_BYTES_MAX);
            let mut encoded = BytesMut::new();
            codec
                .encode(Bytes::from_static(b"one"), &mut encoded)
                .unwrap();
            codec.encode(Bytes::new(), &mut encoded).unwrap();
            codec
                .encode(Bytes::from_static(b"two"), &mut encoded)
                .unwrap();
            let mut partial = encoded.split_to(5);
            assert!(codec.decode(&mut partial).unwrap().is_none());
            partial.extend_from_slice(&encoded);
            assert_eq!(codec.decode(&mut partial).unwrap().unwrap(), "one");
            assert_eq!(codec.decode(&mut partial).unwrap().unwrap(), "");
            assert_eq!(codec.decode(&mut partial).unwrap().unwrap(), "two");
            assert!(partial.is_empty());
        }

        #[test]
        fn frames_longer_than_the_codecs_cap_are_refused_before_their_payload_is_read() {
            let mut codec = FrameCodec::new(8);
            let mut encoded = BytesMut::new();
            codec
                .encode(Bytes::from_static(b"12345678"), &mut encoded)
                .unwrap();
            assert_eq!(codec.decode(&mut encoded).unwrap().unwrap(), "12345678");
            assert!(
                codec
                    .encode(Bytes::from_static(b"123456789"), &mut encoded)
                    .is_err()
            );
            let mut header_only = BytesMut::from(&9_u32.to_be_bytes()[..]);
            assert!(codec.decode(&mut header_only).is_err());
            let mut oversized = BytesMut::from(&u32::MAX.to_be_bytes()[..]);
            assert!(
                FrameCodec::new(FRAME_BYTES_MAX)
                    .decode(&mut oversized)
                    .is_err()
            );
        }
    }
}
