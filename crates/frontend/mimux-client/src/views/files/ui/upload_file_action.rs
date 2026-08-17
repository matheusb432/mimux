use leptos::{prelude::*, task::spawn_local};
use leptos_fetch::QueryClient;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, upload_file_error_message, use_i18n};
use mimux_ui_contracts::test_ids;
use mimux_wire::UploadFileApiError;

use crate::{
    shared::{
        file::read_file_bytes,
        http::{
            client_api_error::{ClientApiError, EndpointApiError, log_request_error},
            http_client::HttpClient,
        },
        toast::toast_context::ToastContext,
        ui::{
            button::{Button, ButtonVariant},
            dialog::{
                ConfirmationDialog, ConfirmationDialogContent, DialogActions, use_dialog_control,
            },
            file_picker::{FilePicker, FilePickerControl},
            header_icon_button::HeaderIconButton,
            lucide_icon::LucideIcon,
        },
    },
    views::files::{
        api::{
            get_upload_file_constraints::{self, UploadFileConstraintsResource},
            upload_file,
        },
        files_view_state::FilesViewState,
        ui::file_size::format_file_size,
        upload_validation::{UploadSelection, UploadSelectionError},
    },
};

#[derive(Clone)]
struct UploadDraft {
    directory: String,
    browser_file: web_sys::File,
    selection: UploadSelection,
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
pub(in crate::views::files) fn UploadFileAction(
    directory: Signal<Option<String>>,
    constraints: UploadFileConstraintsResource,
) -> impl IntoView {
    view! {
        <ConfirmationDialog>
            <UploadFileActionContent directory constraints />
        </ConfirmationDialog>
    }
}

#[component]
fn UploadFileActionContent(
    directory: Signal<Option<String>>,
    constraints: UploadFileConstraintsResource,
) -> impl IntoView {
    let i18n = use_i18n();
    let dialog = use_dialog_control();
    let picker = FilePickerControl::new();
    let destination_snapshot = RwSignal::new(None::<String>);
    let flow = RwSignal::new(None::<UploadFlow>);
    let toasts = expect_context::<ToastContext>();
    let files_state = expect_context::<FilesViewState>();
    let http_client = expect_context::<HttpClient>();
    let query_client = expect_context::<QueryClient>();
    let constraints_http_client = http_client.clone();

    let open_picker = Callback::new(move |()| {
        let Some(directory) = directory.get_untracked() else {
            return;
        };
        destination_snapshot.set(Some(directory));

        match constraints.get_untracked() {
            Some(Ok(_)) => picker.open(),
            None => {}
            Some(Err(_)) => {
                let locale = i18n.get_locale_untracked();
                let constraints_http_client = constraints_http_client.clone();
                spawn_local(async move {
                    match get_upload_file_constraints::retry_upload_file_constraints(
                        query_client,
                        constraints_http_client,
                    )
                    .await
                    {
                        Ok(_) => picker.open(),
                        Err(error) => {
                            log_request_error("retrying file-upload constraints failed", &error);
                            toasts.error(
                                td_string!(locale, files.upload_constraints_failed).to_owned(),
                            );
                        }
                    }
                });
            }
        }
    });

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
        dialog.open_from_trigger(test_ids::FILES_UPLOAD_BUTTON.value().to_owned());
    });

    let cancel = Callback::new(move |()| {
        if flow
            .get_untracked()
            .is_some_and(|current| current.stage.is_uploading())
        {
            return;
        }
        flow.set(None);
        dialog.close();
    });

    let submit = Callback::new(move |()| {
        let Some(mut current) = flow.get_untracked() else {
            return;
        };
        if current.stage.is_uploading() {
            return;
        }
        let draft = current.draft.clone();
        current.stage = UploadStage::Uploading;
        flow.set(Some(current));
        let locale = i18n.get_locale_untracked();
        let http_client = http_client.clone();

        spawn_local(async move {
            let result = match read_file_bytes(draft.browser_file.clone()).await {
                Ok(bytes) => upload_file::upload_file(
                    &http_client,
                    &draft.directory,
                    draft.selection.file_name(),
                    bytes,
                )
                .await
                .map_err(UploadAttemptError::Request),
                Err(error) => {
                    log_browser_file_read_error(&error);
                    Err(UploadAttemptError::Read)
                }
            };

            match result {
                Ok(_) => {
                    let file_name = draft.selection.file_name().to_owned();
                    flow.set(None);
                    dialog.close();
                    files_state.invalidate_listings();
                    toasts.success(td_string!(
                        locale,
                        files.upload_success,
                        file_name = file_name.as_str()
                    ));
                }
                Err(error) => {
                    if error.requires_constraint_refresh()
                        && let Err(refresh_error) =
                            get_upload_file_constraints::retry_upload_file_constraints(
                                query_client,
                                http_client.clone(),
                            )
                            .await
                    {
                        log_request_error(
                            "refreshing file-upload constraints failed",
                            &refresh_error,
                        );
                    }
                    let message = error.message(locale);
                    flow.update(|flow| {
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
            dialog.open_from_trigger(test_ids::FILES_UPLOAD_BUTTON.value().to_owned());
        }
    });

    let accept = Signal::derive(move || {
        constraints
            .get()
            .and_then(Result::ok)
            .map(|constraints| constraints.accept())
            .unwrap_or_default()
    });
    let constraints_loading = Signal::derive(move || constraints.get().is_none());

    view! {
        {move || {
            directory
                .get()
                .map(|_| {
                    view! {
                        <HeaderIconButton
                            test_id=test_ids::FILES_UPLOAD_BUTTON.value()
                            aria_label=t_string!(i18n, files.upload)
                            disabled=constraints_loading
                            on_click=open_picker
                        >
                            <LucideIcon icon=icondata::LuUpload size=22 />
                        </HeaderIconButton>
                    }
                })
        }}
        <FilePicker
            control=picker
            accept=accept
            disabled=constraints_loading
            test_id=test_ids::FILES_UPLOAD_INPUT.value()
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
                    let directory = StoredValue::new(draft.directory);
                    let failed_message = StoredValue::new(failed_message);
                    let primary_label = StoredValue::new(primary_label);

                    view! {
                        <ConfirmationDialogContent
                            title=t_string!(i18n, files.upload_title)
                            description=t_string!(i18n, files.upload_description)
                        >
                            <dl class="grid gap-3 rounded-xl border border-line bg-surface px-3 py-3 text-sm">
                                <div class="grid gap-0.5">
                                    <dt class="text-xs font-semibold text-faint">
                                        {t_string!(i18n, files.upload_file_name)}
                                    </dt>
                                    <dd class="min-w-0 break-all text-text">
                                        {file_name.get_value()}
                                    </dd>
                                </div>
                                <div class="grid gap-0.5">
                                    <dt class="text-xs font-semibold text-faint">
                                        {t_string!(i18n, files.upload_size)}
                                    </dt>
                                    <dd class="text-text">{file_size.get_value()}</dd>
                                </div>
                                <div class="grid gap-0.5">
                                    <dt class="text-xs font-semibold text-faint">
                                        {t_string!(i18n, files.upload_destination)}
                                    </dt>
                                    <dd
                                        data-testid=test_ids::FILES_UPLOAD_FOLDER.value()
                                        class="min-w-0 break-all font-mono text-xs text-accent"
                                    >
                                        {directory.get_value()}
                                    </dd>
                                </div>
                            </dl>
                            {failed_message
                                .get_value()
                                .map(|message| {
                                    view! {
                                        <p
                                            data-testid=test_ids::FILES_UPLOAD_ERROR.value()
                                            role="alert"
                                            class="rounded-lg border border-danger/40 bg-danger/10 px-3 py-2 text-sm text-danger"
                                        >
                                            {message}
                                        </p>
                                    }
                                })}
                            <DialogActions>
                                <Button
                                    variant=ButtonVariant::Secondary
                                    disabled=uploading
                                    on_click=cancel
                                >
                                    {t_string!(i18n, common.cancel)}
                                </Button>
                                <Button
                                    test_id=test_ids::FILES_UPLOAD_CONFIRM.value()
                                    loading=uploading
                                    on_click=submit
                                >
                                    {primary_label.get_value()}
                                </Button>
                            </DialogActions>
                        </ConfirmationDialogContent>
                    }
                })
        }}
    }
}

enum UploadAttemptError {
    Read,
    Request(upload_file::UploadFileRequestError),
}

impl UploadAttemptError {
    fn requires_constraint_refresh(&self) -> bool {
        matches!(
            self,
            Self::Request(EndpointApiError::Api {
                error: UploadFileApiError::ExtensionNotAllowed { .. }
                    | UploadFileApiError::TooLarge { .. },
                ..
            })
        )
    }

    fn message(&self, locale: Locale) -> String {
        match self {
            Self::Read => td_string!(locale, files.upload_read_failed).to_owned(),
            Self::Request(error) => {
                log_request_error("uploading a browser file failed", error);
                match error {
                    EndpointApiError::Api { error, .. } => upload_file_error_message(locale, error),
                    EndpointApiError::Client(error) => client_error_message(locale, error),
                }
            }
        }
    }
}

fn upload_selection_error_message(locale: Locale, error: &UploadSelectionError) -> String {
    match error {
        UploadSelectionError::InvalidFileName { .. } => {
            td_string!(locale, files.upload_invalid_file_name).to_owned()
        }
        UploadSelectionError::ExtensionNotAllowed { .. } => {
            td_string!(locale, files.upload_extension_not_allowed).to_owned()
        }
        UploadSelectionError::TooLarge { size_bytes_max, .. } => {
            let size = format_file_size(*size_bytes_max);
            td_string!(locale, files.upload_too_large, size = size.as_str())
        }
    }
}

fn exact_browser_file_size(size: f64) -> Option<u64> {
    const JAVASCRIPT_INTEGER_MAX: f64 = 9_007_199_254_740_991.0;

    if !size.is_finite() || size < 0.0 || size.fract() != 0.0 || size > JAVASCRIPT_INTEGER_MAX {
        return None;
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Blob.size is checked above as an exact nonnegative JavaScript integer"
    )]
    Some(size as u64)
}

fn client_error_message(locale: Locale, error: &ClientApiError) -> String {
    match error {
        ClientApiError::InvalidRequest { .. } => {
            td_string!(locale, errors.client.invalid_request).to_owned()
        }
        ClientApiError::Timeout => td_string!(locale, errors.client.timeout).to_owned(),
        ClientApiError::Transport => td_string!(locale, errors.client.transport).to_owned(),
        ClientApiError::InvalidResponse => {
            td_string!(locale, errors.client.invalid_response).to_owned()
        }
    }
}

fn log_browser_file_read_error(error: &wasm_bindgen::JsValue) {
    #[cfg(target_arch = "wasm32")]
    web_sys::console::error_2(&"reading the selected browser file failed".into(), error);
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("reading the selected browser file failed: {error:?}");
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
