//! Stream-wide raw DEFLATE for framed streams.
//!
//! One compressor per stream carries its history across frames, so a small frame that repeats
//! recent ones costs a few bytes. Each frame ends with a sync flush, which lets the peer decode it
//! as soon as it arrives; the flush's constant `00 00 FF FF` marker is not sent.

use miniz_oxide::{
    DataFormat, MZError, MZFlush, MZStatus,
    deflate::{core::CompressorOxide, stream::deflate},
    inflate::stream::{InflateState, inflate},
};
use thiserror::Error;

/// Frames smaller than this stay uncompressed: a compressed frame's own field, block header, and
/// flush padding cost about 7 bytes, which is what a repeated 6 to 47 byte frame shrinks to.
pub(crate) const COMPRESSION_BYTES_MIN: usize = 8;
const COMPRESSION_LEVEL: u8 = 6;
const SYNC_FLUSH_MARKER: [u8; 4] = [0, 0, 0xff, 0xff];
const INFLATE_CHUNK_BYTES: usize = 16 * 1024;

#[derive(Debug, Error)]
#[error("stream compression failed: {0:?}")]
pub struct DeflateStreamError(MZError);

/// A compressed frame that is malformed, expands past its bound, or needs a history this stream
/// does not hold.
#[derive(Debug, Error)]
#[error("compressed stream frame is invalid")]
pub(crate) struct InflateStreamError;

pub(crate) struct StreamDeflater {
    compressor: Box<CompressorOxide>,
}

impl Default for StreamDeflater {
    fn default() -> Self {
        let mut compressor = Box::<CompressorOxide>::default();
        compressor.set_format_and_level(DataFormat::Raw, COMPRESSION_LEVEL);
        Self { compressor }
    }
}

impl StreamDeflater {
    /// Compresses one frame after the stream's earlier frames.
    ///
    /// # Errors
    ///
    /// A failed compression leaves the stream's history unknown to its peer, so the stream must
    /// end.
    pub(crate) fn deflate(&mut self, input: &[u8]) -> Result<Vec<u8>, DeflateStreamError> {
        // Incompressible input grows by a few bytes per block, so this capacity rarely grows.
        let mut output = vec![0; input.len() + input.len() / 16 + 64];
        let (mut consumed, mut written) = (0, 0);
        loop {
            let result = deflate(
                &mut self.compressor,
                &input[consumed..],
                &mut output[written..],
                MZFlush::Sync,
            );
            result.status.map_err(DeflateStreamError)?;
            consumed += result.bytes_consumed;
            written += result.bytes_written;
            if consumed == input.len() && written < output.len() {
                break;
            }
            output.resize(output.len() * 2, 0);
        }
        output.truncate(written);
        if !output.ends_with(&SYNC_FLUSH_MARKER) {
            return Err(DeflateStreamError(MZError::Stream));
        }
        output.truncate(written - SYNC_FLUSH_MARKER.len());
        Ok(output)
    }
}

/// Create one per stream: a replacement stream starts a new history.
pub(crate) struct StreamInflater {
    inflater: Box<InflateState>,
    /// Where each inflate call writes, kept so a frame allocates and zeroes no scratch space.
    chunk: Box<[u8]>,
}

impl Default for StreamInflater {
    fn default() -> Self {
        Self {
            inflater: InflateState::new_boxed(DataFormat::Raw),
            chunk: vec![0; INFLATE_CHUNK_BYTES].into_boxed_slice(),
        }
    }
}

impl StreamInflater {
    /// Decompresses one frame after the stream's earlier frames, up to `output_bytes_max`.
    ///
    /// # Errors
    ///
    /// After an error the history is unusable, so the stream must end.
    pub(crate) fn inflate(
        &mut self,
        deflated: &[u8],
        output_bytes_max: usize,
    ) -> Result<Vec<u8>, InflateStreamError> {
        if deflated.len() > output_bytes_max {
            return Err(InflateStreamError);
        }
        let mut input = Vec::with_capacity(deflated.len() + SYNC_FLUSH_MARKER.len());
        input.extend_from_slice(deflated);
        input.extend_from_slice(&SYNC_FLUSH_MARKER);
        let mut output = Vec::new();
        let mut consumed = 0;
        loop {
            let result = inflate(
                &mut self.inflater,
                &input[consumed..],
                &mut self.chunk,
                MZFlush::None,
            );
            consumed += result.bytes_consumed;
            if output.len() + result.bytes_written > output_bytes_max {
                return Err(InflateStreamError);
            }
            output.extend_from_slice(&self.chunk[..result.bytes_written]);
            match result.status {
                Ok(MZStatus::Ok) => {}
                // The inflater reports its input used up and its output written this way. A call
                // that leaves the chunk partly filled may still hold output, so only this ends a
                // frame; it leaves the history usable.
                Err(MZError::Buf) if consumed == input.len() => return Ok(output),
                // The sender never finishes the stream, and errors leave no usable history.
                Ok(MZStatus::StreamEnd | MZStatus::NeedDict) | Err(_) => {
                    return Err(InflateStreamError);
                }
            }
            if result.bytes_consumed == 0 && result.bytes_written == 0 {
                return Err(InflateStreamError);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT_BYTES_MAX: usize = 1024 * 1024;

    /// Bytes with little repetition, so frames deflate to about their own size.
    fn noise(length: usize, seed: u64) -> Vec<u8> {
        let mut random = seed | 1;
        (0..length)
            .map(|_| {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                random.to_le_bytes()[0]
            })
            .collect()
    }

    fn assert_round_trips(frames: &[Vec<u8>]) {
        let mut sender = StreamDeflater::default();
        let mut receiver = StreamInflater::default();
        for (index, frame) in frames.iter().enumerate() {
            let deflated = sender.deflate(frame).unwrap();
            let inflated = receiver.inflate(&deflated, OUTPUT_BYTES_MAX);
            assert!(
                inflated.is_ok_and(|inflated| inflated == *frame),
                "frame {index} of {} bytes",
                frame.len()
            );
        }
    }

    #[test]
    fn frames_that_fill_whole_inflate_chunks_decode_and_keep_the_history() {
        for chunks in 1..=5 {
            let length = chunks * INFLATE_CHUNK_BYTES;
            assert_round_trips(&[vec![b'x'; length], b"after the repeats".to_vec()]);
            assert_round_trips(&[noise(length, 7), b"after the noise".to_vec()]);
        }
    }

    #[test]
    fn frames_around_the_inflate_chunk_and_window_sizes_decode_in_one_stream() {
        let lengths = [INFLATE_CHUNK_BYTES, 2 * INFLATE_CHUNK_BYTES, 65_536]
            .into_iter()
            .flat_map(|length| length - 2..=length + 2);
        let repeats: Vec<_> = lengths.clone().map(|length| vec![b'x'; length]).collect();
        let noises: Vec<_> = (1..)
            .zip(lengths)
            .map(|(seed, length)| noise(length, seed))
            .collect();
        assert_round_trips(&repeats);
        assert_round_trips(&noises);
    }

    #[test]
    fn a_frame_that_expands_past_its_bound_is_rejected() {
        let deflated = StreamDeflater::default()
            .deflate(&vec![0; 2 * INFLATE_CHUNK_BYTES])
            .unwrap();
        let mut inflater = StreamInflater::default();
        assert!(
            inflater
                .inflate(&deflated, 2 * INFLATE_CHUNK_BYTES - 1)
                .is_err()
        );
        let mut inflater = StreamInflater::default();
        assert!(inflater.inflate(&deflated, 2 * INFLATE_CHUNK_BYTES).is_ok());
    }
}
