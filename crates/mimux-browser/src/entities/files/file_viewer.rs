//! File viewer content presentation.

use std::rc::Rc;

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, read_file_error_message, use_i18n};
use mimux_ui_contracts::test_ids;

use super::read_file::{self, FileContent, ReadFileResource};
use crate::shared::{
    error::log_error,
    file::ObjectUrl,
    grpc::{RequestError, report_request_error},
    ui::{
        bottom_shelf::BottomShelf,
        status_state::{StatusState, StatusStateVariant},
        toggle_group::{ToggleGroup, ToggleOption},
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PreviewMode {
    #[default]
    Rendered,
    Source,
}

#[component]
pub(crate) fn FileViewer(path: String) -> impl IntoView {
    let name = file_name(&path);
    let image = is_image_name(&path);
    let html = is_html_name(&path);
    let mode = RwSignal::new(PreviewMode::default());
    let content = read_file::use_read_file(path);
    let body = if image {
        view! { <ImagePreview content name=name.clone() /> }.into_any()
    } else if html {
        let preview = view! { <HtmlPreview content title=name.clone() mode /> };
        preview.into_any()
    } else {
        view! { <TextPreview content /> }.into_any()
    };
    view! {
        <div class="flex h-full min-h-0 flex-col px-3 pb-safe-area-bottom">
            {html
                .then(|| {
                    view! {
                        <div class="relative z-(--z-bottom-shelf-controls) flex flex-none justify-end border-b border-line bg-surface py-1.5">
                            <PreviewModeControls mode />
                        </div>
                    }
                })} {body}
        </div>
    }
}

#[component]
pub(crate) fn FileViewerShelf(
    viewing: RwSignal<Option<String>>,
    #[prop(optional)] on_dismissed: Option<Callback<()>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let open = Signal::derive(move || viewing.with(Option::is_some));
    let title = Signal::derive(move || {
        viewing.with(|path| path.as_deref().map(file_name).unwrap_or_default())
    });
    let close_label = Signal::derive(move || {
        let title = title.get();
        format!("{}: {title}", t_string!(i18n, common.close))
    });
    let dismiss = Callback::new(move |()| {
        viewing.set(None);
        if let Some(on_dismissed) = on_dismissed.as_ref() {
            on_dismissed.run(());
        }
    });

    view! {
        <BottomShelf open title close_label on_dismiss=dismiss>
            {move || viewing.get().map(|path| view! { <FileViewer path /> })}
        </BottomShelf>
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
fn ImagePreview(content: ReadFileResource, name: String) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        {move || match content.get() {
            None => loading_view(i18n.get_locale()),
            Some(Ok(content)) => view! { <ImageBlob content name=name.clone() /> }.into_any(),
            Some(Err(error)) => request_error_view(i18n.get_locale(), &error),
        }}
    }
}

#[component]
fn ImageBlob(content: Rc<FileContent>, name: String) -> impl IntoView {
    let i18n = use_i18n();
    match ObjectUrl::try_new(content.bytes(), content.content_type()) {
        Ok(object_url) => {
            let src = object_url.as_str().to_owned();
            on_cleanup(move || drop(object_url));
            view! {
                <div class="min-h-0 flex-1 overflow-auto py-2.5">
                    <img class="mx-auto h-auto max-w-full" src=src alt=name />
                </div>
            }
            .into_any()
        }
        Err(error) => {
            log_error("creating an image preview URL failed", error);
            invalid_preview_view(i18n.get_locale())
        }
    }
}

#[component]
fn HtmlPreview(
    content: ReadFileResource,
    title: String,
    mode: RwSignal<PreviewMode>,
) -> impl IntoView {
    view! {
        {move || match mode.get() {
            PreviewMode::Rendered => {
                view! { <RenderedHtmlPreview content title=title.clone() /> }.into_any()
            }
            PreviewMode::Source => view! { <TextPreview content /> }.into_any(),
        }}
    }
}

#[component]
fn RenderedHtmlPreview(content: ReadFileResource, title: String) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        {move || match content.get() {
            None => loading_view(i18n.get_locale()),
            Some(Ok(content)) => view! { <HtmlBlob content title=title.clone() /> }.into_any(),
            Some(Err(error)) => request_error_view(i18n.get_locale(), &error),
        }}
    }
}

#[component]
fn HtmlBlob(content: Rc<FileContent>, title: String) -> impl IntoView {
    let i18n = use_i18n();
    match ObjectUrl::try_new(content.bytes(), content.content_type()) {
        Ok(object_url) => {
            let src = object_url.as_str().to_owned();
            on_cleanup(move || drop(object_url));
            view! {
                <iframe
                    data-testid=test_ids::FILES_HTML_FRAME.value()
                    class="block min-h-0 w-full flex-1 rounded-lg border border-line bg-document"
                    src=src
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
        Err(error) => {
            log_error("creating an HTML preview URL failed", error);
            invalid_preview_view(i18n.get_locale())
        }
    }
}

#[component]
fn TextPreview(content: ReadFileResource) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        {move || match content.get() {
            None => loading_view(i18n.get_locale()),
            Some(Ok(content)) => {
                match content.text_lossy() {
                    Some(text) => {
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
                    None => {
                        view! {
                            <StatusState
                                message=t_string!(i18n, files.binary_no_preview)
                                variant=StatusStateVariant::Neutral
                            />
                        }
                            .into_any()
                    }
                }
            }
            Some(Err(error)) => request_error_view(i18n.get_locale(), &error),
        }}
    }
}

fn loading_view(locale: Locale) -> AnyView {
    view! {
        <StatusState
            message=td_string!(locale, files.loading).to_owned()
            variant=StatusStateVariant::Loading
        />
    }
    .into_any()
}

fn invalid_preview_view(locale: Locale) -> AnyView {
    view! {
        <StatusState
            message=td_string!(locale, errors.client.invalid_response).to_owned()
            variant=StatusStateVariant::Error
        />
    }
    .into_any()
}

fn request_error_view(locale: Locale, error: &RequestError) -> AnyView {
    view! {
        <StatusState
            message=report_request_error(
                "loading a file preview failed",
                locale,
                error,
                read_file_error_message,
            )
            variant=StatusStateVariant::Error
        />
    }
    .into_any()
}

/// Returns the last path segment for the viewer title.
pub(crate) fn file_name(path: &str) -> String {
    path.rsplit('/')
        .find(|segment| !segment.is_empty())
        .unwrap_or("/")
        .to_string()
}

/// Reports whether the viewer should render the path as an image.
fn is_image_name(path: &str) -> bool {
    let extension = path.rsplit('.').next().unwrap_or_default().to_lowercase();
    matches!(
        extension.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "bmp" | "avif"
    )
}

/// Reports whether the viewer should offer rendered and source HTML modes.
fn is_html_name(path: &str) -> bool {
    let extension = path.rsplit('.').next().unwrap_or_default().to_lowercase();
    matches!(extension.as_str(), "html" | "htm")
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
