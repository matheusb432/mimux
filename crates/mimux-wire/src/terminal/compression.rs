use bytes::Bytes;
use miniz_oxide::{
    deflate::compress_to_vec,
    inflate::{
        TINFLStatus,
        core::{DecompressorOxide, decompress, inflate_flags},
    },
};
use prost::Message as _;

use super::{
    DecodeTerminalFrameError, TERMINAL_DATA_BYTES_MAX, TerminalBandwidthMode, TerminalData,
    TerminalServerFrame, protobuf::server_frame_to_proto,
};
use crate::pb;

const COMPRESSION_BYTES_MIN: usize = 256;
const COMPRESSION_SAVING_BYTES_MIN: usize = 16;

pub struct EncodedTerminalOutput {
    pub bytes: Vec<u8>,
    pub compressed: bool,
}

/// Encodes an independent raw DEFLATE block only when the complete frame saves bytes.
#[must_use]
pub fn encode_terminal_output(
    data: &TerminalData,
    mode: TerminalBandwidthMode,
) -> EncodedTerminalOutput {
    let raw = server_frame_to_proto(&TerminalServerFrame::Output(data.clone()));
    if mode == TerminalBandwidthMode::Standard || data.len() < COMPRESSION_BYTES_MIN {
        return EncodedTerminalOutput {
            bytes: raw.encode_to_vec(),
            compressed: false,
        };
    }
    let compressed = compress_to_vec(data.as_bytes(), 1);
    let output = pb::TerminalOutput {
        data: Bytes::from(compressed),
        compression: pb::TerminalOutputCompression::Deflate.into(),
        decoded_bytes: u32::try_from(data.len()).unwrap_or(u32::MAX),
    };
    let compressed = pb::TerminalServerFrame {
        payload: Some(pb::terminal_server_frame::Payload::Output(output)),
    };
    if compressed.encoded_len() + COMPRESSION_SAVING_BYTES_MIN <= raw.encoded_len() {
        EncodedTerminalOutput {
            bytes: compressed.encode_to_vec(),
            compressed: true,
        }
    } else {
        EncodedTerminalOutput {
            bytes: raw.encode_to_vec(),
            compressed: false,
        }
    }
}

pub(super) fn decode_output(
    output: pb::TerminalOutput,
    mode: TerminalBandwidthMode,
) -> Result<TerminalData, DecodeTerminalFrameError> {
    if output.compression == i32::from(pb::TerminalOutputCompression::Unspecified) {
        if output.decoded_bytes != 0 {
            return Err(DecodeTerminalFrameError::CompressedOutput);
        }
        return Ok(TerminalData::try_new(output.data)?);
    }
    if mode != TerminalBandwidthMode::Low
        || output.compression != i32::from(pb::TerminalOutputCompression::Deflate)
    {
        return Err(DecodeTerminalFrameError::OutputCompression);
    }
    let size = usize::try_from(output.decoded_bytes)
        .map_err(|_| DecodeTerminalFrameError::CompressedOutput)?;
    if size == 0 || size > TERMINAL_DATA_BYTES_MAX || output.data.len() > TERMINAL_DATA_BYTES_MAX {
        return Err(DecodeTerminalFrameError::CompressedOutput);
    }
    let mut decoded = vec![0; size];
    let mut decompressor = Box::<DecompressorOxide>::default();
    let (status, consumed, produced) = decompress(
        &mut decompressor,
        &output.data,
        &mut decoded,
        0,
        inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
    );
    if status != TINFLStatus::Done || consumed != output.data.len() || produced != size {
        return Err(DecodeTerminalFrameError::CompressedOutput);
    }
    Ok(TerminalData::try_new(decoded)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::{decode_terminal_server_frame, decode_terminal_server_frame_with_mode};

    #[test]
    fn output_compression_requires_negotiation_and_preserves_every_byte() {
        let data = TerminalData::try_new(b"\x1b[2Jhello world\r\n".repeat(2048)).unwrap();
        let encoded = encode_terminal_output(&data, TerminalBandwidthMode::Low);
        assert!(encoded.compressed);
        assert!(encoded.bytes.len() < data.len() / 4);
        assert!(decode_terminal_server_frame(encoded.bytes.as_slice()).is_err());
        assert_eq!(
            decode_terminal_server_frame_with_mode(
                encoded.bytes.as_slice(),
                TerminalBandwidthMode::Low
            )
            .unwrap(),
            TerminalServerFrame::Output(data)
        );
    }

    #[test]
    fn small_and_incompressible_blocks_keep_the_original_frame() {
        let mut random = 42_u64;
        let noise = (0..8192)
            .map(|_| {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                random.to_le_bytes()[0]
            })
            .collect::<Vec<_>>();
        for bytes in [b"x".to_vec(), noise] {
            let data = TerminalData::try_new(bytes).unwrap();
            let encoded = encode_terminal_output(&data, TerminalBandwidthMode::Low);
            assert!(!encoded.compressed);
            assert_eq!(
                encoded.bytes,
                encode_terminal_output(&data, TerminalBandwidthMode::Standard).bytes
            );
        }
    }

    #[test]
    fn invalid_compressed_blocks_fail_before_unbounded_allocation() {
        let original = pb::TerminalOutput {
            data: compress_to_vec(&[b'x'; 1024], 1).into(),
            compression: pb::TerminalOutputCompression::Deflate.into(),
            decoded_bytes: 1024,
        };
        for size in [0, 1023, 1025, 65537, u32::MAX] {
            let mut output = original.clone();
            output.decoded_bytes = size;
            assert!(decode_output(output, TerminalBandwidthMode::Low).is_err());
        }
        let mut trailing = original.clone();
        let mut bytes = trailing.data.to_vec();
        bytes.push(0);
        trailing.data = bytes.into();
        assert!(decode_output(trailing, TerminalBandwidthMode::Low).is_err());
        let mut truncated = original.clone();
        truncated.data = truncated.data.slice(..truncated.data.len() - 1);
        assert!(decode_output(truncated, TerminalBandwidthMode::Low).is_err());
        let mut unknown = original;
        unknown.compression = 99;
        assert!(decode_output(unknown, TerminalBandwidthMode::Low).is_err());
    }
}
