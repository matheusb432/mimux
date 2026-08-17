use mimux_models::{ProjectMuxSessionName, ProjectName, UploadFileBytes, UploadFileName};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors returned by directory-listing endpoints.
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum ListFilesApiError {
    #[error("the path must be absolute: {path}")]
    PathMustBeAbsolute { path: String },
    #[error("the path is not a directory: {path}")]
    NotDirectory { path: String },
    #[error("the path does not exist: {path}")]
    NotFound { path: String },
    #[error("permission denied for the path: {path}")]
    AccessDenied { path: String },
    #[error("the active profile file filter is unavailable")]
    FilterUnavailable,
    #[error("the file service is busy")]
    Busy,
    #[error("unexpected failure while listing files")]
    Unexpected,
}

/// Errors returned by file-reading endpoints.
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum ReadFileApiError {
    #[error("the file path is missing")]
    MissingPath,
    #[error("the path must be absolute: {path}")]
    PathMustBeAbsolute { path: String },
    #[error("the path is not a file: {path}")]
    NotFile { path: String },
    #[error("the path does not exist: {path}")]
    NotFound { path: String },
    #[error("permission denied for the path: {path}")]
    AccessDenied { path: String },
    #[error("the file is too large to preview: {path} ({size} bytes)")]
    TooLarge { path: String, size: u64 },
    #[error("the file service is busy")]
    Busy,
    #[error("unexpected failure while reading a file")]
    Unexpected,
}

/// Errors returned by the file-upload endpoint.
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum UploadFileApiError {
    #[error("the destination path is missing")]
    MissingPath,
    #[error("the multipart request does not contain a file")]
    MissingFile,
    #[error("the multipart file does not have a filename")]
    MissingFileName,
    #[error("the multipart request is invalid")]
    InvalidMultipart,
    #[error("the destination path must be absolute: {path}")]
    PathMustBeAbsolute { path: String },
    #[error("the upload filename is invalid: {file_name}")]
    InvalidFileName { file_name: String },
    #[error("the upload filename extension is not allowed")]
    ExtensionNotAllowed { extension: Option<String> },
    #[error("the destination is not a directory: {path}")]
    NotDirectory { path: String },
    #[error("the destination does not exist: {path}")]
    NotFound { path: String },
    #[error("the destination cannot be written: {path}")]
    AccessDenied { path: String },
    #[error("the destination file already exists: {path}")]
    AlreadyExists { path: String },
    #[error("the upload exceeds the {max_size}-byte limit")]
    TooLarge { max_size: u64 },
    #[error("the file service is busy")]
    Busy,
    #[error("unexpected failure while uploading a file")]
    Unexpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct UploadFileConstraintsDto {
    pub extensions_allowed: Vec<String>,
    pub size_bytes_max: u64,
}

#[derive(Debug)]
pub struct UploadFileRequest {
    file_name: UploadFileName,
    file_bytes: UploadFileBytes,
}

impl UploadFileRequest {
    #[must_use]
    pub fn new(file_name: UploadFileName, file_bytes: UploadFileBytes) -> Self {
        Self {
            file_name,
            file_bytes,
        }
    }

    #[must_use]
    pub fn into_parts(self) -> (UploadFileName, UploadFileBytes) {
        (self.file_name, self.file_bytes)
    }
}

impl utoipa::PartialSchema for UploadFileRequest {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        use utoipa::openapi::schema::{KnownFormat, Object, SchemaFormat, Type};

        Object::builder()
            .schema_type(Type::Object)
            .property(
                "file",
                Object::builder()
                    .schema_type(Type::String)
                    .format(Some(SchemaFormat::KnownFormat(KnownFormat::Binary))),
            )
            .required("file")
            .into()
    }
}

impl utoipa::ToSchema for UploadFileRequest {}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct UploadedFileDto {
    pub path: String,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub enum FileEntryKindDto {
    Dir,
    File,
    SymlinkDir,
    SymlinkFile,
    Other,
}

impl FileEntryKindDto {
    #[must_use]
    pub fn is_dir_like(self) -> bool {
        matches!(self, Self::Dir | Self::SymlinkDir)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct FileEntryDto {
    pub name: String,
    pub kind: FileEntryKindDto,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub modified: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct ProfileFileFilterRootDto {
    pub project_name: ProjectName,
    pub path: String,
    pub project_mux_session_name: ProjectMuxSessionName,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "kind")]
pub enum FileListingDto {
    ProfileFilter {
        roots: Vec<ProfileFileFilterRootDto>,
    },
    Directory {
        path: String,
        parent: Option<String>,
        filter_root: Option<ProfileFileFilterRootDto>,
        entries: Vec<FileEntryDto>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_name(value: &str) -> ProjectName {
        ProjectName::try_new(value).unwrap()
    }

    fn project_mux_session_name(value: &str) -> ProjectMuxSessionName {
        ProjectMuxSessionName::try_new(value).unwrap()
    }

    #[test]
    fn file_api_errors_use_stable_codes_and_semantic_details() {
        let listing = ListFilesApiError::NotDirectory {
            path: "/srv/work/README.md".into(),
        };
        assert_eq!(
            serde_json::to_string(&listing).unwrap(),
            r#"{"code":"not_directory","details":{"path":"/srv/work/README.md"}}"#,
        );
        assert_eq!(
            serde_json::from_str::<ListFilesApiError>(
                r#"{"code":"not_directory","details":{"path":"/srv/work/README.md"}}"#,
            )
            .unwrap(),
            listing,
        );
        assert_eq!(
            serde_json::to_string(&ListFilesApiError::FilterUnavailable).unwrap(),
            r#"{"code":"filter_unavailable"}"#,
        );

        let read = ReadFileApiError::TooLarge {
            path: "/srv/work/archive.bin".into(),
            size: 104_857_601,
        };
        assert_eq!(
            serde_json::to_string(&read).unwrap(),
            r#"{"code":"too_large","details":{"path":"/srv/work/archive.bin","size":104857601}}"#,
        );
        assert_eq!(
            serde_json::to_string(&ReadFileApiError::Busy).unwrap(),
            r#"{"code":"busy"}"#,
        );

        assert_eq!(
            serde_json::to_string(&UploadFileApiError::ExtensionNotAllowed {
                extension: Some("exe".into()),
            })
            .unwrap(),
            r#"{"code":"extension_not_allowed","details":{"extension":"exe"}}"#,
        );
    }

    #[test]
    fn upload_file_constraints_use_canonical_extensions_and_explicit_byte_units() {
        let constraints = UploadFileConstraintsDto {
            extensions_allowed: vec!["txt".into(), "md".into()],
            size_bytes_max: 104_857_600,
        };

        assert_eq!(
            serde_json::to_string(&constraints).unwrap(),
            r#"{"extensions_allowed":["txt","md"],"size_bytes_max":104857600}"#,
        );
        assert_eq!(
            serde_json::from_str::<UploadFileConstraintsDto>(
                r#"{"extensions_allowed":["txt","md"],"size_bytes_max":104857600}"#,
            )
            .unwrap(),
            constraints,
        );
    }

    #[test]
    fn profile_filter_listing_serializes_the_tagged_json_contract() {
        let listing = FileListingDto::ProfileFilter {
            roots: vec![ProfileFileFilterRootDto {
                project_name: project_name("work"),
                path: "/srv/work".into(),
                project_mux_session_name: project_mux_session_name("wrk"),
            }],
        };

        let json = serde_json::to_string(&listing).unwrap();

        assert_eq!(
            json,
            r#"{"kind":"ProfileFilter","roots":[{"project_name":"work","path":"/srv/work","project_mux_session_name":"wrk"}]}"#
        );
        assert_eq!(
            serde_json::from_str::<FileListingDto>(&json).unwrap(),
            listing
        );
    }

    #[test]
    fn directory_listing_serializes_the_tagged_json_contract() {
        let listing = FileListingDto::Directory {
            path: "/srv/work/src".into(),
            parent: Some("/srv/work".into()),
            filter_root: Some(ProfileFileFilterRootDto {
                project_name: project_name("work"),
                path: "/srv/work".into(),
                project_mux_session_name: project_mux_session_name("wrk"),
            }),
            entries: Vec::new(),
        };

        assert_eq!(
            serde_json::to_string(&listing).unwrap(),
            r#"{"kind":"Directory","path":"/srv/work/src","parent":"/srv/work","filter_root":{"project_name":"work","path":"/srv/work","project_mux_session_name":"wrk"},"entries":[]}"#
        );
    }

    #[test]
    fn profile_file_filter_root_deserialization_validates_project_values() {
        assert!(
            serde_json::from_str::<ProfileFileFilterRootDto>(
                r#"{"project_name":"project","path":"/srv/work","project_mux_session_name":"wrk"}"#,
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<ProfileFileFilterRootDto>(
                r#"{"project_name":"work","path":"/srv/work","project_mux_session_name":"Work Session"}"#,
            )
            .is_err()
        );
    }

    #[test]
    fn directory_listing_defaults_omitted_entry_metadata_to_none() {
        let listing: FileListingDto = serde_json::from_str(
            r#"{"kind":"Directory","path":"/home/u","parent":null,"filter_root":null,"entries":[{"name":"notes","kind":"File"}]}"#,
        )
        .unwrap();

        let FileListingDto::Directory { entries, .. } = listing else {
            panic!("expected directory listing");
        };
        assert_eq!(entries[0].size, None);
        assert_eq!(entries[0].modified, None);
    }

    #[test]
    fn file_entry_kind_dto_serializes_every_contract_tag() {
        let cases = [
            (FileEntryKindDto::Dir, r#""Dir""#),
            (FileEntryKindDto::File, r#""File""#),
            (FileEntryKindDto::SymlinkDir, r#""SymlinkDir""#),
            (FileEntryKindDto::SymlinkFile, r#""SymlinkFile""#),
            (FileEntryKindDto::Other, r#""Other""#),
        ];

        for (kind, expected) in cases {
            assert_eq!(serde_json::to_string(&kind).unwrap(), expected);
        }
    }

    #[test]
    fn file_entry_kind_dto_dir_likeness_drives_navigation() {
        assert!(FileEntryKindDto::Dir.is_dir_like());
        assert!(FileEntryKindDto::SymlinkDir.is_dir_like());
        assert!(!FileEntryKindDto::File.is_dir_like());
        assert!(!FileEntryKindDto::SymlinkFile.is_dir_like());
        assert!(!FileEntryKindDto::Other.is_dir_like());
    }
}
