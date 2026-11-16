use std::{
    fmt::{self, Write as _},
    str::FromStr,
};

use thiserror::Error;

const SHARED_ID_LENGTH: usize = 32;

/// A record's identity on every box: 128 random bits as 32 lowercase hexadecimal digits, minted
/// once by the box that creates the record, since each database numbers its rows on its own.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SharedId(String);

impl SharedId {
    pub fn try_new(value: String) -> Result<Self, SharedIdError> {
        let is_valid = value.len() == SHARED_ID_LENGTH
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if is_valid {
            Ok(Self(value))
        } else {
            Err(SharedIdError)
        }
    }

    /// The ID 16 random bytes spell.
    #[must_use]
    pub fn from_random_bytes(bytes: [u8; 16]) -> Self {
        let mut text = String::with_capacity(SHARED_ID_LENGTH);
        for byte in bytes {
            let _ = write!(text, "{byte:02x}");
        }
        Self(text)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }
}

impl AsRef<str> for SharedId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl FromStr for SharedId {
    type Err = SharedIdError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_new(value.to_owned())
    }
}

impl fmt::Display for SharedId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
#[error("a shared ID is 32 lowercase hexadecimal digits")]
pub struct SharedIdError;

/// A profile's identity on every box, which survives moving between them while its integer ID,
/// numbered by each database, may not.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ProfileSharedId(SharedId);

impl ProfileSharedId {
    pub fn try_new(value: String) -> Result<Self, SharedIdError> {
        SharedId::try_new(value).map(Self)
    }

    #[must_use]
    pub const fn as_shared_id(&self) -> &SharedId {
        &self.0
    }
}

impl From<SharedId> for ProfileSharedId {
    fn from(id: SharedId) -> Self {
        Self(id)
    }
}

impl AsRef<str> for ProfileSharedId {
    fn as_ref(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Display for ProfileSharedId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_ids_are_32_lowercase_hexadecimal_digits() {
        let id = SharedId::from_random_bytes([0xab; 16]);
        assert_eq!(id.as_str(), "ab".repeat(16));
        assert_eq!(SharedId::try_new(id.to_string()), Ok(id));
        for invalid in [
            "AB".repeat(16),
            "ab".repeat(15),
            "zz".repeat(16),
            String::new(),
        ] {
            assert_eq!(SharedId::try_new(invalid), Err(SharedIdError));
        }
    }
}
