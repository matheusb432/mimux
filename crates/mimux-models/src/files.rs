use std::{
    fmt::{self, Debug, Formatter},
    path::{Path, PathBuf},
};

use thiserror::Error;

const UPLOAD_FILE_NAME_BYTES_MAX: usize = 255;

#[derive(Debug, Eq, PartialEq)]
pub struct UploadDirectoryPath(PathBuf);

impl UploadDirectoryPath {
    pub fn try_new(path: impl Into<PathBuf>) -> Result<Self, UploadDirectoryPathError> {
        let path = path.into();
        let is_linux_absolute = path.as_os_str().as_encoded_bytes().starts_with(b"/");
        if !path.is_absolute() && !is_linux_absolute {
            return Err(UploadDirectoryPathError { path });
        }

        Ok(Self(path))
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
#[error("upload destination path must be absolute: {}", path.display())]
pub struct UploadDirectoryPathError {
    path: PathBuf,
}

impl UploadDirectoryPathError {
    #[must_use]
    pub fn into_path(self) -> PathBuf {
        self.path
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadFileName(String);

impl UploadFileName {
    pub const EXTENSIONS_ALLOWED: &'static [&'static str] = &[
        "txt", "md", "pdf", "png", "jpg", "jpeg", "webp", "zip", "tar", "gz", "gzip", "tgz", "rs",
        "toml", "json", "yaml", "yml",
    ];

    pub fn try_new(file_name: impl Into<String>) -> Result<Self, UploadFileNameError> {
        let file_name = file_name.into();
        validate_upload_file_name(&file_name)?;
        validate_upload_file_extension(&file_name)?;

        Ok(Self(file_name))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum UploadFileNameError {
    #[error("the upload filename is invalid: {file_name}")]
    Invalid { file_name: String },
    #[error("the upload filename extension is not allowed")]
    ExtensionNotAllowed { extension: Option<String> },
}

#[derive(Eq, PartialEq)]
pub struct UploadFileBytes(Vec<u8>);

impl UploadFileBytes {
    pub const SIZE_BYTES_MAX: usize = 100 * 1024 * 1024;
    pub const SIZE_BYTES_MAX_U64: u64 = Self::SIZE_BYTES_MAX as u64;

    pub fn try_new(bytes: Vec<u8>) -> Result<Self, UploadFileBytesError> {
        validate_upload_file_size(bytes.len())?;
        Ok(Self(bytes))
    }

    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }

    #[must_use]
    pub fn size_bytes_u64(&self) -> u64 {
        u64::try_from(self.0.len()).unwrap_or(Self::SIZE_BYTES_MAX_U64)
    }
}

impl Debug for UploadFileBytes {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UploadFileBytes")
            .field("size_bytes", &self.0.len())
            .finish()
    }
}

impl TryFrom<Vec<u8>> for UploadFileBytes {
    type Error = UploadFileBytesError;

    fn try_from(bytes: Vec<u8>) -> Result<Self, Self::Error> {
        Self::try_new(bytes)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("the upload exceeds the {max_size}-byte limit")]
pub struct UploadFileBytesError {
    pub max_size: u64,
}

#[derive(Debug, Default)]
pub struct UploadFileBytesBuilder {
    bytes: Vec<u8>,
}

impl UploadFileBytesBuilder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn try_extend_from_slice(&mut self, bytes: &[u8]) -> Result<(), UploadFileBytesError> {
        if bytes.len() > UploadFileBytes::SIZE_BYTES_MAX.saturating_sub(self.bytes.len()) {
            return Err(upload_file_bytes_error());
        }

        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    #[must_use]
    pub fn finish(self) -> UploadFileBytes {
        UploadFileBytes(self.bytes)
    }
}

fn validate_upload_file_name(file_name: &str) -> Result<(), UploadFileNameError> {
    let is_invalid = file_name.is_empty()
        || matches!(file_name, "." | "..")
        || file_name.len() > UPLOAD_FILE_NAME_BYTES_MAX
        || file_name
            .chars()
            .any(|character| character.is_control() || matches!(character, '/' | '\\'));
    if is_invalid {
        return Err(UploadFileNameError::Invalid {
            file_name: file_name.to_owned(),
        });
    }

    Ok(())
}

fn validate_upload_file_extension(file_name: &str) -> Result<(), UploadFileNameError> {
    let extension = Path::new(file_name)
        .extension()
        .and_then(|extension| extension.to_str());
    if extension.is_some_and(|extension| {
        UploadFileName::EXTENSIONS_ALLOWED
            .iter()
            .any(|allowed| extension.eq_ignore_ascii_case(allowed))
    }) {
        return Ok(());
    }

    Err(UploadFileNameError::ExtensionNotAllowed {
        extension: extension.map(str::to_owned),
    })
}

fn validate_upload_file_size(size: usize) -> Result<(), UploadFileBytesError> {
    if size > UploadFileBytes::SIZE_BYTES_MAX {
        return Err(upload_file_bytes_error());
    }

    Ok(())
}

const fn upload_file_bytes_error() -> UploadFileBytesError {
    UploadFileBytesError {
        max_size: UploadFileBytes::SIZE_BYTES_MAX_U64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_directory_requires_an_absolute_path() {
        assert_eq!(
            UploadDirectoryPath::try_new("/srv/uploads")
                .unwrap()
                .as_path(),
            Path::new("/srv/uploads"),
        );
        assert_eq!(
            UploadDirectoryPath::try_new("srv/uploads"),
            Err(UploadDirectoryPathError {
                path: PathBuf::from("srv/uploads"),
            }),
        );
    }

    #[test]
    fn upload_filename_accepts_every_configured_extension_case_insensitively() {
        for extension in UploadFileName::EXTENSIONS_ALLOWED {
            assert!(UploadFileName::try_new(format!("upload.{extension}")).is_ok());
            assert!(
                UploadFileName::try_new(format!("upload.{}", extension.to_ascii_uppercase()))
                    .is_ok()
            );
        }
        assert!(UploadFileName::try_new("archive.tar.gz").is_ok());
    }

    #[test]
    fn upload_filename_exposes_the_enforced_extensions() {
        assert_eq!(
            UploadFileName::EXTENSIONS_ALLOWED,
            &[
                "txt", "md", "pdf", "png", "jpg", "jpeg", "webp", "zip", "tar", "gz", "gzip",
                "tgz", "rs", "toml", "json", "yaml", "yml",
            ],
        );
    }

    #[test]
    fn upload_filename_rejects_unlisted_and_extensionless_names() {
        for file_name in ["script.sh", "Makefile", ".env", "notes."] {
            assert!(matches!(
                UploadFileName::try_new(file_name),
                Err(UploadFileNameError::ExtensionNotAllowed { .. })
            ));
        }
    }

    #[test]
    fn upload_filename_preserves_unicode_and_spaces_but_rejects_unsafe_components() {
        assert!(UploadFileName::try_new("relatorio final.rs").is_ok());
        assert!(UploadFileName::try_new("anota\u{e7}\u{f5}es-voc\u{ea}.md").is_ok());

        for file_name in [
            "",
            ".",
            "..",
            "../escape.rs",
            "dir/file.rs",
            "dir\\file.rs",
            "bad\n.rs",
        ] {
            assert_eq!(
                UploadFileName::try_new(file_name),
                Err(UploadFileNameError::Invalid {
                    file_name: file_name.to_owned(),
                })
            );
        }
        assert!(matches!(
            UploadFileName::try_new(format!("{}.rs", "a".repeat(253))),
            Err(UploadFileNameError::Invalid { .. })
        ));
    }

    #[test]
    fn upload_size_accepts_the_limit_and_rejects_one_byte_more() {
        assert_eq!(
            validate_upload_file_size(UploadFileBytes::SIZE_BYTES_MAX),
            Ok(())
        );
        assert_eq!(
            validate_upload_file_size(UploadFileBytes::SIZE_BYTES_MAX + 1),
            Err(upload_file_bytes_error())
        );
    }

    #[test]
    fn upload_bytes_builder_finishes_as_validated_bytes() {
        let mut builder = UploadFileBytesBuilder::new();
        builder.try_extend_from_slice(b"opaque ").unwrap();
        builder.try_extend_from_slice(b"bytes").unwrap();

        let bytes = builder.finish();

        assert_eq!(bytes.as_slice(), b"opaque bytes");
        assert_eq!(bytes.size_bytes_u64(), 12);
    }
}
