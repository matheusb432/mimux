//! Bounded message framing shared by browser and native WebTransport adapters.
//!
//! Each frame is an unsigned 32-bit big-endian payload length followed by one Protobuf message.
//! A finished stream ends normally; a reset stream ends abnormally.

use bytes::{Buf as _, BufMut as _, Bytes, BytesMut};

pub const FRAME_BYTES_MAX: usize = 1024 * 1024;
pub const QUEUE_BYTES_MAX: usize = 1024 * 1024;

const FRAME_LENGTH_BYTES: usize = 4;

#[derive(Debug, thiserror::Error)]
#[error("stream frame exceeds {FRAME_BYTES_MAX} bytes")]
pub struct FrameTooLarge;

/// Removes the next complete frame payload from `source`.
pub fn decode_frame(source: &mut BytesMut) -> Result<Option<Bytes>, FrameTooLarge> {
    let Some(header) = source.first_chunk::<FRAME_LENGTH_BYTES>() else {
        return Ok(None);
    };
    let length = u32::from_be_bytes(*header) as usize;
    if length > FRAME_BYTES_MAX {
        return Err(FrameTooLarge);
    }
    if source.len() < FRAME_LENGTH_BYTES + length {
        return Ok(None);
    }
    source.advance(FRAME_LENGTH_BYTES);
    Ok(Some(source.split_to(length).freeze()))
}

/// Appends one length-prefixed frame to `destination`.
pub fn encode_frame(payload: &[u8], destination: &mut BytesMut) -> Result<(), FrameTooLarge> {
    if payload.len() > FRAME_BYTES_MAX {
        return Err(FrameTooLarge);
    }
    let length = u32::try_from(payload.len()).map_err(|_| FrameTooLarge)?;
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

    #[derive(Default)]
    pub struct FrameCodec;

    impl Decoder for FrameCodec {
        type Item = Bytes;
        type Error = io::Error;

        fn decode(&mut self, source: &mut BytesMut) -> io::Result<Option<Self::Item>> {
            super::decode_frame(source)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        }
    }

    impl Encoder<Bytes> for FrameCodec {
        type Error = io::Error;

        fn encode(&mut self, payload: Bytes, destination: &mut BytesMut) -> io::Result<()> {
            super::encode_frame(&payload, destination)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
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
        fn oversized_lengths_are_rejected_before_reading_payload() {
            let mut source = BytesMut::from(&u32::MAX.to_be_bytes()[..]);
            assert!(FrameCodec.decode(&mut source).is_err());
        }
    }
}
