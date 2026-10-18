//! File viewer content presentation.

use std::rc::Rc;

use leptos::{html, prelude::*};
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, read_file_error_message, use_i18n};
use mimux_ui_contracts::test_ids;
use mimux_wire::file_preview;
use wasm_bindgen::JsCast as _;

use crate::{
    shared::{
        error::log_error,
        file::ObjectUrl,
        grpc::{RequestError, report_request_error},
        ui::{
            bottom_shelf::{
                BottomShelf, BottomShelfHeaderSelect, BottomShelfHeaderStart, BottomShelfTitle,
            },
            file_system_browser::{FileNameLabel, file_name},
            icon_button::IconButton,
            lucide_icon::LucideIcon,
            select::SelectOption,
            status_state::{StatusState, StatusStateVariant},
        },
        zoom::{ZoomRange, ZoomScale, use_scroll_zoom},
    },
    views::{
        connections::computers::ComputerSelection,
        files::{
            markdown_html::{MARKDOWN_RENDERED_BYTES_MAX, render_markdown_html},
            open_file_preview, read_file,
            read_file::FileContent,
            syntax_tokens::SyntaxTokens,
            ui::{
                copy_path::CopyPathButton, markdown_preview::MarkdownPreview,
                source_preview::SourcePreview,
            },
        },
    },
};

/// How the viewer presents a file, chosen from its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreviewKind {
    Image,
    Audio,
    /// Offers rendered and source modes.
    Document(DocumentFormat),
    Text,
}

/// Double taps magnify enough to read small text in a screenshot.
const IMAGE_ZOOM_RANGE: ZoomRange = ZoomRange::new(1.0, 8.0, Some(2.5));
const IMAGE_ZOOM_PROPERTY: &str = "--files-image-zoom";
const IMAGE_NATURAL_WIDTH_PROPERTY: &str = "--files-image-natural-width";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DocumentFormat {
    Html,
    Markdown,
}

impl PreviewKind {
    fn from_path(path: &str) -> Self {
        let extension = path.rsplit('.').next().unwrap_or_default().to_lowercase();
        match extension.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "bmp" | "avif" => Self::Image,
            _ if super::super::audio_playback::audio_content_type(path).is_some() => Self::Audio,
            "html" | "htm" => Self::Document(DocumentFormat::Html),
            "md" | "markdown" => Self::Document(DocumentFormat::Markdown),
            _ => Self::Text,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PreviewMode {
    #[default]
    Rendered,
    Source,
}

impl PreviewMode {
    #[inline]
    const fn as_str(self) -> &'static str {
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
fn FileViewer(
    path: String,
    mode: RwSignal<PreviewMode>,
    reload: RwSignal<u64>,
    zoom: RwSignal<ZoomScale>,
    on_open_file: Callback<String>,
) -> impl IntoView {
    let name = file_name(&path);
    let kind = PreviewKind::from_path(&path);
    let body = match kind {
        PreviewKind::Image => view! { <ImagePreview path name zoom /> }.into_any(),
        PreviewKind::Audio => view! { <AudioPreview path name /> }.into_any(),
        PreviewKind::Document(format) => {
            view! { <DocumentPreview path format title=name mode reload zoom on_open_file /> }
                .into_any()
        }
        PreviewKind::Text => view! { <TextPreview path /> }.into_any(),
    };
    // The rendered HTML frame paints its own background into the safe area.
    let fills_safe_area = move || {
        kind == PreviewKind::Document(DocumentFormat::Html) && mode.get() == PreviewMode::Rendered
    };
    view! {
        <div class="files-viewer" data-safe-area=move || (!fills_safe_area()).to_string()>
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
    let reload = RwSignal::new(0_u64);
    let zoom = RwSignal::new(ZoomScale::ACTUAL);
    let details_open = RwSignal::new(false);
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
        details_open.set(false);
        viewing.set(None);
        if let Some(on_dismissed) = on_dismissed.as_ref() {
            on_dismissed.run(());
        }
    });
    let on_open_file = Callback::new(move |path: String| {
        mode.set(PreviewMode::default());
        details_open.set(false);
        viewing.set(Some(path));
    });
    view! {
        <BottomShelf open title close_label on_dismiss=dismiss>
            <BottomShelfTitle slot:title_content>
                <button
                    type="button"
                    class="files-preview-title"
                    aria-label=move || {
                        format!("{}: {}", t_string!(i18n, files.file_details), title.get())
                    }
                    aria-expanded=move || details_open.get().to_string()
                    on:click=move |_| details_open.update(|open| *open = !*open)
                >
                    {move || view! { <FileNameLabel name=title.get() /> }}
                    <span class="files-preview-title-icon" aria-hidden="true">
                        <LucideIcon icon=icondata::LuChevronDown size=16 />
                    </span>
                </button>
            </BottomShelfTitle>
            <BottomShelfHeaderStart slot:header_start>
                <PreviewControls viewing mode reload zoom />
            </BottomShelfHeaderStart>
            <div class="files-viewer">
                <Show when=move || {
                    details_open.get()
                }>
                    {move || {
                        viewing
                            .get()
                            .map(|path| {
                                view! {
                                    <div class="files-preview-details">
                                        <p class="files-preview-name">{file_name(&path)}</p>
                                        <p class="files-preview-path">{path.clone()}</p>
                                        <CopyPathButton path />
                                    </div>
                                }
                            })
                    }}
                </Show>
                <div class="files-preview-body">
                    {move || {
                        viewing
                            .get()
                            .map(|path| view! { <FileViewer path mode reload zoom on_open_file /> })
                    }}
                </div>
            </div>
        </BottomShelf>
    }
}

#[component]
fn PreviewControls(
    viewing: RwSignal<Option<String>>,
    mode: RwSignal<PreviewMode>,
    reload: RwSignal<u64>,
    zoom: RwSignal<ZoomScale>,
) -> impl IntoView {
    let i18n = use_i18n();
    let document = move || {
        viewing.with(|path| {
            path.as_deref().is_some_and(|path| {
                matches!(PreviewKind::from_path(path), PreviewKind::Document(_))
            })
        })
    };
    let rendered_html = move || {
        mode.get() == PreviewMode::Rendered
            && viewing.with(|path| {
                path.as_deref().is_some_and(|path| {
                    PreviewKind::from_path(path) == PreviewKind::Document(DocumentFormat::Html)
                })
            })
    };
    view! {
        <div class="files-preview-controls">
            <Show when=document>
                <PreviewModeSelect mode />
            </Show>
            <Show when=rendered_html>
                <IconButton
                    compact=true
                    aria_label_signal=Signal::derive(move || {
                        t_string!(i18n, files.restore_original).to_owned()
                    })
                    on_click=Callback::new(move |()| {
                        reload.update(|revision| *revision = revision.wrapping_add(1));
                    })
                >
                    <LucideIcon icon=icondata::LuRotateCcw size=16 />
                </IconButton>
            </Show>
            <Show when=move || !zoom.get().is_actual()>
                <button
                    type="button"
                    class="files-preview-zoom-reset"
                    aria-label=move || t_string!(i18n, files.zoom_reset)
                    on:click=move |_| zoom.set(ZoomScale::ACTUAL)
                >
                    {move || format!("{}%", zoom.get().percent())}
                </button>
            </Show>
        </div>
    }
}

#[component]
fn PreviewModeSelect(mode: RwSignal<PreviewMode>) -> impl IntoView {
    let i18n = use_i18n();
    let options = Signal::derive(move || {
        vec![
            SelectOption::new(
                PreviewMode::Rendered.as_str(),
                t_string!(i18n, files.rendered),
                false,
            ),
            SelectOption::new(
                PreviewMode::Source.as_str(),
                t_string!(i18n, files.source),
                false,
            ),
        ]
    });
    let selected_value = Signal::derive(move || mode.get().as_str().to_owned());
    let selected_label = Signal::derive(move || match mode.get() {
        PreviewMode::Rendered => t_string!(i18n, files.rendered).to_owned(),
        PreviewMode::Source => t_string!(i18n, files.source).to_owned(),
    });

    view! {
        <BottomShelfHeaderSelect
            options
            selected_value
            selected_label
            aria_label=Signal::derive(move || t_string!(i18n, files.preview_mode).to_owned())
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
fn ImagePreview(path: String, name: String, zoom: RwSignal<ZoomScale>) -> impl IntoView {
    let i18n = use_i18n();
    let content = read_file::use_read_file(path);
    view! {
        {move || match content.get() {
            None => loading_view(i18n.get_locale()),
            Some(Ok(content)) => view! { <ImageBlob content name=name.clone() zoom /> }.into_any(),
            Some(Err(error)) => request_error_view(i18n.get_locale(), &error),
        }}
    }
}

#[component]
fn ImageBlob(content: Rc<FileContent>, name: String, zoom: RwSignal<ZoomScale>) -> impl IntoView {
    let i18n = use_i18n();
    match ObjectUrl::try_new(content.bytes(), content.content_type()) {
        Ok(object_url) => {
            let src = object_url.as_str().to_owned();
            on_cleanup(move || drop(object_url));
            view! { <ZoomableImage src name zoom /> }.into_any()
        }
        Err(error) => {
            log_error("creating an image preview URL failed", error);
            invalid_preview_view(i18n.get_locale())
        }
    }
}

/// Zoom styles are written directly so the scroller can measure the new size
/// within the same gesture frame.
#[component]
fn ZoomableImage(src: String, name: String, zoom: RwSignal<ZoomScale>) -> impl IntoView {
    let scroller = NodeRef::<html::Div>::new();
    let image = NodeRef::<html::Img>::new();
    use_scroll_zoom(
        scroller,
        IMAGE_ZOOM_RANGE,
        zoom,
        Callback::new(move |scale: ZoomScale| {
            if let Some(image) = image.get_untracked() {
                let _ = web_sys::HtmlElement::style(&image)
                    .set_property(IMAGE_ZOOM_PROPERTY, &scale.value().to_string());
            }
        }),
    );
    view! {
        <div node_ref=scroller class="files-image-preview">
            <img
                node_ref=image
                class="files-preview-image"
                src=src
                alt=name
                on:load=move |event| {
                    if let Some(image) = event
                        .target()
                        .and_then(|target| target.dyn_into::<web_sys::HtmlImageElement>().ok())
                    {
                        record_natural_width(&image);
                    }
                }
            />
        </div>
    }
}

/// Zoom scales from the fitted width, which never enlarges a small image beyond its natural size.
fn record_natural_width(image: &web_sys::HtmlImageElement) {
    let natural_width_px = image.natural_width();
    if natural_width_px > 0 {
        let _ = web_sys::HtmlElement::style(image).set_property(
            IMAGE_NATURAL_WIDTH_PROPERTY,
            &format!("{natural_width_px}px"),
        );
    }
}

#[component]
fn AudioPreview(path: String, name: String) -> impl IntoView {
    let i18n = use_i18n();
    let content = read_file::use_read_file(path.clone());
    view! {
        {move || match content.get() {
            None => loading_view(i18n.get_locale()),
            Some(Ok(content)) => {
                view! { <AudioPlayer content path=path.clone() name=name.clone() /> }.into_any()
            }
            Some(Err(error)) => request_error_view(i18n.get_locale(), &error),
        }}
    }
}

#[component]
fn AudioPlayer(content: Rc<FileContent>, path: String, name: String) -> impl IntoView {
    let i18n = use_i18n();
    let object_url = match ObjectUrl::try_new(content.bytes(), content.content_type()) {
        Ok(object_url) => object_url,
        Err(error) => {
            log_error("creating an audio preview URL failed", error);
            return invalid_preview_view(i18n.get_locale());
        }
    };
    let src = object_url.as_str().to_owned();
    on_cleanup(move || drop(object_url));
    let content = StoredValue::new_local(content);
    let playback_unsupported = RwSignal::new(false);
    view! {
        {move || {
            if playback_unsupported.get() {
                view! { <UnsupportedPreview content=content.get_value() path=path.clone() /> }
                    .into_any()
            } else {
                view! {
                    <div class="files-audio-preview">
                        <audio
                            class="files-preview-audio"
                            controls
                            src=src.clone()
                            aria-label=name.clone()
                            on:error=move |_| playback_unsupported.set(true)
                        />
                    </div>
                }
                    .into_any()
            }
        }}
    }
    .into_any()
}

#[component]
fn DocumentPreview(
    path: String,
    format: DocumentFormat,
    title: String,
    mode: RwSignal<PreviewMode>,
    reload: RwSignal<u64>,
    zoom: RwSignal<ZoomScale>,
    on_open_file: Callback<String>,
) -> impl IntoView {
    view! {
        {move || match (mode.get(), format) {
            (PreviewMode::Rendered, DocumentFormat::Html) => {
                view! { <RenderedHtmlPreview path=path.clone() title=title.clone() reload /> }
                    .into_any()
            }
            (PreviewMode::Rendered, DocumentFormat::Markdown) => {
                view! { <RenderedMarkdownPreview path=path.clone() zoom on_open_file /> }.into_any()
            }
            (PreviewMode::Source, _) => view! { <TextPreview path=path.clone() /> }.into_any(),
        }}
    }
}

#[component]
fn RenderedHtmlPreview(path: String, title: String, reload: RwSignal<u64>) -> impl IntoView {
    let i18n = use_i18n();
    let title = StoredValue::new(title);
    let computer = StoredValue::new(expect_context::<ComputerSelection>());
    let preview = LocalResource::new(move || {
        let _ = reload.get();
        let path = path.clone();
        async move { open_file_preview::open(&computer.get_value(), path).await }
    });
    view! {
        {move || match preview.get() {
            None => loading_view(i18n.get_locale()),
            Some(Ok((grant, path))) => {
                let title = title.get_value();
                view! {
                    <iframe
                        data-testid=test_ids::FILES_HTML_FRAME.value()
                        class="files-html-preview"
                        src=computer
                            .with_value(|computer| {
                                computer.url(&file_preview::mounted_url(&grant, &path))
                            })
                        sandbox=file_preview::SANDBOX_TOKENS
                        allow=file_preview::FRAME_PERMISSIONS
                        referrerpolicy="no-referrer"
                        title=td_string!(
                            i18n.get_locale(), files.rendered_preview, title = title.as_str()
                        )
                    ></iframe>
                }
                    .into_any()
            }
            Some(Err(error)) => request_error_view(i18n.get_locale(), &error),
        }}
    }
}

#[component]
fn RenderedMarkdownPreview(
    path: String,
    zoom: RwSignal<ZoomScale>,
    on_open_file: Callback<String>,
) -> impl IntoView {
    let i18n = use_i18n();
    let content = read_file::use_read_file(path.clone());
    view! {
        {move || match content.get() {
            None => loading_view(i18n.get_locale()),
            Some(Ok(content)) => {
                markdown_view(i18n.get_locale(), content, path.clone(), zoom, on_open_file)
            }
            Some(Err(error)) => request_error_view(i18n.get_locale(), &error),
        }}
    }
}

fn markdown_view(
    locale: Locale,
    content: Rc<FileContent>,
    path: String,
    zoom: RwSignal<ZoomScale>,
    on_open_file: Callback<String>,
) -> AnyView {
    let Some(text) = content.text_lossy() else {
        return view! { <UnsupportedPreview content path /> }.into_any();
    };
    if text.len() > MARKDOWN_RENDERED_BYTES_MAX {
        return view! {
            <StatusState
                message=td_string!(locale, files.markdown_too_large).to_owned()
                variant=StatusStateVariant::Neutral
            />
        }
        .into_any();
    }
    // Decoding rejects non-UTF-8 data, so lossy conversion kept every token offset.
    let document = render_markdown_html(
        &text,
        content.syntax_tokens().unwrap_or(&SyntaxTokens::default()),
        &path,
    );
    view! { <MarkdownPreview document on_open_file zoom /> }.into_any()
}

#[component]
fn TextPreview(path: String) -> impl IntoView {
    let i18n = use_i18n();
    let content = read_file::use_read_file(path.clone());

    view! {
        {move || match content.get() {
            None => loading_view(i18n.get_locale()),
            Some(Ok(content)) => {
                match content.source_document() {
                    Some(document) => view! { <SourcePreview document /> }.into_any(),
                    None => view! { <UnsupportedPreview content path=path.clone() /> }.into_any(),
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

#[component]
fn UnsupportedPreview(content: Rc<FileContent>, path: String) -> impl IntoView {
    let i18n = use_i18n();
    let object_url = ObjectUrl::try_new(content.bytes(), content.content_type()).ok();
    let download = object_url.as_ref().map(|url| url.as_str().to_owned());
    on_cleanup(move || drop(object_url));
    let name = file_name(&path);
    view! {
        <div class="files-preview-unavailable">
            <StatusState
                message=t_string!(i18n, files.binary_no_preview).to_owned()
                detail=Some(t_string!(i18n, files.binary_preview_help).to_owned())
                variant=StatusStateVariant::Neutral
            />
            <div class="files-preview-actions">
                {download
                    .map(|href| {
                        view! {
                            <a
                                class="ui-button"
                                data-variant="primary"
                                data-size="compact"
                                href=href
                                download=name
                            >
                                {move || t_string!(i18n, files.download)}
                            </a>
                        }
                    })} <CopyPathButton path />
            </div>
        </div>
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_kinds_match_extensions_case_insensitively() {
        for (path, kind) in [
            ("/x/shot.PNG", PreviewKind::Image),
            ("/x/pic.jpeg", PreviewKind::Image),
            ("/x/chime.OGG", PreviewKind::Audio),
            ("/x/voice.opus", PreviewKind::Audio),
            ("/x/song.mp3", PreviewKind::Audio),
            ("/x/report.HTM", PreviewKind::Document(DocumentFormat::Html)),
            (
                "/x/report.html",
                PreviewKind::Document(DocumentFormat::Html),
            ),
            (
                "/x/README.md",
                PreviewKind::Document(DocumentFormat::Markdown),
            ),
            (
                "/x/notes.Markdown",
                PreviewKind::Document(DocumentFormat::Markdown),
            ),
            ("/x/report.xhtml", PreviewKind::Text),
            ("/x/Makefile", PreviewKind::Text),
        ] {
            assert_eq!(PreviewKind::from_path(path), kind, "{path}");
        }
    }
}
