//! File viewer content presentation.

use std::rc::Rc;

use leptos::{html, prelude::*};
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, read_file_error_message, use_i18n};
use mimux_models::{
    GatewayMachine,
    file_preview::{
        DocumentFormat, FilePreviewKind, markdown::MARKDOWN_RENDERED_BYTES_MAX,
        syntax_tokens::SyntaxTokens,
    },
};
use mimux_ui_contracts::test_ids;
use mimux_wire::file_preview::{self, FilePreviewRequest};
use wasm_bindgen::JsCast as _;

use crate::{
    shared::{
        device_time::device_time,
        error::log_error,
        file::ObjectUrl,
        grpc::{RequestError, report_request_error},
        ui::{
            bottom_shelf::{
                BottomShelf, BottomShelfHeaderSelect, BottomShelfHeaderStart, BottomShelfTitle,
            },
            file_size::format_file_size,
            file_system_browser::{FileNameLabel, file_name},
            icon_button::IconButton,
            lucide_icon::LucideIcon,
            select::SelectOption,
            status_state::{StatusState, StatusStateVariant},
        },
        zoom::{ZoomRange, ZoomScale, use_scroll_zoom},
    },
    views::{
        connections::gateway::Gateway,
        files::{
            markdown_html::render_markdown_html,
            open_file_preview, read_file,
            read_file::{FileContent, FileDataKind, FileLocation, FileReadExtent},
            ui::{
                copy_path::CopyPathButton, markdown_preview::MarkdownPreview,
                source_preview::SourcePreview,
            },
        },
    },
};

/// Double taps magnify enough to read small text in a screenshot.
const IMAGE_ZOOM_RANGE: ZoomRange = ZoomRange::new(1.0, 8.0, Some(2.5));
const IMAGE_ZOOM_PROPERTY: &str = "--files-image-zoom";
const IMAGE_NATURAL_WIDTH_PROPERTY: &str = "--files-image-natural-width";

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

/// Rendered HTML runs from the preview server of the box the app calls, `gateway`, so another
/// machine's HTML shows as source.
fn preview_kind(location: &FileLocation, gateway: &GatewayMachine) -> FilePreviewKind {
    match FilePreviewKind::from_path(&location.path) {
        FilePreviewKind::Document(DocumentFormat::Html)
            if !gateway.runs(location.host.as_ref()) =>
        {
            FilePreviewKind::Text
        }
        kind => kind,
    }
}

#[component]
fn FileViewer(
    location: FileLocation,
    mode: RwSignal<PreviewMode>,
    reload: RwSignal<u64>,
    zoom: RwSignal<ZoomScale>,
    on_open_file: Callback<String>,
) -> impl IntoView {
    let name = file_name(&location.path);
    let kind = preview_kind(&location, &expect_context::<Gateway>().machine_untracked());
    let extent = RwSignal::new(FileReadExtent::Preview);
    let body = match kind {
        FilePreviewKind::Image => view! { <ImagePreview location name zoom extent /> }.into_any(),
        FilePreviewKind::Audio => view! { <AudioPreview location name extent /> }.into_any(),
        FilePreviewKind::Document(format) => view! { <DocumentPreview location format title=name mode reload zoom extent on_open_file /> }
        .into_any(),
        FilePreviewKind::Text => view! { <TextPreview location extent /> }.into_any(),
    };
    // The rendered HTML frame paints its own background into the safe area.
    let fills_safe_area = move || {
        kind == FilePreviewKind::Document(DocumentFormat::Html)
            && mode.get() == PreviewMode::Rendered
    };
    view! {
        <div class="files-viewer" data-safe-area=move || (!fills_safe_area()).to_string()>
            {body}
        </div>
    }
}

#[component]
pub(crate) fn FileViewerShelf(
    viewing: RwSignal<Option<FileLocation>>,
    #[prop(optional)] on_dismissed: Option<Callback<()>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let mode = RwSignal::new(PreviewMode::default());
    let reload = RwSignal::new(0_u64);
    let zoom = RwSignal::new(ZoomScale::ACTUAL);
    let details_open = RwSignal::new(false);
    let open = Signal::derive(move || viewing.with(Option::is_some));
    let title = Signal::derive(move || {
        viewing.with(|location| {
            location
                .as_ref()
                .map_or_default(|location| file_name(&location.path))
        })
    });
    let close_label = Signal::derive(move || {
        let title = title.get();
        format!("{}: {title}", t_string!(i18n, common.close))
    });
    let gateway = expect_context::<Gateway>();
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
        viewing.update(|viewing| {
            if let Some(location) = viewing {
                *location = location.sibling(path);
            }
        });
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
                    on:click=move |_| details_open.update(bool::toggle)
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
                            .map(|FileLocation { host, path }| {
                                let shown_path = gateway
                                    .machine()
                                    .relative_host(host.as_ref())
                                    .map_or_else(|| path.clone(), |host| format!("{host}:{path}"));
                                view! {
                                    <div class="files-preview-details">
                                        <p class="files-preview-name">{file_name(&path)}</p>
                                        <p class="files-preview-path">{shown_path}</p>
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
                            .map(|location| {
                                view! { <FileViewer location mode reload zoom on_open_file /> }
                            })
                    }}
                </div>
            </div>
        </BottomShelf>
    }
}

#[component]
fn PreviewControls(
    viewing: RwSignal<Option<FileLocation>>,
    mode: RwSignal<PreviewMode>,
    reload: RwSignal<u64>,
    zoom: RwSignal<ZoomScale>,
) -> impl IntoView {
    let i18n = use_i18n();
    let gateway = expect_context::<Gateway>();
    let document = move || {
        viewing.with(|location| {
            location.as_ref().is_some_and(|location| {
                matches!(
                    preview_kind(location, &gateway.machine()),
                    FilePreviewKind::Document(_)
                )
            })
        })
    };
    let rendered_html = move || {
        mode.get() == PreviewMode::Rendered
            && viewing.with(|location| {
                location.as_ref().is_some_and(|location| {
                    preview_kind(location, &gateway.machine())
                        == FilePreviewKind::Document(DocumentFormat::Html)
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
fn ImagePreview(
    location: FileLocation,
    name: String,
    zoom: RwSignal<ZoomScale>,
    extent: RwSignal<FileReadExtent>,
) -> impl IntoView {
    let i18n = use_i18n();
    let content = read_file::use_read_file(location, extent.into());
    view! {
        {move || match content.get() {
            None => loading_view(i18n.get_locale()),
            Some(Ok(content)) => {
                let downscaled = (content.data_kind() == FileDataKind::DownscaledImage)
                    .then(|| {
                        view! {
                            <PartialReadNotice
                                message=t_string!(i18n, files.preview_downscaled_image).to_owned()
                                action=t_string!(i18n, files.load_full_resolution).to_owned()
                                extent
                            />
                        }
                    });
                view! {
                    {downscaled}
                    <ImageBlob content name=name.clone() zoom />
                }
                    .into_any()
            }
            Some(Err(error)) => request_error_view(i18n.get_locale(), &error),
        }}
    }
}

/// Offers the whole file when a preview shows only part of it.
#[component]
fn PartialReadNotice(
    message: String,
    action: String,
    extent: RwSignal<FileReadExtent>,
) -> impl IntoView {
    view! {
        <div class="files-preview-partial" role="status">
            <span>{message}</span>
            <button
                type="button"
                class="ui-button"
                data-variant="secondary"
                data-size="compact"
                on:click=move |_| extent.set(FileReadExtent::Whole)
            >
                {action}
            </button>
        </div>
    }
}

fn partial_text_notice(
    locale: Locale,
    content: &FileContent,
    extent: RwSignal<FileReadExtent>,
) -> Option<AnyView> {
    if content.data_kind() != FileDataKind::Start {
        return None;
    }
    let shown = format_file_size(u64::try_from(content.bytes().len()).unwrap_or(u64::MAX));
    let size = content
        .size_bytes()
        .map_or_else(String::new, format_file_size);
    Some(
        view! {
            <PartialReadNotice
                message=td_string!(
                    locale, files.preview_partial_text, shown = shown.as_str(), size = size.as_str()
                )
                    .to_string()
                action=td_string!(locale, files.load_full_file).to_owned()
                extent
            />
        }
        .into_any(),
    )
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

/// Plays this machine's audio through the HTTP range URL, so the player loads only what it plays;
/// another host's audio, and audio of a computer the app reaches with a bearer credential, which
/// the URL cannot carry, is read whole.
#[component]
fn AudioPreview(
    location: FileLocation,
    name: String,
    extent: RwSignal<FileReadExtent>,
) -> impl IntoView {
    let gateway = expect_context::<Gateway>();
    if !gateway.machine_untracked().runs(location.host.as_ref()) || gateway.uses_bearer_credential()
    {
        return view! { <ReadAudioPreview location name /> }.into_any();
    }
    let src = gateway.url(
        &FilePreviewRequest {
            path: location.path.clone(),
        }
        .url(),
    );
    let playback_unsupported = RwSignal::new(false);
    let location = StoredValue::new(location);
    view! {
        {move || {
            if playback_unsupported.get() {
                view! { <UnsupportedPreview location=location.get_value() extent /> }.into_any()
            } else {
                view! {
                    <div class="files-audio-preview">
                        <audio
                            class="files-preview-audio"
                            controls
                            preload="metadata"
                            crossorigin="use-credentials"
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
fn ReadAudioPreview(location: FileLocation, name: String) -> impl IntoView {
    let i18n = use_i18n();
    let extent = RwSignal::new(FileReadExtent::Whole);
    let content = read_file::use_read_file(location.clone(), extent.into());
    let location = StoredValue::new(location);
    view! {
        {move || match content.get() {
            None => loading_view(i18n.get_locale()),
            Some(Ok(content)) => {
                view! {
                    <AudioPlayer content location=location.get_value() name=name.clone() extent />
                }
                    .into_any()
            }
            Some(Err(error)) => request_error_view(i18n.get_locale(), &error),
        }}
    }
}

#[component]
fn AudioPlayer(
    content: Rc<FileContent>,
    location: FileLocation,
    name: String,
    extent: RwSignal<FileReadExtent>,
) -> impl IntoView {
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
    let location = StoredValue::new(location);
    let playback_unsupported = RwSignal::new(false);
    view! {
        {move || {
            if playback_unsupported.get() {
                view! { <UnsupportedPreview location=location.get_value() extent /> }.into_any()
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
    location: FileLocation,
    format: DocumentFormat,
    title: String,
    mode: RwSignal<PreviewMode>,
    reload: RwSignal<u64>,
    zoom: RwSignal<ZoomScale>,
    extent: RwSignal<FileReadExtent>,
    on_open_file: Callback<String>,
) -> impl IntoView {
    view! {
        {move || match (mode.get(), format) {
            (PreviewMode::Rendered, DocumentFormat::Html) => {
                view! {
                    <RenderedHtmlPreview path=location.path.clone() title=title.clone() reload />
                }
                    .into_any()
            }
            (PreviewMode::Rendered, DocumentFormat::Markdown) => {
                view! {
                    <RenderedMarkdownPreview location=location.clone() zoom extent on_open_file />
                }
                    .into_any()
            }
            (PreviewMode::Source, _) => {
                view! { <TextPreview location=location.clone() extent /> }.into_any()
            }
        }}
    }
}

#[component]
fn RenderedHtmlPreview(path: String, title: String, reload: RwSignal<u64>) -> impl IntoView {
    let i18n = use_i18n();
    let title = StoredValue::new(title);
    let gateway = expect_context::<Gateway>();
    let preview = LocalResource::new(move || {
        let _ = reload.get();
        let path = path.clone();
        // A move to another box, or another credential, opens the preview anew.
        gateway.generation();
        gateway.credential_generation();
        async move { open_file_preview::open(gateway, path).await }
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
                        src=gateway.url(&file_preview::mounted_url(&grant, &path))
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
    location: FileLocation,
    zoom: RwSignal<ZoomScale>,
    extent: RwSignal<FileReadExtent>,
    on_open_file: Callback<String>,
) -> impl IntoView {
    let i18n = use_i18n();
    let content = read_file::use_read_file(location.clone(), extent.into());
    view! {
        {move || match content.get() {
            None => loading_view(i18n.get_locale()),
            Some(Ok(content)) => {
                let notice = partial_text_notice(i18n.get_locale(), &content, extent);
                let markdown = markdown_view(
                    i18n.get_locale(),
                    &content,
                    location.clone(),
                    zoom,
                    extent,
                    on_open_file,
                );
                view! {
                    {notice}
                    {markdown}
                }
                    .into_any()
            }
            Some(Err(error)) => request_error_view(i18n.get_locale(), &error),
        }}
    }
}

fn markdown_view(
    locale: Locale,
    content: &FileContent,
    location: FileLocation,
    zoom: RwSignal<ZoomScale>,
    extent: RwSignal<FileReadExtent>,
    on_open_file: Callback<String>,
) -> AnyView {
    let Some(text) = content.text_lossy() else {
        return view! { <UnsupportedPreview location extent /> }.into_any();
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
        &location.path,
    );
    view! { <MarkdownPreview document location on_open_file zoom /> }.into_any()
}

#[component]
fn TextPreview(location: FileLocation, extent: RwSignal<FileReadExtent>) -> impl IntoView {
    let i18n = use_i18n();
    let content = read_file::use_read_file(location.clone(), extent.into());
    let location = StoredValue::new(location);

    view! {
        {move || match content.get() {
            None => loading_view(i18n.get_locale()),
            Some(Ok(content)) => {
                match content.source_document() {
                    Some(document) => {
                        let notice = partial_text_notice(i18n.get_locale(), &content, extent);
                        view! {
                            {notice}
                            <SourcePreview document />
                        }
                            .into_any()
                    }
                    None => {
                        view! { <UnsupportedPreview location=location.get_value() extent /> }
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

/// Offers a file no preview shows for download, loading its bytes only when asked.
#[component]
fn UnsupportedPreview(location: FileLocation, extent: RwSignal<FileReadExtent>) -> impl IntoView {
    let i18n = use_i18n();
    let name = file_name(&location.path);
    let path = location.path.clone();
    let content = read_file::use_read_file(location, extent.into());
    let download = move || match content.get() {
        Some(Ok(content)) if content.data_kind() == FileDataKind::Whole => {
            Some(view! { <DownloadLink content name=name.clone() /> }.into_any())
        }
        Some(Ok(content)) => {
            let size = content
                .size_bytes()
                .map_or_else(String::new, format_file_size);
            let label = td_string!(
                i18n.get_locale(),
                files.load_file_for_download,
                size = size.as_str()
            )
            .to_string();
            Some(
                view! {
                    <button
                        type="button"
                        class="ui-button"
                        data-variant="primary"
                        data-size="compact"
                        on:click=move |_| extent.set(FileReadExtent::Whole)
                    >
                        {label}
                    </button>
                }
                .into_any(),
            )
        }
        Some(Err(error)) => Some(request_error_view(i18n.get_locale(), &error)),
        None => None,
    };
    view! {
        <div class="files-preview-unavailable">
            <StatusState
                message=t_string!(i18n, files.binary_no_preview).to_owned()
                detail=Some(t_string!(i18n, files.binary_preview_help).to_owned())
                variant=StatusStateVariant::Neutral
            />
            <div class="files-preview-actions">{download} <CopyPathButton path /></div>
        </div>
    }
}

#[component]
fn DownloadLink(content: Rc<FileContent>, name: String) -> impl IntoView {
    let i18n = use_i18n();
    let object_url = match ObjectUrl::try_new(content.bytes(), content.content_type()) {
        Ok(object_url) => object_url,
        Err(error) => {
            log_error("creating a download URL failed", error);
            return invalid_preview_view(i18n.get_locale());
        }
    };
    let href = object_url.as_str().to_owned();
    on_cleanup(move || drop(object_url));
    view! {
        <a class="ui-button" data-variant="primary" data-size="compact" href=href download=name>
            {move || t_string!(i18n, files.download)}
        </a>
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
                |locale, error| read_file_error_message(locale, error, device_time(locale)),
            )
            variant=StatusStateVariant::Error
        />
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use mimux_models::{MachineName, RemoteHost};

    use super::*;

    #[test]
    fn another_hosts_html_previews_as_source() {
        let local = FileLocation::local("/srv/page.html".to_owned());
        let remote = FileLocation {
            host: Some(RemoteHost::try_new("laptop".to_owned()).unwrap()),
            ..local.clone()
        };
        let gateway = GatewayMachine::new(Some(MachineName::try_new("tower".to_owned()).unwrap()));
        assert_eq!(
            preview_kind(&local, &gateway),
            FilePreviewKind::Document(DocumentFormat::Html)
        );
        assert_eq!(preview_kind(&remote, &gateway), FilePreviewKind::Text);
        assert_eq!(
            preview_kind(&remote.sibling("/srv/notes.md".to_owned()), &gateway),
            FilePreviewKind::Document(DocumentFormat::Markdown)
        );
        let on_gateway = FileLocation {
            host: Some(RemoteHost::try_new("tower".to_owned()).unwrap()),
            ..local
        };
        assert_eq!(
            preview_kind(&on_gateway, &gateway),
            FilePreviewKind::Document(DocumentFormat::Html),
            "a file a session on the box the app calls names renders there"
        );
    }
}
