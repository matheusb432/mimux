//! File viewer content presentation.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, read_file_error_message, use_i18n};
use mimux_ui_contracts::test_ids;

use crate::{
    shared::{
        http::client_api_error::{ClientApiError, EndpointApiError, log_request_error},
        ui::{
            status_state::{StatusState, StatusStateVariant},
            toggle_group::{ToggleGroup, ToggleOption},
        },
    },
    views::files::api::read_file::{self, FileContent},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PreviewMode {
    #[default]
    Rendered,
    Source,
}

#[component]
pub(in crate::views::files) fn FileViewer(path: String) -> impl IntoView {
    let name = file_name(&path);
    let html = is_html_name(&path);
    let mode = RwSignal::new(PreviewMode::default());
    let body = if is_image_name(&path) {
        let src = read_file::read_file_url(&path);
        view! {
            <div class="min-h-0 flex-1 overflow-auto py-2.5">
                <img class="mx-auto h-auto max-w-full" src=src alt=name.clone() />
            </div>
        }
        .into_any()
    } else if html {
        view! { <HtmlPreview path=path.clone() title=name.clone() mode=mode /> }.into_any()
    } else {
        view! { <TextPreview path /> }.into_any()
    };
    view! {
        <div class="flex h-full min-h-0 flex-col px-3 pb-safe-area-bottom">
            {html
                .then(|| {
                    view! {
                        <div class="relative z-(--z-bottom-shelf-controls) flex flex-none justify-end border-b border-line bg-surface py-1.5">
                            <PreviewModeControls mode=mode />
                        </div>
                    }
                })} {body}
        </div>
    }
}

#[component]
fn PreviewModeControls(mode: RwSignal<PreviewMode>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <ToggleGroup aria_label=t_string!(i18n, files.html_preview_mode)>
            <ToggleOption
                test_id=test_ids::FILES_RENDERED_MODE.value()
                selected=Signal::derive(move || mode.get() == PreviewMode::Rendered)
                on_click=Callback::new(move |()| mode.set(PreviewMode::Rendered))
            >
                {move || t_string!(i18n, files.rendered)}
            </ToggleOption>
            <ToggleOption
                test_id=test_ids::FILES_SOURCE_MODE.value()
                selected=Signal::derive(move || mode.get() == PreviewMode::Source)
                on_click=Callback::new(move |()| mode.set(PreviewMode::Source))
            >
                {move || t_string!(i18n, files.source)}
            </ToggleOption>
        </ToggleGroup>
    }
}

#[component]
fn HtmlPreview(path: String, title: String, mode: RwSignal<PreviewMode>) -> impl IntoView {
    let i18n = use_i18n();
    let src = read_file::read_file_url(&path);

    view! {
        {move || match mode.get() {
            PreviewMode::Rendered => {
                view! {
                    <iframe
                        data-testid=test_ids::FILES_HTML_FRAME.value()
                        class="block min-h-0 w-full flex-1 rounded-lg border border-line bg-document"
                        src=src.clone()
                        referrerpolicy="no-referrer"
                        title=td_string!(
                            i18n.get_locale(),
                            files.rendered_preview,
                            title = title.as_str()
                        )
                    ></iframe>
                }
                    .into_any()
            }
            PreviewMode::Source => view! { <TextPreview path=path.clone() /> }.into_any(),
        }}
    }
}

#[component]
fn TextPreview(path: String) -> impl IntoView {
    let i18n = use_i18n();
    let content = read_file::use_read_file(path);

    view! {
        {move || match content.get() {
            None => {
                view! {
                    <StatusState
                        message=t_string!(i18n, files.loading)
                        variant=StatusStateVariant::Loading
                    />
                }
                    .into_any()
            }
            Some(Ok(FileContent::Text(text))) => {
                view! {
                    <pre
                        data-testid=test_ids::FILES_SOURCE_PREVIEW.value()
                        class="min-h-0 flex-1 overflow-auto whitespace-pre px-1 pt-2 pb-3.5 font-mono text-xs leading-normal"
                    >
                        {text}
                    </pre>
                }
                    .into_any()
            }
            Some(Ok(FileContent::Binary)) => {
                view! {
                    <StatusState
                        message=t_string!(i18n, files.binary_no_preview)
                        variant=StatusStateVariant::Neutral
                    />
                }
                    .into_any()
            }
            Some(Err(error)) => {
                view! {
                    <StatusState
                        message=read_file_request_error_message(i18n.get_locale(), &error)
                        variant=StatusStateVariant::Error
                    />
                }
                    .into_any()
            }
        }}
    }
}

fn read_file_request_error_message(
    locale: Locale,
    error: &read_file::ReadFileRequestError,
) -> String {
    log_request_error("loading a file preview failed", error);
    match error {
        EndpointApiError::Api { error, .. } => read_file_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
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

/// Returns the last path segment for the viewer title.
pub(in crate::views::files) fn file_name(path: &str) -> String {
    path.rsplit('/')
        .find(|s| !s.is_empty())
        .unwrap_or("/")
        .to_string()
}

/// Reports whether the viewer should render the path as an image.
fn is_image_name(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or_default().to_lowercase();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "bmp" | "avif"
    )
}

/// Reports whether the viewer should offer rendered and source HTML modes.
fn is_html_name(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or_default().to_lowercase();
    matches!(ext.as_str(), "html" | "htm")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_takes_the_last_segment() {
        assert_eq!(file_name("/home/u/notes.md"), "notes.md");
        assert_eq!(file_name("/"), "/");
    }

    #[test]
    fn image_names_match_by_extension_case_insensitively() {
        assert!(is_image_name("/x/shot.PNG"));
        assert!(is_image_name("/x/pic.jpeg"));
        assert!(!is_image_name("/x/notes.md"));
        assert!(!is_image_name("/x/Makefile"));
    }

    #[test]
    fn html_names_match_html_and_htm_case_insensitively() {
        assert!(is_html_name("/x/report.html"));
        assert!(is_html_name("/x/report.HTM"));
    }

    #[test]
    fn html_names_reject_other_or_missing_extensions() {
        assert!(!is_html_name("/x/report.xhtml"));
        assert!(!is_html_name("/x/report.md"));
        assert!(!is_html_name("/x/Makefile"));
    }
}
