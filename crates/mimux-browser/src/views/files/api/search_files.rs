use mimux_client::{MimuxClient, request};
use mimux_models::{FileSearchQuery, ProfileId, ProjectId};
use mimux_wire::pb::{self, HomeDirectory, SearchFilesRequest, search_files_request};

use super::list_directory::DirectoryTarget;
use crate::shared::grpc::RequestError;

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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::files) enum SearchFileEntryKind {
    Directory,
    File,
    SymlinkDirectory,
    SymlinkFile,
    Other,
}

impl SearchFileEntryKind {
    pub(in crate::views::files) const fn is_dir_like(self) -> bool {
        matches!(self, Self::Directory | Self::SymlinkDirectory)
    }

    pub(in crate::views::files) const fn is_openable(self) -> bool {
        !matches!(self, Self::Other)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::files) struct SearchFileEntry {
    pub(in crate::views::files) path: String,
    pub(in crate::views::files) root_path: String,
    pub(in crate::views::files) relative_path: String,
    pub(in crate::views::files) project_id: Option<ProjectId>,
    pub(in crate::views::files) name: String,
    pub(in crate::views::files) kind: SearchFileEntryKind,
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
    let entries = response
        .entries
        .into_iter()
        .map(decode_entry)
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

fn decode_entry(entry: pb::SearchFileEntry) -> Option<SearchFileEntry> {
    let kind = match pb::FileEntryKind::try_from(entry.kind).ok()? {
        pb::FileEntryKind::Unspecified => return None,
        pb::FileEntryKind::Directory => SearchFileEntryKind::Directory,
        pb::FileEntryKind::File => SearchFileEntryKind::File,
        pb::FileEntryKind::SymlinkDirectory => SearchFileEntryKind::SymlinkDirectory,
        pb::FileEntryKind::SymlinkFile => SearchFileEntryKind::SymlinkFile,
        pb::FileEntryKind::Other => SearchFileEntryKind::Other,
    };
    let project_id = entry.project_id.map(ProjectId::try_new).transpose().ok()?;
    Some(SearchFileEntry {
        path: entry.path,
        root_path: entry.root_path,
        relative_path: entry.relative_path,
        project_id,
        name: entry.name,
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
    fn derives_relative_parent_location() {
        let entry = SearchFileEntry {
            path: "/work/src/main.rs".to_owned(),
            root_path: "/work".to_owned(),
            relative_path: "src/main.rs".to_owned(),
            project_id: None,
            name: "main.rs".to_owned(),
            kind: SearchFileEntryKind::File,
        };

        assert_eq!(entry.relative_location(), "src");
    }
}
