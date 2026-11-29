mod api;
pub(crate) mod constraints;
mod selection;

use constraints::UploadFileConstraintsResource;
use leptos::{prelude::*, task::spawn_local};
use leptos_fetch::QueryClient;
use leptos_i18n::{t_string, td_string};
use mimux_client::{
    MimuxClient,
    streamed_upload::{StreamedUploadTooLarge, UploadProgress},
};
use mimux_i18n::{Locale, upload_file_error_message, use_i18n};
use mimux_models::{ProjectId, RemoteHost, UploadDirectoryPath, UploadFileNameError};
use mimux_ui_contracts::test_ids;
use mimux_wire::pb::ErrorReason;
use num_traits::ToPrimitive as _;
use selection::{UploadSelection, UploadSelectionError};
use thiserror::Error;

use crate::shared::{
    device_time::device_time,
    error::log_error,
    foreground::ForegroundContext,
    grpc::{RequestError, report_request_error},
    toast::toast_context::ToastContext,
    ui::{
        dialog::{
            ConfirmationDialog, ConfirmationDialogContent, DialogActions, use_dialog_control,
        },
        file_picker::{FilePicker, FilePickerControl},
        file_size::format_file_size,
        icon_button::{IconButton, IconButtonVariant},
        lucide_icon::LucideIcon,
        radial_progress::RadialProgress,
    },
};

#[derive(Clone)]
struct UploadDraft {
    directory: UploadDestination,
    browser_file: web_sys::File,
    selection: UploadSelection,
}

/// What a successful upload does with the uploaded path.
#[derive(Clone, Copy)]
enum UploadCompletion {
    Report,
    Paste(Callback<String>),
}

#[derive(Clone)]
enum UploadStage {
    Confirming,
    Uploading,
    Failed(String),
}

impl UploadStage {
    const fn is_uploading(&self) -> bool {
        matches!(self, Self::Uploading)
    }
}

#[derive(Clone)]
struct UploadFlow {
    draft: UploadDraft,
    stage: UploadStage,
}

#[component]
pub(crate) fn UploadFileAction(
    directory: Signal<Option<UploadDestination>>,
    constraints: UploadFileConstraintsResource,
    control: UploadFileControl,
    #[prop(optional)] test_ids: UploadTestIds,
    #[prop(optional)] on_copy: Option<Callback<String>>,
    #[prop(optional)] on_paste: Option<Callback<String>>,
) -> impl IntoView {
    view! {
        <ConfirmationDialog>
            <UploadFileActionContent directory constraints control test_ids on_copy on_paste />
        </ConfirmationDialog>
    }
}

#[component]
fn UploadFileActionContent(
    directory: Signal<Option<UploadDestination>>,
    constraints: UploadFileConstraintsResource,
    control: UploadFileControl,
    test_ids: UploadTestIds,
    on_copy: Option<Callback<String>>,
    on_paste: Option<Callback<String>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let dialog = use_dialog_control();
    let uploaded_path = RwSignal::new(None::<String>);
    let picker = FilePickerControl::new();
    let destination_snapshot = RwSignal::new(None::<UploadDestination>);
    let flow = RwSignal::new(None::<UploadFlow>);
    let upload_percent = RwSignal::new(0_u8);
    let upload_reconnecting = RwSignal::new(false);
    let upload_session = StoredValue::new(None::<api::UploadSessionHandle>);
    let foreground = expect_context::<ForegroundContext>();
    let toasts = expect_context::<ToastContext>();
    let completed = expect_context::<super::FileUploadCompleted>();
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let constraints_grpc_client = grpc_client.clone();
    let release_grpc_client = grpc_client.clone();
    let release_session = move || {
        if let Some(session) = upload_session.try_update_value(Option::take).flatten() {
            let grpc_client = release_grpc_client.clone();
            spawn_local(async move { api::delete_session(&grpc_client, session).await });
        }
    };
    {
        let release_session = release_session.clone();
        on_cleanup(release_session);
    }

    let open_picker = Callback::new(move |()| {
        let Some(directory) = directory.get_untracked() else {
            return;
        };
        if flow.get_untracked().is_some() {
            return;
        }
        uploaded_path.set(None);
        destination_snapshot.set(Some(directory));

        match constraints.get_untracked() {
            Some(Ok(_)) => picker.open(),
            None => {}
            Some(Err(_)) => {
                let locale = i18n.get_locale_untracked();
                let constraints_grpc_client = constraints_grpc_client.clone();
                spawn_local(async move {
                    let result = constraints::retry_upload_file_constraints(
                        query_client,
                        constraints_grpc_client,
                    )
                    .await;
                    if flow.is_disposed() {
                        return;
                    }
                    match result {
                        Ok(_) => picker.open(),
                        Err(error) => {
                            log_error("retrying file-upload constraints failed", error);
                            toasts.error(
                                td_string!(locale, files.upload_constraints_failed).to_owned(),
                            );
                        }
                    }
                });
            }
        }
    });

    {
        control.callbacks.set(Some(UploadCallbacks {
            open: open_picker,
            available: Callback::new(move |()| {
                directory.get().is_some() && constraints.get().is_some() && flow.get().is_none()
            }),
        }));
        on_cleanup(move || {
            _ = control.callbacks.try_update(|callbacks| *callbacks = None);
        });
    }

    let choose_file = Callback::new(move |browser_file: web_sys::File| {
        let Some(directory) = destination_snapshot.get_untracked() else {
            return;
        };
        let Some(Ok(constraints)) = constraints.get_untracked() else {
            toasts.error(t_string!(i18n, files.upload_constraints_failed).to_owned());
            return;
        };
        let Some(size_bytes) = exact_browser_file_size(browser_file.size()) else {
            toasts.error(t_string!(i18n, files.upload_read_failed).to_owned());
            return;
        };
        let selection =
            match UploadSelection::validate(browser_file.name(), size_bytes, &constraints) {
                Ok(selection) => selection,
                Err(error) => {
                    toasts.error(upload_selection_error_message(
                        i18n.get_locale_untracked(),
                        &error,
                    ));
                    return;
                }
            };

        flow.set(Some(UploadFlow {
            draft: UploadDraft {
                directory,
                browser_file,
                selection,
            },
            stage: UploadStage::Confirming,
        }));
        dialog.open_from_trigger(control.trigger_test_id.to_owned());
    });

    let cancel = Callback::new(move |()| {
        if flow
            .get_untracked()
            .is_some_and(|current| current.stage.is_uploading())
        {
            return;
        }
        release_session();
        flow.set(None);
        dialog.close();
    });

    let submit = Callback::new(move |completion: UploadCompletion| {
        let Some(mut current) = flow.get_untracked() else {
            return;
        };
        if current.stage.is_uploading() {
            return;
        }
        let draft = current.draft.clone();
        current.stage = UploadStage::Uploading;
        flow.set(Some(current));
        upload_reconnecting.set(false);
        let resume = upload_session.get_value();
        if resume.is_none() {
            upload_percent.set(0);
        }
        let locale = i18n.get_locale_untracked();
        let grpc_client = grpc_client.clone();
        let foreground = foreground.clone();

        spawn_local(async move {
            let target = api::UploadTarget {
                grpc_client: &grpc_client,
                destination: &draft.directory,
                file_name: draft.selection.file_name(),
                file: &draft.browser_file,
                size_bytes: draft.selection.size_bytes(),
            };
            let result = api::upload_file(
                &target,
                &foreground,
                resume,
                api::UploadObserver {
                    on_progress: move |progress: UploadProgress| {
                        upload_percent.try_set(progress.percent());
                    },
                    on_reconnecting: move |reconnecting| {
                        upload_reconnecting.try_set(reconnecting);
                    },
                    on_session: move |session| {
                        upload_session.try_set_value(session);
                    },
                },
            )
            .await;

            if flow.is_disposed() {
                return;
            }
            match result {
                Ok(path) => {
                    crate::views::files::read_file::invalidate_file(
                        query_client,
                        &crate::views::files::read_file::FileLocation {
                            host: draft.directory.host().cloned(),
                            path: path.clone(),
                        },
                    );
                    flow.set(None);
                    completed.0.run(());
                    if let UploadCompletion::Paste(paste) = completion {
                        dialog.close();
                        paste.run(path);
                    } else if on_copy.is_some() {
                        uploaded_path.set(Some(path));
                    } else {
                        dialog.close();
                        toasts.success(td_string!(
                            locale,
                            files.upload_success,
                            file_name = draft.selection.file_name()
                        ));
                    }
                }
                Err(error) => {
                    if error.requires_constraint_refresh()
                        && let Err(refresh_error) = constraints::retry_upload_file_constraints(
                            query_client,
                            grpc_client.clone(),
                        )
                        .await
                    {
                        log_error("refreshing file-upload constraints failed", refresh_error);
                    }
                    let message = error.message(locale);
                    flow.try_update(|flow| {
                        if let Some(flow) = flow {
                            flow.stage = UploadStage::Failed(message);
                        }
                    });
                }
            }
        });
    });

    Effect::new(move |_| {
        let uploading = flow
            .get()
            .is_some_and(|current| current.stage.is_uploading());
        if uploading && !dialog.is_open() {
            dialog.open_from_trigger(control.trigger_test_id.to_owned());
        }
    });

    let constraints_loading = Signal::derive(move || constraints.get().is_none());
    let close_copy_path_dialog = Callback::new(move |()| {
        dialog.close();
        uploaded_path.set(None);
    });

    view! {
        {move || {
            uploaded_path
                .get()
                .map(|path| {
                    let copied_path = StoredValue::new(path);
                    view! {
                        <ConfirmationDialogContent
                            close_label=t_string!(i18n, common.close)
                            on_close=close_copy_path_dialog
                            title=t_string!(i18n, files.upload_complete)
                            description=t_string!(i18n, files.uploaded_path)
                        >
                            <p class="files-upload-complete-name">
                                {copied_path
                                    .with_value(|path| {
                                        path.rsplit('/').next().unwrap_or(path).to_owned()
                                    })}
                            </p>
                            <p class="files-upload-complete-path" data-testid="quick-upload-result">
                                {copied_path.get_value()}
                            </p>
                            <DialogActions slot:actions>
                                <IconButton
                                    aria_label=t_string!(i18n, files.copy_path)
                                    on_click=Callback::new(move |()| {
                                        let Some(copy) = on_copy else {
                                            return;
                                        };
                                        copy.run(copied_path.get_value());
                                        dialog.close();
                                    })
                                >
                                    <LucideIcon icon=icondata::LuCopy size=24 />
                                </IconButton>
                            </DialogActions>
                        </ConfirmationDialogContent>
                    }
                })
        }}
        <FilePicker
            control=picker
            disabled=constraints_loading
            test_id=test_ids.input
            on_file=choose_file
        />
        {move || {
            flow.get()
                .map(|current| {
                    let draft = current.draft;
                    let uploading = current.stage.is_uploading();
                    let failed_message = match current.stage {
                        UploadStage::Failed(message) => Some(message),
                        UploadStage::Confirming | UploadStage::Uploading => None,
                    };
                    let primary_label = if failed_message.is_some() {
                        t_string!(i18n, common.retry).to_owned()
                    } else if uploading {
                        t_string!(i18n, files.uploading).to_owned()
                    } else {
                        t_string!(i18n, files.upload_confirm).to_owned()
                    };
                    let file_name = StoredValue::new(draft.selection.file_name().to_owned());
                    let file_size = StoredValue::new(
                        format_file_size(draft.selection.size_bytes()),
                    );
                    let directory = StoredValue::new(
                        draft.directory.described(i18n.get_locale_untracked()),
                    );
                    let failed_message = StoredValue::new(failed_message);
                    let primary_label = StoredValue::new(primary_label);

                    view! {
                        <ConfirmationDialogContent
                            close_label=t_string!(i18n, common.close)
                            close_disabled=uploading
                            on_close=cancel
                            title=t_string!(i18n, files.upload_title)
                            description=t_string!(i18n, files.upload_description)
                        >
                            <dl class="files-upload-details">
                                <div class="files-upload-detail">
                                    <dt class="files-upload-detail-label">
                                        {t_string!(i18n, files.upload_file_name)}
                                    </dt>
                                    <dd class="files-upload-detail-name">
                                        {file_name.get_value()}
                                    </dd>
                                </div>
                                <div class="files-upload-detail">
                                    <dt class="files-upload-detail-label">
                                        {t_string!(i18n, files.upload_size)}
                                    </dt>
                                    <dd class="files-upload-detail-size">
                                        {file_size.get_value()}
                                    </dd>
                                </div>
                                <div class="files-upload-detail">
                                    <dt class="files-upload-detail-label">
                                        {t_string!(i18n, files.upload_destination)}
                                    </dt>
                                    <dd
                                        data-testid=test_ids.folder
                                        class="files-upload-detail-path"
                                    >
                                        {directory.get_value()}
                                    </dd>
                                </div>
                            </dl>
                            {uploading
                                .then(|| {
                                    view! {
                                        <div class="files-upload-progress">
                                            <RadialProgress
                                                percent=upload_percent
                                                label=t_string!(i18n, files.uploading)
                                            />
                                            <p class="files-upload-status" role="status">
                                                {move || {
                                                    upload_reconnecting
                                                        .get()
                                                        .then(|| { t_string!(i18n, files.upload_reconnecting) })
                                                }}
                                            </p>
                                        </div>
                                    }
                                })}
                            {failed_message
                                .get_value()
                                .map(|message| {
                                    view! {
                                        <p
                                            data-testid=test_ids.error
                                            role="alert"
                                            class="files-upload-error"
                                        >
                                            {message}
                                        </p>
                                    }
                                })}
                            <DialogActions slot:actions>
                                {on_paste
                                    .map(|paste| {
                                        view! {
                                            <IconButton
                                                aria_label=t_string!(i18n, files.upload_and_paste_path)
                                                disabled=uploading
                                                on_click=Callback::new(move |()| {
                                                    submit.run(UploadCompletion::Paste(paste));
                                                })
                                            >
                                                <LucideIcon icon=icondata::LuClipboardPaste size=24 />
                                            </IconButton>
                                        }
                                    })}
                                <IconButton
                                    variant=IconButtonVariant::Primary
                                    test_id=test_ids.confirm
                                    aria_label=primary_label.get_value()
                                    disabled=uploading
                                    on_click=Callback::new(move |()| {
                                        submit.run(UploadCompletion::Report);
                                    })
                                >
                                    <LucideIcon icon=icondata::LuUpload size=24 />
                                </IconButton>
                            </DialogActions>
                        </ConfirmationDialogContent>
                    }
                })
        }}
    }
}

#[derive(Debug, Error)]
enum UploadAttemptError {
    #[error("the selected file could not be read")]
    Read,
    #[error(transparent)]
    TooLarge(#[from] StreamedUploadTooLarge),
    #[error(transparent)]
    Request(#[from] RequestError),
}

impl UploadAttemptError {
    fn requires_constraint_refresh(&self) -> bool {
        matches!(
            self,
            Self::Request(RequestError::Api { detail })
                if matches!(
                    ErrorReason::try_from(detail.reason),
                    Ok(ErrorReason::FileTooLarge)
                )
        )
    }

    fn message(self, locale: Locale) -> String {
        match self {
            Self::Read => td_string!(locale, files.upload_read_failed).to_owned(),
            Self::TooLarge(error) => {
                log_error("encoding a browser file upload failed", error);
                upload_too_large_message(locale, u64::from(u32::MAX))
            }
            Self::Request(error) => report_request_error(
                "uploading a browser file failed",
                locale,
                &error,
                |locale, error| upload_file_error_message(locale, error, device_time(locale)),
            ),
        }
    }
}

fn upload_selection_error_message(locale: Locale, error: &UploadSelectionError) -> String {
    match error {
        UploadSelectionError::FileName(UploadFileNameError::Invalid { .. }) => {
            td_string!(locale, files.upload_invalid_file_name).to_owned()
        }
        UploadSelectionError::TooLarge { size_bytes_max, .. } => {
            upload_too_large_message(locale, *size_bytes_max)
        }
    }
}

fn upload_too_large_message(locale: Locale, size_bytes_max: u64) -> String {
    let size = format_file_size(size_bytes_max);
    td_string!(locale, files.upload_too_large, size = size.as_str())
}

fn exact_browser_file_size(size: f64) -> Option<u64> {
    const JAVASCRIPT_INTEGER_MAX: f64 = 9_007_199_254_740_991.0;

    if !size.is_finite() || size < 0.0 || size.fract() != 0.0 || size > JAVASCRIPT_INTEGER_MAX {
        return None;
    }

    size.to_u64()
}

#[cfg(test)]
mod tests {
    use super::exact_browser_file_size;

    #[test]
    fn browser_file_size_accepts_only_exact_nonnegative_javascript_integers() {
        assert_eq!(exact_browser_file_size(0.0), Some(0));
        assert_eq!(exact_browser_file_size(104_857_600.0), Some(104_857_600));
        assert_eq!(exact_browser_file_size(-1.0), None);
        assert_eq!(exact_browser_file_size(1.5), None);
        assert_eq!(exact_browser_file_size(f64::NAN), None);
        assert_eq!(exact_browser_file_size(f64::INFINITY), None);
        assert_eq!(exact_browser_file_size(9_007_199_254_740_992.0), None);
    }
}

#[derive(Clone, Debug)]
pub(crate) enum UploadDestination {
    Directory(UploadDirectoryPath),
    Project {
        project_id: ProjectId,
        path: UploadDirectoryPath,
    },
    /// A project's current upload folder on another host, whose own Mimux resolves the folder,
    /// so the dialog names the project and host instead of a path.
    RemoteProject {
        host: RemoteHost,
        project_id: ProjectId,
        project_name: String,
    },
}

impl UploadDestination {
    /// The host that stores the file, absent for this machine.
    fn host(&self) -> Option<&RemoteHost> {
        match self {
            Self::Directory(_) | Self::Project { .. } => None,
            Self::RemoteProject { host, .. } => Some(host),
        }
    }

    fn described(&self, locale: Locale) -> String {
        match self {
            Self::Directory(path) | Self::Project { path, .. } => {
                path.as_path().to_string_lossy().into_owned()
            }
            Self::RemoteProject {
                host, project_name, ..
            } => td_string!(
                locale,
                files.upload_remote_destination,
                project = project_name.as_str(),
                host = host.as_ref()
            ),
        }
    }
}

#[derive(Clone, Copy)]
struct UploadCallbacks {
    open: Callback<()>,
    available: Callback<(), bool>,
}

#[derive(Clone, Copy)]
pub(crate) struct UploadFileControl {
    callbacks: RwSignal<Option<UploadCallbacks>>,
    trigger_test_id: &'static str,
}

impl UploadFileControl {
    pub(crate) fn new(trigger_test_id: &'static str) -> Self {
        Self {
            callbacks: RwSignal::new(None),
            trigger_test_id,
        }
    }
    pub(crate) fn is_available(self) -> bool {
        self.callbacks
            .get()
            .is_some_and(|callbacks| callbacks.available.run(()))
    }
    pub(crate) fn open(self) -> bool {
        if !untrack(|| self.is_available()) {
            return false;
        }
        if let Some(callbacks) = self.callbacks.get_untracked() {
            callbacks.open.run(());
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct UploadTestIds {
    input: &'static str,
    folder: &'static str,
    confirm: &'static str,
    error: &'static str,
}

impl UploadTestIds {
    pub(crate) const EMPTY_DIRECTORY: Self = Self {
        input: "files-empty-upload-input",
        folder: "files-empty-upload-folder",
        confirm: "files-empty-upload-confirm",
        error: "files-empty-upload-error",
    };

    pub(crate) const QUICK: Self = Self {
        input: "quick-upload-input",
        folder: "quick-upload-folder",
        confirm: "quick-upload-confirm",
        error: "quick-upload-error",
    };
}

impl Default for UploadTestIds {
    fn default() -> Self {
        Self {
            input: test_ids::FILES_UPLOAD_INPUT.value(),
            folder: test_ids::FILES_UPLOAD_FOLDER.value(),
            confirm: test_ids::FILES_UPLOAD_CONFIRM.value(),
            error: test_ids::FILES_UPLOAD_ERROR.value(),
        }
    }
}
