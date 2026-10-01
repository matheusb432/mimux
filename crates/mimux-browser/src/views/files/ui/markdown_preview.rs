//! Rendered Markdown with pane-local anchors and query-backed file images.

use leptos::{html, prelude::*};
use mimux_ui_contracts::test_ids;
use wasm_bindgen::JsCast as _;

use crate::{
    shared::{error::log_error, file::ObjectUrl},
    views::files::{
        markdown_html::{
            MARKDOWN_ANCHOR_ATTRIBUTE, MARKDOWN_FILE_ATTRIBUTE, MARKDOWN_IMAGE_ATTRIBUTE,
            MARKDOWN_TARGET_ATTRIBUTE, RenderedMarkdown,
        },
        read_file,
    },
};

#[component]
pub(super) fn MarkdownPreview(
    document: RenderedMarkdown,
    on_open_file: Callback<String>,
) -> impl IntoView {
    let pane = NodeRef::<html::Div>::new();
    let (html, images) = document.into_parts();

    view! {
        <div
            node_ref=pane
            data-testid=test_ids::FILES_MARKDOWN_PREVIEW.value()
            class="files-markdown-preview"
            inner_html=html
            on:click=move |event| {
                if let Some(pane) = pane.get_untracked() {
                    follow_link(&pane, &event, on_open_file);
                }
            }
        ></div>
        {images
            .into_iter()
            .enumerate()
            .map(|(index, path)| view! { <MarkdownImage pane index path /> })
            .collect_view()}
    }
}

#[component]
fn MarkdownImage(pane: NodeRef<html::Div>, index: usize, path: String) -> impl IntoView {
    let content = read_file::use_read_file(path);
    let object_url = StoredValue::new(None::<ObjectUrl>);
    on_cleanup(move || drop(object_url.try_update_value(Option::take)));
    Effect::new(move |_| {
        let (Some(pane), Some(Ok(content))) = (pane.get(), content.get()) else {
            return;
        };
        let url = match ObjectUrl::try_new(content.bytes(), content.content_type()) {
            Ok(url) => url,
            Err(error) => {
                log_error("creating a Markdown image URL failed", error);
                return;
            }
        };
        if let Ok(images) =
            pane.query_selector_all(&format!("[{MARKDOWN_IMAGE_ATTRIBUTE}=\"{index}\"]"))
        {
            for index in 0..images.length() {
                if let Some(image) = images
                    .item(index)
                    .and_then(|node| node.dyn_into::<web_sys::Element>().ok())
                {
                    let _ = image.set_attribute("src", url.as_str());
                }
            }
        }
        object_url.set_value(Some(url));
    });
}

/// Scrolls to the heading or footnote an in-document link targets, instead
/// of letting the link rewrite the app URL's fragment.
fn follow_link(
    pane: &web_sys::HtmlDivElement,
    event: &web_sys::MouseEvent,
    on_open_file: Callback<String>,
) {
    let Some(link) = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
        .and_then(|target| {
            target
                .closest(&format!(
                    "[{MARKDOWN_TARGET_ATTRIBUTE}], [{MARKDOWN_FILE_ATTRIBUTE}]"
                ))
                .ok()
                .flatten()
        })
    else {
        return;
    };
    event.prevent_default();
    if let Some(path) = link.get_attribute(MARKDOWN_FILE_ATTRIBUTE) {
        on_open_file.run(path);
        return;
    }
    let (Some(target), Ok(anchors)) = (
        link.get_attribute(MARKDOWN_TARGET_ATTRIBUTE),
        pane.query_selector_all(&format!("[{MARKDOWN_ANCHOR_ATTRIBUTE}]")),
    ) else {
        return;
    };
    let anchor = (0..anchors.length())
        .filter_map(|index| anchors.item(index)?.dyn_into::<web_sys::Element>().ok())
        .find(|anchor| {
            anchor.get_attribute(MARKDOWN_ANCHOR_ATTRIBUTE).as_deref() == Some(target.as_str())
        });
    if let Some(anchor) = anchor {
        let offset_px =
            anchor.get_bounding_client_rect().top() - pane.get_bounding_client_rect().top();
        pane.scroll_by_with_x_and_y(0.0, offset_px);
    }
}
