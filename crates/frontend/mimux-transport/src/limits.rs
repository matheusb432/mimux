//! Client reconnect limits.

pub const BACKOFF_BASE_MS: u64 = 500;
pub const BACKOFF_MAX_MS: u64 = 8_000;
pub const RECONNECT_ATTEMPTS_MAX: u32 = 5;
