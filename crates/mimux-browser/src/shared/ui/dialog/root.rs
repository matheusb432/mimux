use std::sync::atomic::{AtomicUsize, Ordering};

use leptos::{context::Provider, html, prelude::*};
use mimux_ui_contracts::test_ids;

static DIALOG_ID: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DialogRootPresentation {
    #[default]
    Contents,
    Flexible,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DialogTriggerPresentation {
    CompactDashed,
    IconTile,
    FullWidthDashed,
}

#[derive(Clone, Copy)]
pub struct DialogControl {
    pub(super) open: RwSignal<bool>,
    pub(super) id: StoredValue<String>,
    boundary: NodeRef<html::Div>,
    trigger_test_id: StoredValue<Option<String>>,
}

impl DialogControl {
    pub fn is_open(self) -> bool {
        self.open.get()
    }
    pub fn close(self) {
        self.open.set(false);
    }

    pub fn open_from_trigger(self, trigger_test_id: String) {
        self.trigger_test_id.set_value(Some(trigger_test_id));
        self.open.set(true);
    }

    pub(super) fn restore_focus(self) {
        {
            use wasm_bindgen::JsCast;
            let Some(test_id) = self.trigger_test_id.get_value() else {
                return;
            };
            let selector = format!(r#"button[data-testid="{test_id}"]"#);
            let trigger = self
                .boundary
                .get()
                .and_then(|boundary| boundary.query_selector(&selector).ok().flatten())
                .or_else(|| document().query_selector(&selector).ok().flatten());
            if let Some(trigger) =
                trigger.and_then(|trigger| trigger.dyn_into::<web_sys::HtmlElement>().ok())
            {
                let _ = trigger.focus();
            }
        }
    }
}

pub fn use_dialog_control() -> DialogControl {
    expect_context::<DialogControl>()
}

/// Owns dialog state without installing document listeners for closed dialogs.
#[component]
pub fn DialogRoot(
    children: ChildrenFn,
    #[prop(optional)] presentation: DialogRootPresentation,
    #[prop(optional)] open: Option<RwSignal<bool>>,
    #[prop(optional, into)] trigger_test_id: Option<String>,
) -> impl IntoView {
    let boundary = NodeRef::new();
    let dialog = DialogControl {
        open: open.unwrap_or_else(|| RwSignal::new(false)),
        id: StoredValue::new(format!(
            "mimux-dialog-{}",
            DIALOG_ID.fetch_add(1, Ordering::Relaxed)
        )),
        boundary,
        trigger_test_id: StoredValue::new(trigger_test_id),
    };
    view! {
        <Provider value=dialog>
            <div
                node_ref=boundary
                class:ui-dialog-root-contents=presentation == DialogRootPresentation::Contents
                class:ui-dialog-root-flexible=presentation == DialogRootPresentation::Flexible
            >
                {children()}
            </div>
        </Provider>
    }
}

#[component]
pub fn DialogTrigger(
    children: Children,
    presentation: DialogTriggerPresentation,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    let dialog = use_dialog_control();
    let test_id = test_id.unwrap_or_else(|| test_ids::DIALOG_TRIGGER.value().to_owned());
    let trigger = test_id.clone();
    view! {
        <button
            type="button"
            class="ui-dialog-trigger"
            class:ui-dialog-trigger-compact=presentation == DialogTriggerPresentation::CompactDashed
            class:ui-dialog-trigger-icon=presentation == DialogTriggerPresentation::IconTile
            class:ui-dialog-trigger-full=presentation == DialogTriggerPresentation::FullWidthDashed
            data-testid=test_id
            aria-label=aria_label
            aria-haspopup="dialog"
            aria-expanded=move || dialog.is_open().to_string()
            aria-controls=dialog.id.get_value()
            on:click=move |_| dialog.open_from_trigger(trigger.clone())
        >
            {children()}
        </button>
    }
}
