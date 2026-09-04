//! File viewer content presentation.

use std::rc::Rc;

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, read_file_error_message, use_i18n};
use mimux_ui_contracts::test_ids;

use crate::{
    entities::files::read_file::{self, FileContent, ReadFileResource},
    shared::{
        error::log_error,
        file::ObjectUrl,
        grpc::{RequestError, report_request_error},
        ui::{
            bottom_shelf::{BottomShelf, BottomShelfHeaderSelect, BottomShelfHeaderStart},
            select::SelectOption,
            status_state::{StatusState, StatusStateVariant},
        },
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PreviewMode {
    #[default]
    Rendered,
    Source,
}

impl PreviewMode {
    const fn value(self) -> &'static str {
        match self {
            Self::Rendered => "rendered",
            Self::Source => "source",
        }
    }

    fn from_value(value: &str) -> Option<Self> {
        match value {
            "rendered" => Some(Self::Rendered),
            "source" => Some(Self::Source),
            _ => None,
        }
    }
}

#[component]
fn FileViewer(path: String, mode: RwSignal<PreviewMode>) -> impl IntoView {
    let name = file_name(&path);
    let image = is_image_name(&path);
    let html = is_html_name(&path);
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
        <div
            class="flex h-full min-h-0 flex-col"
            class:pb-safe-area-bottom=move || !html || mode.get() == PreviewMode::Source
        >
            {body}
        </div>
    }
}

#[component]
pub(crate) fn FileViewerShelf(
    viewing: RwSignal<Option<String>>,
    #[prop(optional)] on_dismissed: Option<Callback<()>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let mode = RwSignal::new(PreviewMode::default());
    let open = Signal::derive(move || viewing.with(Option::is_some));
    let title = Signal::derive(move || {
        viewing.with(|path| path.as_deref().map(file_name).unwrap_or_default())
    });
    let close_label = Signal::derive(move || {
        let title = title.get();
        format!("{}: {title}", t_string!(i18n, common.close))
    });
    let dismiss = Callback::new(move |()| {
        mode.set(PreviewMode::default());
        viewing.set(None);
        if let Some(on_dismissed) = on_dismissed.as_ref() {
            on_dismissed.run(());
        }
    });

    view! {
        <BottomShelf open title close_label on_dismiss=dismiss>
            <BottomShelfHeaderStart slot:header_start>
                {move || {
                    viewing
                        .with(|path| path.as_deref().is_some_and(is_html_name))
                        .then(|| view! { <PreviewModeSelect mode /> })
                }}
            </BottomShelfHeaderStart>
            {move || viewing.get().map(|path| view! { <FileViewer path mode /> })}
        </BottomShelf>
    }
}

#[component]
fn PreviewModeSelect(mode: RwSignal<PreviewMode>) -> impl IntoView {
    let i18n = use_i18n();
    let options = Signal::derive(move || {
        vec![
            SelectOption::new(
                PreviewMode::Rendered.value(),
                t_string!(i18n, files.rendered),
                false,
            ),
            SelectOption::new(
                PreviewMode::Source.value(),
                t_string!(i18n, files.source),
                false,
            ),
        ]
    });
    let selected_value = Signal::derive(move || mode.get().value().to_owned());
    let selected_label = Signal::derive(move || match mode.get() {
        PreviewMode::Rendered => t_string!(i18n, files.rendered).to_owned(),
        PreviewMode::Source => t_string!(i18n, files.source).to_owned(),
    });

    view! {
        <BottomShelfHeaderSelect
            options
            selected_value
            selected_label
            aria_label=Signal::derive(move || t_string!(i18n, files.html_preview_mode).to_owned())
            test_id=test_ids::FILES_PREVIEW_MODE.value()
            on_change=Callback::new(move |value: String| {
                if let Some(next_mode) = PreviewMode::from_value(&value) {
                    mode.set(next_mode);
                }
            })
        />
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
                <div class="min-h-0 flex-1 overflow-auto px-3 py-2.5">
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
                    class="block min-h-0 w-full flex-1 border-0 bg-document"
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
                                class="min-h-0 flex-1 overflow-auto whitespace-pre px-4 pt-2 pb-3.5 font-mono text-xs leading-normal"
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
