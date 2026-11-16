use mimux_client::{MimuxClient, host_request};
use mimux_models::HostSession;
use mimux_wire::pb::{self, ListDirectoryRequest, list_directory_request};

use super::super::terminal_model::terminal_path::TerminalFolderEntry;
use crate::shared::grpc::RequestError;

/// The server's largest listing page.
const FOLDER_PAGE_ENTRIES_MAX: u32 = 500;
/// Bounds the pages one folder reads, so a huge folder shows its first entries.
const FOLDER_PAGES_MAX: usize = 4;

/// A folder's subfolders and the files its session's quick-read policy shows, folders first.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::views::terminal) struct TerminalFolderListing {
    pub entries: Vec<TerminalFolderEntry>,
    /// Whether entries past [`FOLDER_PAGES_MAX`] pages were left out.
    pub truncated: bool,
}

/// Lists `folder` on `session`'s machine under the session's quick-read policy.
pub(in crate::views::terminal) async fn list_terminal_folder(
    client: &MimuxClient,
    session: &HostSession,
    folder: &str,
) -> Result<TerminalFolderListing, RequestError> {
    let session = client.gateway_machine().relative_session(session);
    let target = list_directory_request::Target::TerminalSession(pb::TerminalSessionDirectory {
        session_name: session.name().to_string(),
        host: session.host().map(ToString::to_string),
        path: folder.to_owned(),
    });
    let mut listing = TerminalFolderListing::default();
    let mut page_token = None;
    for _ in 0..FOLDER_PAGES_MAX {
        let directory = client
            .files()
            .list_directory(host_request(ListDirectoryRequest {
                target: Some(target.clone()),
                page_size: FOLDER_PAGE_ENTRIES_MAX,
                page_token: page_token.take(),
                show_hidden_files: false,
            }))
            .await?
            .into_inner()
            .directory
            .ok_or_else(RequestError::invalid_response)?;
        listing.entries.extend(
            directory
                .entries
                .into_iter()
                .filter_map(TerminalFolderEntry::from_entry),
        );
        page_token = directory.next_page_token;
        if page_token.is_none() {
            return Ok(listing);
        }
    }
    listing.truncated = true;
    Ok(listing)
}
