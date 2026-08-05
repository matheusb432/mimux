//! File viewer content presentation.

use leptos::prelude::*;
use mimux_ui_contracts::test_ids;

use super::super::{
    FilesViewState,
    api::{self, FileContent},
};
use crate::shared::ui::{
    AppBar, Screen, ScreenBody, ScreenBodyPresentation, StatusState, StatusStateVariant,
    ToggleGroup, ToggleOption,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PreviewMode {
    #[default]
    Rendered,
    Source,
}

#[component]
pub(in crate::views::files) fn FileViewer(
    path: String,
    viewing: RwSignal<Option<String>>,
) -> impl IntoView {
    let files_state = expect_context::<FilesViewState>();
    let name = file_name(&path);
    let html = is_html_name(&path);
    let mode = RwSignal::new(PreviewMode::default());
    let body = if is_image_name(&path) {
        let src = api::read_file_url(&path);
        view! { <img class="max-w-full h-auto my-2.5 mx-auto" src=src alt=name.clone() /> }
            .into_any()
    } else if html {
        view! { <HtmlPreview path=path.clone() title=name.clone() mode=mode /> }.into_any()
    } else {
        view! { <TextPreview path /> }.into_any()
    };
    let content = if html {
        let viewer =
            view! { <ScreenBody presentation=ScreenBodyPresentation::Viewer>{body}</ScreenBody> };
        viewer.into_any()
    } else {
        view! { <ScreenBody>{body}</ScreenBody> }.into_any()
    };

    view! {
        <Screen>
            <AppBar
                title=name
                on_back=Callback::new(move |()| {
                    files_state.invalidate_listings();
                    viewing.set(None);
                })
                back_label="Back to file list"
            >
                {html.then(|| view! { <PreviewModeControls mode=mode /> })}
            </AppBar>
            {content}
        </Screen>
    }
}

#[component]
fn PreviewModeControls(mode: RwSignal<PreviewMode>) -> impl IntoView {
    view! {
        <ToggleGroup aria_label="HTML preview mode">
            <ToggleOption
                test_id=test_ids::FILES_RENDERED_MODE.value()
                selected=Signal::derive(move || mode.get() == PreviewMode::Rendered)
                on_click=Callback::new(move |()| mode.set(PreviewMode::Rendered))
            >
                "Rendered"
            </ToggleOption>
            <ToggleOption
                test_id=test_ids::FILES_SOURCE_MODE.value()
                selected=Signal::derive(move || mode.get() == PreviewMode::Source)
                on_click=Callback::new(move |()| mode.set(PreviewMode::Source))
            >
                "Source"
            </ToggleOption>
        </ToggleGroup>
    }
}

#[component]
fn HtmlPreview(path: String, title: String, mode: RwSignal<PreviewMode>) -> impl IntoView {
    let src = api::read_file_url(&path);

    view! {
        {move || match mode.get() {
            PreviewMode::Rendered => {
                view! {
                    <iframe
                        data-testid=test_ids::FILES_HTML_FRAME.value()
                        class="block w-full flex-1 min-h-0 rounded-lg border border-line bg-white"
                        src=src.clone()
                        sandbox=""
                        referrerpolicy="no-referrer"
                        title=format!("Rendered preview of {title}")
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
    let content = api::use_read_file(path);

    view! {
        {move || match content.get() {
            None => {
                view! { <StatusState message="loading..." variant=StatusStateVariant::Loading /> }
                    .into_any()
            }
            Some(Ok(FileContent::Text(text))) => {
                view! {
                    <pre
                        data-testid=test_ids::FILES_SOURCE_PREVIEW.value()
                        class="font-mono text-[11.5px] leading-[1.5] whitespace-pre overflow-auto [-webkit-overflow-scrolling:touch] pt-2 px-1 pb-3.5 flex-1 min-h-0"
                    >
                        {text}
                    </pre>
                }
                    .into_any()
            }
            Some(Ok(FileContent::Binary)) => {
                view! {
                    <StatusState
                        message="binary file - no preview"
                        variant=StatusStateVariant::Neutral
                    />
                }
                    .into_any()
            }
            Some(Err(error)) => {
                view! {
                    <StatusState message=error.to_string() variant=StatusStateVariant::Error />
                }
                    .into_any()
            }
        }}
    }
}

/// Returns the last path segment for the viewer title.
fn file_name(path: &str) -> String {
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
