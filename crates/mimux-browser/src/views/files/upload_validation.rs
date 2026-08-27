use mimux_models::{UploadFileName, UploadFileNameError};

use super::api::get_upload_file_constraints::UploadFileConstraints;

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
        let file_name = UploadFileName::try_new(file_name).map_err(UploadSelectionError::from)?;
        let extension = file_name
            .as_str()
            .rsplit_once('.')
            .map(|(_, extension)| extension)
            .filter(|extension| !extension.is_empty());
        if !extension.is_some_and(|extension| constraints.allows_extension(extension)) {
            return Err(UploadSelectionError::ExtensionNotAllowed {
                extension: extension.map(str::to_owned),
            });
        }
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

    pub(super) fn file_name(&self) -> &str {
        self.file_name.as_str()
    }

    pub(super) const fn size_bytes(&self) -> u64 {
        self.size_bytes
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum UploadSelectionError {
    InvalidFileName {
        file_name: String,
    },
    ExtensionNotAllowed {
        extension: Option<String>,
    },
    TooLarge {
        size_bytes: u64,
        size_bytes_max: u64,
    },
}

impl From<UploadFileNameError> for UploadSelectionError {
    fn from(error: UploadFileNameError) -> Self {
        match error {
            UploadFileNameError::Invalid { file_name } => Self::InvalidFileName { file_name },
            UploadFileNameError::ExtensionNotAllowed { extension } => {
                Self::ExtensionNotAllowed { extension }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_wire::v1::GetUploadFileConstraintsResponse;

    use super::*;

    fn constraints() -> UploadFileConstraints {
        UploadFileConstraints::try_from(GetUploadFileConstraintsResponse {
            extensions_allowed: vec!["txt".into(), "md".into()],
            size_bytes_max: 1024,
        })
        .unwrap()
    }

    #[test]
    fn selection_validates_name_extension_and_size_before_upload() {
        let selection = UploadSelection::validate("notes.MD", 1024, &constraints()).unwrap();

        assert_eq!(selection.file_name(), "notes.MD");
        assert_eq!(selection.size_bytes(), 1024);
        assert_eq!(
            UploadSelection::validate("notes.exe", 12, &constraints()),
            Err(UploadSelectionError::ExtensionNotAllowed {
                extension: Some("exe".into()),
            }),
        );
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
            Err(UploadSelectionError::InvalidFileName {
                file_name: "../notes.md".into(),
            }),
        );
    }
}
