//! All transport timing, size, and watermark constants — the single source of
//! truth imported by both the server and client drivers.

/// App-level heartbeat cadence (both directions).
pub const HEARTBEAT_PERIOD_MS: u64 = 20_000;
/// Silence past a heartbeat beyond this bound condemns the peer.
pub const LIVENESS_TIMEOUT_MS: u64 = 45_000;
/// Bounded PTY-output channel depth (driver-side).
pub const OUTPUT_CHANNEL_DEPTH: usize = 256;
/// Output backpressure high-water mark (pending frames): coalesce + degrade above.
pub const WATERMARK_HIGH: usize = 192;
/// Output backpressure low-water mark: resume pumping at or below.
pub const WATERMARK_LOW: usize = 64;
/// Bounded grace for sending a Close frame during teardown.
pub const CLOSE_GRACE_MS: u64 = 2_000;
/// PTY read buffer size.
pub const READ_BUFFER_BYTES: usize = 8 * 1024;
/// Max WS frame size.
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;
/// Max WS message size.
pub const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
/// Active-directory poll cadence (plain shells only).
pub const CWD_POLL_MS: u64 = 400;
/// Rich-mode replay ring capacity (events retained for resume).
pub const RING_CAP: usize = 16 * 1024;
/// Client reconnect backoff base.
pub const BACKOFF_BASE_MS: u64 = 500;
/// Client reconnect backoff cap.
pub const BACKOFF_MAX_MS: u64 = 8_000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    // Comparing const-to-const is the point: pin the watermark ordering
    // invariant, not a runtime-computed value.
    #[allow(clippy::assertions_on_constants)]
    fn constants_are_pinned() {
        assert_eq!(HEARTBEAT_PERIOD_MS, 20_000);
        assert_eq!(LIVENESS_TIMEOUT_MS, 45_000);
        assert_eq!(OUTPUT_CHANNEL_DEPTH, 256);
        assert_eq!(WATERMARK_LOW, 64);
        assert_eq!(WATERMARK_HIGH, 192);
        assert!(WATERMARK_LOW < WATERMARK_HIGH);
        assert!(WATERMARK_HIGH < OUTPUT_CHANNEL_DEPTH);
        assert_eq!(READ_BUFFER_BYTES, 8 * 1024);
        assert_eq!(MAX_FRAME_BYTES, 1024 * 1024);
        assert_eq!(MAX_MESSAGE_BYTES, 1024 * 1024);
        assert_eq!(RING_CAP, 16 * 1024);
        assert_eq!(CLOSE_GRACE_MS, 2_000);
        assert_eq!(CWD_POLL_MS, 400);
        assert_eq!(BACKOFF_BASE_MS, 500);
        assert_eq!(BACKOFF_MAX_MS, 8_000);
    }
}
