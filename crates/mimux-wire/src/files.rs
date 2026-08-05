use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FileEntryDto {
    pub name: String,
    pub kind: FileEntryKindDto,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub modified: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FileAccessRootDto {
    pub label: String,
    pub path: String,
    pub project_session_name: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FileListingV1Dto {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<FileEntryDto>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileListingV2Dto {
    ProfileRoot {
        roots: Vec<FileAccessRootDto>,
    },
    Directory {
        path: String,
        parent: Option<String>,
        root: Option<FileAccessRootDto>,
        entries: Vec<FileEntryDto>,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FileErrorDto {
    pub error: String,
    pub path: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v1_directory_listing_serializes_the_untagged_json_contract() {
        let listing = FileListingV1Dto {
            path: "/srv/work".into(),
            parent: None,
            entries: Vec::new(),
        };

        assert_eq!(
            serde_json::to_string(&listing).unwrap(),
            r#"{"path":"/srv/work","parent":null,"entries":[]}"#
        );
    }

    #[test]
    fn v2_profile_root_listing_serializes_the_tagged_json_contract() {
        let listing = FileListingV2Dto::ProfileRoot {
            roots: vec![FileAccessRootDto {
                label: "work".into(),
                path: "/srv/work".into(),
                project_session_name: Some("wrk".into()),
            }],
        };

        assert_eq!(
            serde_json::to_string(&listing).unwrap(),
            r#"{"kind":"profile_root","roots":[{"label":"work","path":"/srv/work","project_session_name":"wrk"}]}"#
        );
    }

    #[test]
    fn v2_directory_listing_serializes_the_tagged_json_contract() {
        let listing = FileListingV2Dto::Directory {
            path: "/srv/work/src".into(),
            parent: Some("/srv/work".into()),
            root: Some(FileAccessRootDto {
                label: "work".into(),
                path: "/srv/work".into(),
                project_session_name: Some("wrk".into()),
            }),
            entries: Vec::new(),
        };

        assert_eq!(
            serde_json::to_string(&listing).unwrap(),
            r#"{"kind":"directory","path":"/srv/work/src","parent":"/srv/work","root":{"label":"work","path":"/srv/work","project_session_name":"wrk"},"entries":[]}"#
        );
    }

    #[test]
    fn v2_directory_listing_defaults_omitted_entry_metadata_to_none() {
        let listing: FileListingV2Dto = serde_json::from_str(
            r#"{"kind":"directory","path":"/home/u","parent":null,"root":null,"entries":[{"name":"notes","kind":"file"}]}"#,
        )
        .unwrap();

        let FileListingV2Dto::Directory { entries, .. } = listing else {
            panic!("expected directory listing");
        };
        assert_eq!(entries[0].size, None);
        assert_eq!(entries[0].modified, None);
    }

    #[test]
    fn file_entry_kind_dto_serializes_every_contract_tag() {
        let cases = [
            (FileEntryKindDto::Dir, r#""dir""#),
            (FileEntryKindDto::File, r#""file""#),
            (FileEntryKindDto::SymlinkDir, r#""symlink_dir""#),
            (FileEntryKindDto::SymlinkFile, r#""symlink_file""#),
            (FileEntryKindDto::Other, r#""other""#),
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

    #[test]
    fn file_error_dto_round_trips() {
        let error = FileErrorDto {
            error: "not a directory".into(),
            path: "/etc/hosts".into(),
        };

        let json = serde_json::to_string(&error).unwrap();
        assert_eq!(json, r#"{"error":"not a directory","path":"/etc/hosts"}"#);
        let round_trip: FileErrorDto = serde_json::from_str(&json).unwrap();
        assert_eq!(round_trip, error);
    }
}
