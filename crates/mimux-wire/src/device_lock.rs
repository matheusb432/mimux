//! How HTTP requests carry a device's unlock token, and how plain HTTP answers say a device is
//! locked.

/// The request header that carries an unlock token.
pub const UNLOCK_HEADER: &str = "mimux-unlock";

/// The header of a plain HTTP refusal, such as a file preview's `403`, that names its reason.
pub const ERROR_REASON_HEADER: &str = "mimux-error-reason";

/// The [`ERROR_REASON_HEADER`] value of a refusal because the device must unlock first.
pub const ERROR_REASON_HEADER_DEVICE_LOCKED: &str = "device_locked";
