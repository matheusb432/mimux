use mimux_client::{MimuxClient, request};
use mimux_models::{FileSearchQuery, ProfileId, ProjectId};
use mimux_wire::pb::{self, HomeDirectory, SearchFilesRequest, search_files_request};

use super::list_directory::{DirectoryTarget, FileEntryKind};
use crate::shared::{grpc::RequestError, ui::file_system_browser::join_directory_path};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::files) enum SearchFilesTarget {
    Profile(ProfileId),
    Directory(DirectoryTarget),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::files) struct SearchFilesQuery {
    pub(in crate::views::files) target: SearchFilesTarget,
    pub(in crate::views::files) query: FileSearchQuery,
    pub(in crate::views::files) generation: u64,
    pub(in crate::views::files) folder_only: bool,
    pub(in crate::views::files) show_hidden_files: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::files) struct SearchFileEntry {
    pub(in crate::views::files) path: String,
    pub(in crate::views::files) root_path: String,
    pub(in crate::views::files) relative_path: String,
    pub(in crate::views::files) project_id: Option<ProjectId>,
    pub(in crate::views::files) name: String,
    pub(in crate::views::files) kind: FileEntryKind,
}

impl SearchFileEntry {
    pub(in crate::views::files) fn relative_location(&self) -> String {
        self.relative_path
            .strip_suffix(&self.name)
            .map(|parent| parent.trim_end_matches(['/', '\\']))
            .filter(|parent| !parent.is_empty())
            .unwrap_or(".")
            .to_owned()
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(in crate::views::files) enum SearchFilesIncompleteReason {
    DepthLimit,
    EntryLimit,
    ResultLimit,
    TimeLimit,
    LocationUnavailable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::files) struct SearchFilesResult {
    pub(in crate::views::files) entries: Vec<SearchFileEntry>,
    pub(in crate::views::files) incomplete_reasons: Vec<SearchFilesIncompleteReason>,
}

pub(in crate::views::files) async fn search_files(
    query: SearchFilesQuery,
) -> Result<SearchFilesResult, RequestError> {
    let target = encode_target(query.target);
    let response = leptos::prelude::expect_context::<MimuxClient>()
        .files()
        .search_files(request(SearchFilesRequest {
            query: query.query.into_inner(),
            folder_only: query.folder_only,
            show_hidden_files: query.show_hidden_files,
            target: Some(target),
        }))
        .await?
        .into_inner();
    decode_result(response)
}

fn encode_target(target: SearchFilesTarget) -> search_files_request::Target {
    match target {
        SearchFilesTarget::Profile(profile_id) => {
            search_files_request::Target::ProfileId(*profile_id.as_ref())
        }
        SearchFilesTarget::Directory(DirectoryTarget::Home) => {
            search_files_request::Target::Home(HomeDirectory {})
        }
        SearchFilesTarget::Directory(
            DirectoryTarget::AbsolutePath(path) | DirectoryTarget::ProjectUploads { path, .. },
        ) => search_files_request::Target::AbsolutePath(path),
        SearchFilesTarget::Directory(DirectoryTarget::Project { project_id, path }) => {
            search_files_request::Target::Project(pb::ProjectDirectory {
                project_id: project_id.into_inner(),
                path,
            })
        }
    }
}

fn decode_result(response: pb::SearchFilesResponse) -> Result<SearchFilesResult, RequestError> {
    let roots = response
        .roots
        .into_iter()
        .map(|root| {
            let project_id = root.project_id.map(ProjectId::try_new).transpose().ok()?;
            Some((root.path, project_id))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(RequestError::invalid_response)?;
    let entries = response
        .entries
        .into_iter()
        .map(|entry| decode_entry(&roots, entry))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(RequestError::invalid_response)?;
    let incomplete_reasons = response
        .incomplete_reasons
        .into_iter()
        .map(decode_incomplete_reason)
        .collect::<Option<Vec<_>>>()
        .ok_or_else(RequestError::invalid_response)?;
    Ok(SearchFilesResult {
        entries,
        incomplete_reasons,
    })
}

fn decode_entry(
    roots: &[(String, Option<ProjectId>)],
    entry: pb::SearchFileEntry,
) -> Option<SearchFileEntry> {
    let kind = FileEntryKind::decode(entry.kind)?;
    let (root_path, project_id) = roots.get(usize::try_from(entry.root_index).ok()?)?;
    let name = entry
        .relative_path
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty())?
        .to_owned();
    Some(SearchFileEntry {
        path: join_directory_path(root_path, &entry.relative_path),
        root_path: root_path.clone(),
        relative_path: entry.relative_path,
        project_id: project_id.clone(),
        name,
        kind,
    })
}

fn decode_incomplete_reason(value: i32) -> Option<SearchFilesIncompleteReason> {
    match pb::SearchFilesIncompleteReason::try_from(value).ok()? {
        pb::SearchFilesIncompleteReason::Unspecified => None,
        pb::SearchFilesIncompleteReason::DepthLimit => {
            Some(SearchFilesIncompleteReason::DepthLimit)
        }
        pb::SearchFilesIncompleteReason::EntryLimit => {
            Some(SearchFilesIncompleteReason::EntryLimit)
        }
        pb::SearchFilesIncompleteReason::ResultLimit => {
            Some(SearchFilesIncompleteReason::ResultLimit)
        }
        pb::SearchFilesIncompleteReason::TimeLimit => Some(SearchFilesIncompleteReason::TimeLimit),
        pb::SearchFilesIncompleteReason::LocationUnavailable => {
            Some(SearchFilesIncompleteReason::LocationUnavailable)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_derive_paths_and_names_from_their_shared_root() {
        let result = decode_result(pb::SearchFilesResponse {
            roots: vec![
                pb::SearchFileRoot {
                    path: "/work/".to_owned(),
                    project_id: Some("WORK".to_owned()),
                },
                pb::SearchFileRoot {
                    path: "/".to_owned(),
                    project_id: None,
                },
            ],
            entries: vec![
                pb::SearchFileEntry {
                    root_index: 0,
                    relative_path: "src/main.rs".to_owned(),
                    kind: pb::FileEntryKind::File.into(),
                },
                pb::SearchFileEntry {
                    root_index: 1,
                    relative_path: "etc".to_owned(),
                    kind: pb::FileEntryKind::Directory.into(),
                },
            ],
            incomplete_reasons: Vec::new(),
        })
        .unwrap();

        assert_eq!(
            result.entries,
            [
                SearchFileEntry {
                    path: "/work/src/main.rs".to_owned(),
                    root_path: "/work/".to_owned(),
                    relative_path: "src/main.rs".to_owned(),
                    project_id: Some(ProjectId::try_new("WORK".to_owned()).unwrap()),
                    name: "main.rs".to_owned(),
                    kind: FileEntryKind::File,
                },
                SearchFileEntry {
                    path: "/etc".to_owned(),
                    root_path: "/".to_owned(),
                    relative_path: "etc".to_owned(),
                    project_id: None,
                    name: "etc".to_owned(),
                    kind: FileEntryKind::Directory,
                },
            ]
        );
    }

    #[test]
    fn entries_naming_a_missing_root_are_invalid() {
        let response = pb::SearchFilesResponse {
            entries: vec![pb::SearchFileEntry {
                root_index: 1,
                relative_path: "a".to_owned(),
                kind: pb::FileEntryKind::File.into(),
            }],
            ..pb::SearchFilesResponse::default()
        };

        assert!(decode_result(response).is_err());
    }

    #[test]
    fn derives_relative_parent_location() {
        let entry = SearchFileEntry {
            path: "/work/src/main.rs".to_owned(),
            root_path: "/work".to_owned(),
            relative_path: "src/main.rs".to_owned(),
            project_id: None,
            name: "main.rs".to_owned(),
            kind: FileEntryKind::File,
        };

        assert_eq!(entry.relative_location(), "src");
    }
}
