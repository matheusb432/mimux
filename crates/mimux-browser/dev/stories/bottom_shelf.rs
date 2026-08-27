use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    bottom_shelf::BottomShelf,
    button::{Button, ButtonVariant},
    preview::ComponentPreview,
};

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

#[variant]
fn interactive_closed() -> AnyView {
    bottom_shelf_preview(false)
}

#[variant]
fn open_on_mount() -> AnyView {
    bottom_shelf_preview(true)
}

/// Full-viewport modal shelf behavior through the production public API.
#[story(id = "bottom-shelf", name = "Bottom Shelf")]
const BOTTOM_SHELF: () = &[interactive_closed, open_on_mount];
