//! Values of a resumable upload, which a client sends in chunks and the server stages until the
//! client commits it.

use std::fmt::{self, Debug, Formatter};

use thiserror::Error;

use super::{UploadFileBytes, UploadFileBytesError};

const UPLOAD_SESSION_ID_RANDOM_BYTES: usize = 16;
const STAGED_FILE_EXTENSION: &str = ".part";

/// The server-chosen identifier of one staged upload: 32 lowercase hexadecimal digits, so it can
/// name the staged file.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct UploadSessionId(String);

impl UploadSessionId {
    #[must_use]
    pub fn from_random_bytes(bytes: [u8; UPLOAD_SESSION_ID_RANDOM_BYTES]) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        Self(
            bytes
                .into_iter()
                .flat_map(|byte| {
                    [
                        char::from(HEX[usize::from(byte >> 4)]),
                        char::from(HEX[usize::from(byte & 15)]),
                    ]
                })
                .collect(),
        )
    }

    pub fn try_new(value: String) -> Result<Self, UploadSessionIdError> {
        let is_valid = value.len() == UPLOAD_SESSION_ID_RANDOM_BYTES * 2
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if !is_valid {
            return Err(UploadSessionIdError);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The name of the file the server stages this upload in.
    #[must_use]
    pub fn staged_file_name(&self) -> String {
        format!("{}{STAGED_FILE_EXTENSION}", self.0)
    }

    /// The upload whose staged file `name` is, or `None` for a file the server did not stage.
    #[must_use]
    pub fn from_staged_file_name(name: &str) -> Option<Self> {
        let id = name.strip_suffix(STAGED_FILE_EXTENSION)?;
        Self::try_new(id.to_owned()).ok()
    }
}

impl fmt::Display for UploadSessionId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("the upload session ID is invalid")]
pub struct UploadSessionIdError;

/// The size a resumable upload declares up front, within the upload limit.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct UploadFileSize(u64);

impl UploadFileSize {
    pub fn try_new(size_bytes: u64) -> Result<Self, UploadFileBytesError> {
        if size_bytes > UploadFileBytes::SIZE_BYTES_MAX_U64 {
            return Err(UploadFileBytesError {
                max_size: UploadFileBytes::SIZE_BYTES_MAX_U64,
            });
        }
        Ok(Self(size_bytes))
    }

    #[must_use]
    pub const fn bytes(self) -> u64 {
        self.0
    }
}

/// One nonempty chunk of a resumable upload, at most [`Self::SIZE_BYTES_MAX`] bytes, so a weak
/// uplink resends little after losing a connection.
#[derive(Eq, PartialEq)]
pub struct UploadChunkBytes(Vec<u8>);

impl UploadChunkBytes {
    pub const SIZE_BYTES_MAX: usize = 1024 * 1024;
    pub const SIZE_BYTES_MAX_U64: u64 = Self::SIZE_BYTES_MAX as u64;

    pub fn try_new(bytes: Vec<u8>) -> Result<Self, UploadChunkBytesError> {
        if bytes.is_empty() {
            return Err(UploadChunkBytesError::Empty);
        }
        if bytes.len() > Self::SIZE_BYTES_MAX {
            return Err(UploadChunkBytesError::TooLarge {
                max_size: Self::SIZE_BYTES_MAX_U64,
            });
        }
        Ok(Self(bytes))
    }

    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }

    #[must_use]
    pub fn size_bytes(&self) -> u64 {
        u64::try_from(self.0.len()).unwrap_or(Self::SIZE_BYTES_MAX_U64)
    }
}

impl Debug for UploadChunkBytes {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UploadChunkBytes")
            .field("size_bytes", &self.0.len())
            .finish()
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum UploadChunkBytesError {
    #[error("an upload chunk must not be empty")]
    Empty,
    #[error("an upload chunk exceeds the {max_size}-byte limit")]
    TooLarge { max_size: u64 },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_ids_are_lowercase_hex_of_sixteen_random_bytes() {
        let id = UploadSessionId::from_random_bytes([0xab; 16]);
        assert_eq!(id.as_str(), "ab".repeat(16));
        assert_eq!(UploadSessionId::try_new(id.as_str().to_owned()), Ok(id));
        for invalid in [
            String::new(),
            "AB".repeat(16),
            "ab".repeat(15),
            "ab".repeat(17),
            format!("../{}", "a".repeat(29)),
        ] {
            assert_eq!(UploadSessionId::try_new(invalid), Err(UploadSessionIdError));
        }
    }

    #[test]
    fn a_staged_file_name_names_its_session_and_no_other_file_does() {
        let id = UploadSessionId::from_random_bytes([0x0f; 16]);

        assert_eq!(id.staged_file_name(), format!("{}.part", "0f".repeat(16)));
        assert_eq!(
            UploadSessionId::from_staged_file_name(&id.staged_file_name()),
            Some(id)
        );
        for other in [
            "0f".repeat(16),
            format!("{}.txt", "0f".repeat(16)),
            format!("{}.part", "0f".repeat(8)),
            format!("{}.PART", "0f".repeat(16)),
            "notes.part".to_owned(),
        ] {
            assert_eq!(
                UploadSessionId::from_staged_file_name(&other),
                None,
                "{other}"
            );
        }
    }

    #[test]
    fn declared_sizes_stay_within_the_upload_limit() {
        assert_eq!(
            UploadFileSize::try_new(UploadFileBytes::SIZE_BYTES_MAX_U64).map(UploadFileSize::bytes),
            Ok(UploadFileBytes::SIZE_BYTES_MAX_U64)
        );
        assert!(UploadFileSize::try_new(UploadFileBytes::SIZE_BYTES_MAX_U64 + 1).is_err());
    }

    #[test]
    fn chunks_are_nonempty_and_bounded() {
        assert_eq!(
            UploadChunkBytes::try_new(Vec::new()),
            Err(UploadChunkBytesError::Empty)
        );
        assert!(UploadChunkBytes::try_new(vec![0; UploadChunkBytes::SIZE_BYTES_MAX]).is_ok());
        assert_eq!(
            UploadChunkBytes::try_new(vec![0; UploadChunkBytes::SIZE_BYTES_MAX + 1]),
            Err(UploadChunkBytesError::TooLarge {
                max_size: UploadChunkBytes::SIZE_BYTES_MAX_U64
            })
        );
    }
}
