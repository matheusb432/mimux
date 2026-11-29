//! The folder a project field's picker lists, read only once the picker opens, so a form that
//! never browses lists nothing.

use leptos::prelude::*;
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, list_files_error_message, use_i18n};
use mimux_models::ProjectPath;

use crate::{
    shared::{
        device_time::device_time,
        grpc::{RequestError, report_request_error},
        ui::folder_picker::FolderPickerState,
    },
    views::projects::api::{ProjectDirectory, list_project_directory},
};

/// A folder the picker asked for: `None` is the server's home folder.
type RequestedFolder = Option<ProjectPath>;

type FolderRead = (RequestedFolder, Result<ProjectDirectory, RequestError>);

#[derive(Clone, Copy)]
pub(super) struct FolderListing {
    /// The folder shown, or none until the picker first opens.
    requested: RwSignal<Option<RequestedFolder>>,
    pub(super) state: Memo<FolderPickerState>,
}

impl FolderListing {
    /// `failure_context` names a failed listing in the log, once per failure.
    pub(super) fn new(failure_context: &'static str) -> Self {
        let i18n = use_i18n();
        let grpc_client = expect_context::<MimuxClient>();
        let requested = RwSignal::new(None::<RequestedFolder>);
        let read = LocalResource::new(move || {
            let grpc_client = grpc_client.clone();
            let requested = requested.get();
            async move {
                let folder = requested?;
                let result = list_project_directory(&grpc_client, folder.clone()).await;
                Some((folder, result))
            }
        });
        let state = Memo::new(move |_| {
            let requested = requested.get();
            let locale = i18n.get_locale();
            read.with(|read| {
                let shown = shown_read(requested.as_ref(), read.as_ref().and_then(Option::as_ref));
                picker_state(shown, failure_context, locale)
            })
        });
        Self { requested, state }
    }

    /// Lists `folder`, or the home folder when it is none.
    pub(super) fn show(self, folder: RequestedFolder) {
        self.requested.set(Some(folder));
    }
}

fn picker_state(
    shown: Option<&Result<ProjectDirectory, RequestError>>,
    failure_context: &'static str,
    locale: Locale,
) -> FolderPickerState {
    match shown {
        None => FolderPickerState::Loading,
        Some(Ok(directory)) => {
            FolderPickerState::Ready(super::folder_picker_directory(directory.clone()))
        }
        Some(Err(error)) => FolderPickerState::Error(report_request_error(
            failure_context,
            locale,
            error,
            |locale, error| list_files_error_message(locale, error, device_time(locale)),
        )),
    }
}

/// The read the picker shows: the one of the folder it asked for, and none while that folder's
/// read is pending, even when another folder's has arrived.
fn shown_read<'read>(
    requested: Option<&RequestedFolder>,
    read: Option<&'read FolderRead>,
) -> Option<&'read Result<ProjectDirectory, RequestError>> {
    let (folder, result) = read?;
    (requested? == folder).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(path: &str) -> RequestedFolder {
        ProjectPath::try_new(path.into()).ok()
    }

    fn listing(path: &str) -> FolderRead {
        (
            folder(path),
            Ok(ProjectDirectory {
                path: path.to_owned(),
                parent: None,
                child_directories: Vec::new(),
            }),
        )
    }

    #[test]
    fn a_picker_shows_only_the_read_of_the_folder_it_asked_for() {
        let srv = listing("/srv");
        assert!(shown_read(Some(&folder("/srv")), Some(&srv)).is_some());
        assert!(
            shown_read(Some(&folder("/srv/mimux")), Some(&srv)).is_none(),
            "the previous folder's read while the next one loads"
        );
        assert!(shown_read(Some(&folder("/srv")), None).is_none());
        assert!(
            shown_read(None, Some(&srv)).is_none(),
            "a picker never opened"
        );
    }
}
