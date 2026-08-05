pub(super) const OUTPUT_CHANNEL_DEPTH: usize = 256;
pub(super) const WATERMARK_HIGH: usize = 192;
pub(super) const WATERMARK_LOW: usize = 64;
pub(super) const CLOSE_GRACE_MS: u64 = 2_000;
pub(crate) const READ_BUFFER_BYTES: usize = 8 * 1024;
pub(crate) const MAX_FRAME_BYTES: usize = 1024 * 1024;
pub(crate) const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
pub(super) const CWD_POLL_MS: u64 = 400;
pub(super) const DEGRADED_POLL_MS: u64 = 5;

const _: () = {
    assert!(WATERMARK_LOW < WATERMARK_HIGH);
    assert!(WATERMARK_HIGH < OUTPUT_CHANNEL_DEPTH);
};
