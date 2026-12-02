use mimux_models::{UploadFileName, UploadFileNameError};
use thiserror::Error;

use super::constraints::UploadFileConstraints;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct UploadSelection {
    file_name: UploadFileName,
    size_bytes: u64,
}

impl UploadSelection {
    pub(super) fn validate(
        file_name: impl Into<String>,
        size_bytes: u64,
        constraints: &UploadFileConstraints,
    ) -> Result<Self, UploadSelectionError> {
        let file_name = UploadFileName::try_new(file_name.into())?;
        if size_bytes > constraints.size_bytes_max() {
            return Err(UploadSelectionError::TooLarge {
                size_bytes,
                size_bytes_max: constraints.size_bytes_max(),
            });
        }

        Ok(Self {
            file_name,
            size_bytes,
        })
    }

    /// The same file under its name numbered as the server numbers a repeat, such as
    /// `IMG (1).JPG`.
    pub(super) fn numbered(&self, number: u16) -> Result<Self, UploadFileNameError> {
        Ok(Self {
            file_name: UploadFileName::try_new(self.file_name.numbered(number))?,
            size_bytes: self.size_bytes,
        })
    }

    pub(super) fn file_name(&self) -> &str {
        self.file_name.as_str()
    }

    pub(super) const fn size_bytes(&self) -> u64 {
        self.size_bytes
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub(super) enum UploadSelectionError {
    #[error(transparent)]
    FileName(#[from] UploadFileNameError),
    #[error("the upload has {size_bytes} bytes; the maximum is {size_bytes_max}")]
    TooLarge {
        size_bytes: u64,
        size_bytes_max: u64,
    },
}

#[cfg(test)]
mod tests {
    use mimux_wire::pb::GetUploadFileConstraintsResponse;

    use super::*;

    fn constraints() -> UploadFileConstraints {
        UploadFileConstraints::try_from(GetUploadFileConstraintsResponse {
            size_bytes_max: 1024,
        })
        .unwrap()
    }

    #[test]
    fn selection_validates_a_safe_name_and_size_before_upload() {
        let selection = UploadSelection::validate("video.MOV", 1024, &constraints()).unwrap();

        assert_eq!(selection.file_name(), "video.MOV");
        assert_eq!(selection.size_bytes(), 1024);
        assert_eq!(
            UploadSelection::validate("notes.md", 1025, &constraints()),
            Err(UploadSelectionError::TooLarge {
                size_bytes: 1025,
                size_bytes_max: 1024,
            }),
        );
    }

    #[test]
    fn selection_rejects_unsafe_file_names() {
        assert_eq!(
            UploadSelection::validate("../notes.md", 12, &constraints()),
            Err(UploadSelectionError::FileName(
                UploadFileNameError::Invalid {
                    file_name: "../notes.md".into(),
                }
            )),
        );
    }
}
