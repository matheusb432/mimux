//! A paired device's passcode, and the unlock tokens that prove a device's user entered it.

use std::fmt;

use thiserror::Error;

/// The digits a device's user enters to unlock it.
#[derive(Clone)]
pub struct DevicePasscode(String);

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error(
    "a passcode is {} to {} digits",
    DevicePasscode::DIGITS_MIN,
    DevicePasscode::DIGITS_MAX
)]
pub struct DevicePasscodeError;

impl DevicePasscode {
    pub const DIGITS_MIN: usize = 4;
    pub const DIGITS_MAX: usize = 12;

    /// # Errors
    ///
    /// Returns an error unless `value` is [`Self::DIGITS_MIN`] to [`Self::DIGITS_MAX`] ASCII
    /// digits and nothing else.
    pub fn parse(value: String) -> Result<Self, DevicePasscodeError> {
        if !(Self::DIGITS_MIN..=Self::DIGITS_MAX).contains(&value.len())
            || !value.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(DevicePasscodeError);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for DevicePasscode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DevicePasscode([redacted])")
    }
}

/// Proof that a device's user entered its passcode, which every box of the workspace accepts
/// until it expires or the device's passcode changes. Its encoding is the issuer's; here it is
/// URL-safe base64 text of bounded length.
#[derive(Clone)]
pub struct UnlockToken(String);

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("the unlock token is malformed")]
pub struct UnlockTokenError;

impl UnlockToken {
    pub const LENGTH_MAX: usize = 128;

    /// # Errors
    ///
    /// Returns an error unless `value` is 1 to [`Self::LENGTH_MAX`] characters of the URL-safe
    /// base64 alphabet, without padding.
    pub fn parse(value: String) -> Result<Self, UnlockTokenError> {
        if value.is_empty()
            || value.len() > Self::LENGTH_MAX
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            return Err(UnlockTokenError);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for UnlockToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("UnlockToken([redacted])")
    }
}

/// What unlocking a device answers: the token, and when it stops unlocking the device.
#[derive(Clone, Debug)]
pub struct DeviceUnlock {
    pub token: UnlockToken,
    pub expires_at: jiff::Timestamp,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_passcode_is_four_to_twelve_ascii_digits() {
        for valid in ["1234", "000000", "123456789012"] {
            assert_eq!(
                DevicePasscode::parse(valid.to_owned()).unwrap().expose(),
                valid
            );
        }
        for invalid in [
            "",
            "123",
            "1234567890123",
            "12a4",
            " 1234",
            "1234\n",
            "١٢٣٤",
            "１２３４",
        ] {
            assert_eq!(
                DevicePasscode::parse(invalid.to_owned()).map(|_| ()),
                Err(DevicePasscodeError),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn debug_output_hides_passcodes_and_unlock_tokens() {
        let passcode = DevicePasscode::parse("1234".to_owned()).unwrap();
        let token = UnlockToken::parse("c2VjcmV0LXRva2Vu".to_owned()).unwrap();
        assert_eq!(format!("{passcode:?}"), "DevicePasscode([redacted])");
        assert_eq!(format!("{token:?}"), "UnlockToken([redacted])");
    }

    #[test]
    fn an_unlock_token_is_bounded_url_safe_base64() {
        for valid in ["A", "a-b_c0", &"x".repeat(UnlockToken::LENGTH_MAX)] {
            assert!(UnlockToken::parse(valid.to_owned()).is_ok(), "{valid}");
        }
        for invalid in [
            String::new(),
            "x".repeat(UnlockToken::LENGTH_MAX + 1),
            "a+b".to_owned(),
            "a/b".to_owned(),
            "ab==".to_owned(),
            "a b".to_owned(),
            "a\r\nb".to_owned(),
        ] {
            assert_eq!(
                UnlockToken::parse(invalid.clone()).map(|_| ()),
                Err(UnlockTokenError),
                "{invalid:?}"
            );
        }
    }
}
