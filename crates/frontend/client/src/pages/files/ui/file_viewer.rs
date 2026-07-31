//! File viewer content presentation.

use leptos::prelude::*;

use super::super::{
    FilesPageState,
    api::{self, FileContent},
};
use crate::shared::ui::{AppBar, EmptyState, ScreenBody};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PreviewMode {
    #[default]
    Rendered,
    Source,
}

#[component]
pub(in crate::pages::files) fn FileViewer(
    path: String,
    viewing: RwSignal<Option<String>>,
) -> impl IntoView {
    let files_state = use_context::<FilesPageState>().expect("FilesPageState ctx");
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
        view! {
            <ScreenBody class="flex-1 overflow-hidden min-h-0 flex flex-col pt-1.5 px-3 pb-3.5">
                {body}
            </ScreenBody>
        }
        .into_any()
    } else {
        view! { <ScreenBody>{body}</ScreenBody> }.into_any()
    };

    view! {
        <div class="screen">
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
        </div>
    }
}

#[component]
fn PreviewModeControls(mode: RwSignal<PreviewMode>) -> impl IntoView {
    view! {
        <div
            class="ml-auto flex flex-none gap-0.5 rounded-[9px] border border-line bg-bg p-0.5"
            role="group"
            aria-label="HTML preview mode"
        >
            <button
                type="button"
                class="fshtml-rendered rounded-[7px] border border-transparent bg-transparent px-2 py-1.5 text-[11px] font-semibold text-dim cursor-pointer active:scale-[0.98] focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                class=(
                    "border-accent/40 bg-accent/15 text-accent",
                    move || { mode.get() == PreviewMode::Rendered },
                )
                aria-pressed=move || mode.get() == PreviewMode::Rendered
                on:click=move |_| mode.set(PreviewMode::Rendered)
            >
                "Rendered"
            </button>
            <button
                type="button"
                class="fshtml-source rounded-[7px] border border-transparent bg-transparent px-2 py-1.5 text-[11px] font-semibold text-dim cursor-pointer active:scale-[0.98] focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                class=(
                    "border-accent/40 bg-accent/15 text-accent",
                    move || { mode.get() == PreviewMode::Source },
                )
                aria-pressed=move || mode.get() == PreviewMode::Source
                on:click=move |_| mode.set(PreviewMode::Source)
            >
                "Source"
            </button>
        </div>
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
                        class="fshtml block w-full flex-1 min-h-0 rounded-[9px] border border-line bg-white"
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
            None => view! { <EmptyState>"loading…"</EmptyState> }.into_any(),
            Some(Ok(FileContent::Text(text))) => {
                view! {
                    <pre class="fspre font-mono text-[11.5px] leading-[1.5] whitespace-pre overflow-auto [-webkit-overflow-scrolling:touch] pt-2 px-1 pb-3.5 flex-1 min-h-0">
                        {text}
                    </pre>
                }
                    .into_any()
            }
            Some(Ok(FileContent::Binary)) => {
                view! { <EmptyState>"binary file — no preview"</EmptyState> }.into_any()
            }
            Some(Err(error)) => {
                view! {
                    <div class="text-danger text-[12.5px] text-center py-10">
                        {error.to_string()}
                    </div>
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
