use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    preview::ComponentPreview,
    shared::ui::{
        bottom_shelf::{BottomShelf, BottomShelfHeaderSelect, BottomShelfHeaderStart},
        button::{Button, ButtonVariant},
        select::SelectOption,
    },
};

const HTML_PREVIEW_FILE_NAME: &str = "2026-09-03T03-50-17-110413933Z-eace4e0.html";

fn bottom_shelf_preview(open_initial: bool) -> AnyView {
    let open = RwSignal::new(open_initial);

    view! {
        <ComponentPreview>
            <Button on_click=Callback::new(move |()| open.set(true))>"Open bottom shelf"</Button>
            <BottomShelf
                open
                title=Signal::derive(|| "Preview document".to_owned())
                close_label=Signal::derive(|| "Close preview document".to_owned())
                on_dismiss=Callback::new(move |()| open.set(false))
            >
                {move || {
                    view! {
                        <div data-component-preview-shelf-content>
                            <div>
                                <h3 class="text-lg font-bold">"Preview document"</h3>
                                <p>
                                    "The production shelf owns its portal, focus trap, motion, and drag-to-dismiss behavior."
                                </p>
                            </div>
                            <Button
                                variant=ButtonVariant::Secondary
                                on_click=Callback::new(move |()| open.set(false))
                            >
                                "Close shelf"
                            </Button>
                        </div>
                    }
                }}
            </BottomShelf>
        </ComponentPreview>
    }
    .into_any()
}

fn html_file_preview() -> AnyView {
    let open = RwSignal::new(true);
    let preview_mode = RwSignal::new("rendered".to_owned());
    let preview_options = Signal::derive(|| {
        vec![
            SelectOption::new("rendered", "Rendered", false),
            SelectOption::new("source", "Source", false),
        ]
    });
    let selected_label = Signal::derive(move || match preview_mode.get().as_str() {
        "source" => "Source".to_owned(),
        _ => "Rendered".to_owned(),
    });

    view! {
        <ComponentPreview>
            <Button on_click=Callback::new(move |()| {
                open.set(true);
            })>"Open long HTML filename"</Button>
            <BottomShelf
                open
                title=Signal::derive(|| HTML_PREVIEW_FILE_NAME.to_owned())
                close_label=Signal::derive(|| format!("Close {HTML_PREVIEW_FILE_NAME}"))
                on_dismiss=Callback::new(move |()| open.set(false))
            >
                <BottomShelfHeaderStart slot:header_start>
                    <BottomShelfHeaderSelect
                        options=preview_options
                        selected_value=preview_mode.into()
                        selected_label
                        aria_label=Signal::derive(|| "HTML preview mode".to_owned())
                        on_change=Callback::new(move |value| preview_mode.set(value))
                    />
                </BottomShelfHeaderStart>
                <div class="flex h-full min-h-0 flex-col">
                    {move || {
                        if preview_mode.get() == "source" {
                            view! {
                                <pre class="min-h-0 flex-1 overflow-auto whitespace-pre px-4 py-3 font-mono text-xs leading-normal">
                                    {"<!doctype html>\n<html>\n  <body>\n    <h1>Release report</h1>\n    <p>14 checks passed.</p>\n  </body>\n</html>"}
                                </pre>
                            }
                                .into_any()
                        } else {
                            view! {
                                <article class="min-h-0 flex-1 overflow-auto bg-document px-6 py-8 text-zinc-900">
                                    <p class="text-xs font-semibold text-zinc-500">
                                        "September 3, 2026"
                                    </p>
                                    <h3 class="mt-2 text-2xl font-bold tracking-tight">
                                        "Release report"
                                    </h3>
                                    <p class="mt-4 max-w-sm text-sm leading-6 text-zinc-700">
                                        "All 14 checks passed. The document now occupies the complete viewer surface."
                                    </p>
                                </article>
                            }
                                .into_any()
                        }
                    }}
                </div>
            </BottomShelf>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn interactive_closed() -> AnyView {
    bottom_shelf_preview(false)
}

#[variant]
fn open_on_mount() -> AnyView {
    bottom_shelf_preview(true)
}

#[variant]
fn html_file() -> AnyView {
    html_file_preview()
}

/// Full-viewport modal shelf behavior through the production public API.
#[story(id = "bottom-shelf", name = "Bottom Shelf")]
const BOTTOM_SHELF: () = &[interactive_closed, open_on_mount, html_file];
