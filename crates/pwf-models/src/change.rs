//! Identifies which box and which client request caused a change.

use nutype::nutype;
use thiserror::Error;

/// Maximum byte length of a box name or request ID.
pub const ATTRIBUTION_VALUE_LENGTH_MAX: usize = 64;

/// Reports a value that is not 1 to 64 ASCII letters, digits, `-`, `_`, or `.`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("must contain 1 to 64 ASCII letters, digits, '-', '_', or '.'")]
pub struct AttributionValueError;

/// Names the machine that sent a request, such as `desktop` or `laptop`.
#[nutype(
    sanitize(trim),
    validate(with = validate_attribution_value, error = AttributionValueError),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, FromStr)
)]
pub struct BoxName(String);

/// Identifies one client-generated mutation attempt so that a retry applies it at most once.
#[nutype(
    sanitize(trim),
    validate(with = validate_attribution_value, error = AttributionValueError),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, FromStr)
)]
pub struct RequestId(String);

/// Reports a request fingerprint that is not 64 lowercase hexadecimal characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("must be a 64-character lowercase hexadecimal digest")]
pub struct RequestFingerprintError;

/// Digests one mutation request's operation and inputs, excluding its request ID.
#[nutype(
    validate(with = validate_request_fingerprint, error = RequestFingerprintError),
    derive(Debug, Clone, PartialEq, Eq, AsRef, Display)
)]
pub struct RequestFingerprint(String);

/// Orders recorded changes; zero precedes the first change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChangeSeq(u64);

impl ChangeSeq {
    pub const BEFORE_FIRST: Self = Self(0);

    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl std::fmt::Display for ChangeSeq {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Reports a change time that is not an RFC 3339 UTC timestamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("change time must be an RFC 3339 UTC timestamp")]
pub struct ChangeRecordedAtError;

/// Records when the server committed a change, in RFC 3339 UTC.
#[nutype(
    validate(with = validate_change_recorded_at, error = ChangeRecordedAtError),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, AsRef, Display)
)]
pub struct ChangeRecordedAt(String);

fn validate_change_recorded_at(raw: &str) -> Result<(), ChangeRecordedAtError> {
    if raw.ends_with('Z') && raw.parse::<jiff::Timestamp>().is_ok() {
        Ok(())
    } else {
        Err(ChangeRecordedAtError)
    }
}

fn validate_request_fingerprint(value: &str) -> Result<(), RequestFingerprintError> {
    if value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        Ok(())
    } else {
        Err(RequestFingerprintError)
    }
}

pub(crate) fn validate_attribution_value(value: &str) -> Result<(), AttributionValueError> {
    if (1..=ATTRIBUTION_VALUE_LENGTH_MAX).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        Ok(())
    } else {
        Err(AttributionValueError)
    }
}

#[cfg(test)]
mod tests {
    use super::{BoxName, ChangeRecordedAt, RequestFingerprint, RequestId};

    #[test]
    fn attribution_values_accept_only_bounded_header_safe_text() {
        for valid in ["desktop", "studio", "box.local_1-a", &"x".repeat(64)] {
            assert_eq!(BoxName::try_new(valid).unwrap().as_ref(), valid);
            assert_eq!(RequestId::try_new(valid).unwrap().as_ref(), valid);
        }
        for invalid in [
            "",
            "   ",
            "two words",
            "slash/name",
            "ação",
            &"x".repeat(65),
        ] {
            assert!(BoxName::try_new(invalid).is_err(), "{invalid:?}");
            assert!(RequestId::try_new(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn fingerprints_and_change_times_accept_only_canonical_text() {
        assert!(RequestFingerprint::try_new("0a".repeat(32)).is_ok());
        for invalid in ["0A".repeat(32), "0".repeat(63), String::new()] {
            assert!(RequestFingerprint::try_new(invalid).is_err());
        }
        assert!(ChangeRecordedAt::try_new("2026-10-11T18:42:15.123Z").is_ok());
        for invalid in ["2026-10-11T18:42:15-03:00", "yesterday"] {
            assert!(ChangeRecordedAt::try_new(invalid).is_err(), "{invalid}");
        }
    }
}
