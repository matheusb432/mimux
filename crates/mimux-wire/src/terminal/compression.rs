//! Stream-wide DEFLATE for terminal server frames, through [`crate::stream_deflate`].

use bytes::{Buf, Bytes};
use prost::Message as _;

use super::{
    DecodeTerminalFrameError, TerminalServerFrame,
    protobuf::{decode_server_frame_proto, server_frame_to_proto},
};
use crate::{
    pb,
    stream_deflate::{COMPRESSION_BYTES_MIN, DeflateStreamError, StreamDeflater, StreamInflater},
    streaming::FRAME_BYTES_MAX,
};

pub struct EncodedTerminalFrame {
    pub bytes: Bytes,
    pub compressed: bool,
}

/// Encodes one stream's server frames, continuing its compression history across frames.
#[derive(Default)]
pub struct TerminalServerFrameEncoder {
    deflater: StreamDeflater,
}

impl TerminalServerFrameEncoder {
    /// Compresses frames of at least [`COMPRESSION_BYTES_MIN`] bytes.
    ///
    /// # Errors
    ///
    /// A failed compression leaves the stream's history unknown to its peer, so the stream must
    /// end.
    pub fn encode(
        &mut self,
        frame: &TerminalServerFrame,
    ) -> Result<EncodedTerminalFrame, DeflateStreamError> {
        let raw = server_frame_to_proto(frame).encode_to_vec();
        if raw.len() < COMPRESSION_BYTES_MIN {
            return Ok(EncodedTerminalFrame {
                bytes: raw.into(),
                compressed: false,
            });
        }
        let deflated = self.deflater.deflate(&raw)?;
        let compressed = pb::TerminalServerFrame {
            payload: Some(pb::terminal_server_frame::Payload::Deflated(deflated)),
        };
        Ok(EncodedTerminalFrame {
            bytes: compressed.encode_to_vec().into(),
            compressed: true,
        })
    }
}

/// Decodes one stream's server frames, continuing its compression history across frames.
///
/// Create one per stream: a replacement stream starts a new history.
#[derive(Default)]
pub struct TerminalServerFrameDecoder {
    inflater: StreamInflater,
}

impl TerminalServerFrameDecoder {
    /// Decodes a compressed or uncompressed frame.
    ///
    /// # Errors
    ///
    /// Rejects malformed frames, a compressed frame inside another, and a compressed frame that
    /// expands past the stream frame limit. After an error the history is unusable, so the
    /// stream must end.
    pub fn decode(
        &mut self,
        encoded: impl Buf,
    ) -> Result<TerminalServerFrame, DecodeTerminalFrameError> {
        let frame = pb::TerminalServerFrame::decode(encoded)?;
        let Some(pb::terminal_server_frame::Payload::Deflated(deflated)) = frame.payload else {
            return decode_server_frame_proto(frame);
        };
        let inflated = self
            .inflater
            .inflate(&deflated, FRAME_BYTES_MAX)
            .map_err(|_| DecodeTerminalFrameError::CompressedFrame)?;
        // Decoding from `Bytes` lets the output payload share the inflated buffer.
        decode_server_frame_proto(pb::TerminalServerFrame::decode(Bytes::from(inflated))?)
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{RecentFilePath, RecentFiles};

    use super::*;
    use crate::terminal::{
        TerminalData, TerminalRecentFilesUpdate, decode_terminal_server_frame,
        encode_terminal_server_frame,
    };

    fn output(bytes: impl Into<Bytes>) -> TerminalServerFrame {
        TerminalServerFrame::Output(TerminalData::try_new(bytes).unwrap())
    }

    fn round_trip(
        frames: &[TerminalServerFrame],
    ) -> (Vec<EncodedTerminalFrame>, Vec<TerminalServerFrame>) {
        let mut stream_encoder = TerminalServerFrameEncoder::default();
        let mut stream_decoder = TerminalServerFrameDecoder::default();
        let encoded = frames
            .iter()
            .map(|frame| stream_encoder.encode(frame).unwrap())
            .collect::<Vec<_>>();
        let decoded = encoded
            .iter()
            .map(|frame| stream_decoder.decode(frame.bytes.clone()).unwrap())
            .collect();
        (encoded, decoded)
    }

    #[test]
    fn frames_share_one_history_and_decode_exactly() {
        let spinner = |index: usize| {
            output(format!(
                "\x1b[?2026h\x1b[12;1H\x1b[38;5;214m{} Compiling mimux-browser (crate {index} of 812)\x1b[0m\x1b[?2026l",
                ["|", "/", "-", "\\"][index % 4]
            ))
        };
        let recent_files = TerminalServerFrame::RecentFiles(TerminalRecentFilesUpdate::Replaced(
            RecentFiles::try_new(vec![
                RecentFilePath::try_new("/srv/project/notes.md".into()).unwrap(),
            ])
            .unwrap(),
        ));
        let frames = (0..64)
            .map(spinner)
            .chain([recent_files, TerminalServerFrame::ResumeProbeAck(7)])
            .chain((64..128).map(spinner))
            .collect::<Vec<_>>();

        let (encoded, decoded) = round_trip(&frames);

        assert_eq!(decoded, frames);
        let later = &encoded[100];
        assert!(later.compressed);
        let raw = encode_terminal_server_frame(&frames[100]).len();
        assert!(
            later.bytes.len() * 3 < raw,
            "{} of {raw} bytes",
            later.bytes.len()
        );
    }

    #[test]
    fn tiny_frames_stay_uncompressed_and_decode_without_history() {
        let frame = TerminalServerFrame::ResumeProbeAck(1);
        let (encoded, decoded) = round_trip(std::slice::from_ref(&frame));

        assert!(!encoded[0].compressed);
        assert_eq!(decoded, std::slice::from_ref(&frame));
        assert_eq!(
            decode_terminal_server_frame(encoded[0].bytes.clone()).unwrap(),
            frame
        );
    }

    #[test]
    fn incompressible_and_maximal_output_round_trips() {
        let mut random = 42_u64;
        let noise = (0..crate::terminal::TERMINAL_DATA_BYTES_MAX)
            .map(|_| {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                random.to_le_bytes()[0]
            })
            .collect::<Vec<_>>();
        let frames = [
            output(noise),
            output(vec![b'x'; crate::terminal::TERMINAL_DATA_BYTES_MAX]),
        ];

        let (encoded, decoded) = round_trip(&frames);

        assert_eq!(decoded, frames);
        assert!(encoded[1].bytes.len() < 1024);
    }

    #[test]
    fn a_stateless_decoder_rejects_compressed_frames() {
        let (encoded, _) = round_trip(&[output(vec![b'x'; 1024])]);

        assert!(matches!(
            decode_terminal_server_frame(encoded[0].bytes.clone()),
            Err(DecodeTerminalFrameError::CompressedFrame)
        ));
    }

    #[test]
    fn a_frame_decoded_without_its_history_fails() {
        let frames = [output(vec![b'a'; 4096]), output(vec![b'a'; 4096])];
        let (encoded, _) = round_trip(&frames);

        let mut decoder = TerminalServerFrameDecoder::default();
        assert!(decoder.decode(encoded[1].bytes.clone()).is_err());
    }

    fn deflated_frame(deflated: Vec<u8>) -> Bytes {
        pb::TerminalServerFrame {
            payload: Some(pb::terminal_server_frame::Payload::Deflated(deflated)),
        }
        .encode_to_vec()
        .into()
    }

    #[test]
    fn malformed_nested_and_oversized_frames_are_rejected() {
        let mut encoder = TerminalServerFrameEncoder::default();
        let nested = encoder
            .encode(&output(vec![b'n'; 1024]))
            .unwrap()
            .bytes
            .to_vec();
        let mut nested_encoder = TerminalServerFrameEncoder::default();
        let nested = nested_encoder.deflater.deflate(&nested).unwrap();

        let mut bomb_encoder = TerminalServerFrameEncoder::default();
        let bomb = bomb_encoder
            .deflater
            .deflate(&vec![0; FRAME_BYTES_MAX + 1])
            .unwrap();

        let finished = miniz_oxide::deflate::compress_to_vec(b"finished stream", 6);

        for deflated in [vec![0xff; 64], nested, bomb, finished] {
            let mut decoder = TerminalServerFrameDecoder::default();
            assert!(
                decoder.decode(deflated_frame(deflated)).is_err(),
                "malformed frame decoded"
            );
        }
    }
}
