use std::time::Duration;

use biji_ui::components::drawer;
use leptos::{context::Provider, html, prelude::*};
use mimux_ui_contracts::test_ids;

pub(super) const DIALOG_HIDE_DELAY: Duration = Duration::from_millis(150);
pub(super) const DIALOG_SCRIM_CLASS: &str = "ui-dialog-scrim";
pub(super) const DIALOG_SHOW_CLASS: &str = "ui-dialog-show";
pub(super) const DIALOG_HIDE_CLASS: &str = "ui-dialog-hide";

/// Selects the layout participation of a [`DialogRoot`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DialogRootPresentation {
    /// Leaves layout to the root's children.
    #[default]
    Contents,
    /// Fills the available flexible row space.
    Flexible,
}

/// Selects the visual treatment of a [`DialogTrigger`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DialogTriggerPresentation {
    /// Renders a compact dashed action inside an existing row.
    CompactDashed,
    /// Renders a square bordered icon action.
    IconTile,
    /// Renders a full-width dashed action.
    FullWidthDashed,
}

/// Owns open state for a dialog and exposes its close operation to descendants.
#[derive(Clone, Copy)]
pub struct DialogControl {
    open: RwSignal<bool>,
    trigger_test_id: StoredValue<Option<String>>,
}

impl DialogControl {
    pub(super) fn new(open: RwSignal<bool>) -> Self {
        Self {
            open,
            trigger_test_id: StoredValue::new(None),
        }
    }

    pub(super) fn trigger_test_id(self) -> StoredValue<Option<String>> {
        self.trigger_test_id
    }

    pub(super) fn set_trigger_test_id(self, test_id: String) {
        self.trigger_test_id.set_value(Some(test_id));
    }

    /// Reports whether the dialog is open.
    pub fn is_open(self) -> bool {
        self.open.get()
    }

    /// Closes the dialog and lets the focus-return effect restore the trigger.
    pub fn close(self) {
        self.open.set(false);
    }

    /// Opens the dialog and records the trigger used for focus restoration.
    pub fn open_from_trigger(self, trigger_test_id: String) {
        self.set_trigger_test_id(trigger_test_id);
        self.open.set(true);
    }
}

/// Returns the dialog controller provided by the nearest dialog root.
pub fn use_dialog_control() -> DialogControl {
    expect_context::<DialogControl>()
}

/// Restores focus to a dialog trigger after a state-driven close.
#[component]
pub(super) fn DialogFocusReturn(
    open: RwSignal<bool>,
    boundary: NodeRef<html::Div>,
    trigger_test_id: StoredValue<Option<String>>,
) -> impl IntoView {
    #[cfg(not(target_arch = "wasm32"))]
    let _ = boundary;
    #[cfg(not(target_arch = "wasm32"))]
    let _ = trigger_test_id;

    Effect::new(move |open_previous| {
        let open_current = open.get();
        if open_previous == Some(true) && !open_current {
            // State-driven closes bypass Biji's close button, so restore this root's trigger.
            #[cfg(target_arch = "wasm32")]
            if let Some(boundary) = boundary.get()
                && let Some(test_id) = trigger_test_id.get_value()
            {
                use wasm_bindgen::JsCast;

                let selector = format!(r#"button[data-testid="{test_id}"]"#);
                let trigger = boundary
                    .query_selector(&selector)
                    .ok()
                    .flatten()
                    .or_else(|| {
                        boundary
                            .owner_document()?
                            .query_selector(&selector)
                            .ok()
                            .flatten()
                    });
                if let Some(trigger) = trigger
                    && let Ok(trigger) = trigger.dyn_into::<web_sys::HtmlElement>()
                {
                    let _ = trigger.focus();
                }
            }
        }
        open_current
    });
}

/// Provides dialog state, trigger focus management, and caller-owned trigger content.
/// A caller may supply `open` when an application event opens the dialog without a trigger.
#[component]
pub fn DialogRoot(
    children: ChildrenFn,
    #[prop(optional)] presentation: DialogRootPresentation,
    #[prop(optional)] open: Option<RwSignal<bool>>,
) -> impl IntoView {
    let open = open.unwrap_or_else(|| RwSignal::new(false));
    let boundary = NodeRef::<html::Div>::new();
    let dialog = DialogControl::new(open);
    let trigger_test_id = dialog.trigger_test_id();
    let contents = presentation == DialogRootPresentation::Contents;
    let flexible = presentation == DialogRootPresentation::Flexible;

    view! {
        <drawer::Root
            open
            side=drawer::DrawerSide::Bottom
            hide_delay=DIALOG_HIDE_DELAY
            class="contents"
        >
            {
                let children = children.clone();
                view! {
                    <Provider value=dialog>
                        <DialogFocusReturn open boundary trigger_test_id />
                        <div node_ref=boundary class:contents=contents class:flex-1=flexible>
                            {children()}
                        </div>
                    </Provider>
                }
            }
        </drawer::Root>
    }
}

/// Renders the element that opens a [`DialogRoot`].
#[component]
pub fn DialogTrigger(
    children: Children,
    presentation: DialogTriggerPresentation,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    let compact_dashed = presentation == DialogTriggerPresentation::CompactDashed;
    let icon_tile = presentation == DialogTriggerPresentation::IconTile;
    let full_width_dashed = presentation == DialogTriggerPresentation::FullWidthDashed;
    let test_id = test_id.unwrap_or_else(|| test_ids::DIALOG_TRIGGER.value().to_owned());
    let dialog = use_dialog_control();
    dialog.set_trigger_test_id(test_id.clone());

    view! {
        <DialogTriggerButton
            aria_label
            test_id
            {..}
            class:ui-dialog-trigger-compact=compact_dashed
            class:ui-dialog-trigger-icon=icon_tile
            class:ui-dialog-trigger-full=full_width_dashed
        >
            {children()}
        </DialogTriggerButton>
    }
}

#[component]
fn DialogTriggerButton(
    children: Children,
    aria_label: Option<String>,
    test_id: String,
) -> impl IntoView {
    view! {
        <drawer::Trigger class="ui-dialog-trigger" {..} data-testid=test_id aria-label=aria_label>
            {children()}
        </drawer::Trigger>
    }
}

/// Closes the current dialog through its shared controller.
#[component]
pub fn DialogCloseButton(
    #[prop(into)] label: String,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional)] on_close: Option<Callback<()>>,
) -> impl IntoView {
    let dialog = use_dialog_control();
    view! {
        <super::super::icon_button::IconButton
            aria_label=label
            disabled
            on_click=Callback::new(move |()| {
                if let Some(on_close) = on_close {
                    on_close.run(());
                }
                dialog.close();
            })
        >

            <super::super::lucide_icon::LucideIcon icon=icondata::LuX size=24 />
        </super::super::icon_button::IconButton>
    }
}
