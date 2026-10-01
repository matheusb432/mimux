/// PTY reads buffered for the stream writer before the reader thread blocks.
pub(super) const OUTPUT_CHANNEL_DEPTH: usize = 256;
/// Control frames buffered ahead of PTY output before a stalled peer stops the bridge.
pub(super) const CONTROL_CHANNEL_DEPTH: usize = 16;
pub(crate) const CLOSE_GRACE_MS: u64 = 2_000;
pub(crate) const READ_BUFFER_BYTES: usize = 8 * 1024;
