use std::time::Duration;

use biji_ui::components::drawer;
use leptos::{context::Provider, html, prelude::*};
use mimux_ui_contracts::test_ids;

use super::super::{Button, ButtonVariant};

pub(super) const DIALOG_HIDE_DELAY: Duration = Duration::from_millis(150);
pub(super) const DIALOG_SCRIM_CLASS: &str = "fixed inset-0 z-(--z-dialog-scrim) bg-scrim transition-opacity duration-150 motion-reduce:transition-none";
pub(super) const DIALOG_SHOW_CLASS: &str = "pointer-events-auto opacity-100";
pub(super) const DIALOG_HIDE_CLASS: &str = "pointer-events-none opacity-0";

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
    /// Renders an app-bar icon action.
    HeaderIcon,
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
                if let Ok(Some(trigger)) = boundary.query_selector(&selector)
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
#[component]
pub fn DialogRoot(
    children: ChildrenFn,
    #[prop(optional)] presentation: DialogRootPresentation,
) -> impl IntoView {
    let open = RwSignal::new(false);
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
    let header_icon = presentation == DialogTriggerPresentation::HeaderIcon;
    let test_id = test_id.unwrap_or_else(|| test_ids::DIALOG_TRIGGER.value().to_owned());
    let dialog = use_dialog_control();
    dialog.set_trigger_test_id(test_id.clone());

    view! {
        <DialogTriggerButton
            compact_dashed
            icon_tile
            full_width_dashed
            header_icon
            aria_label
            test_id
            {..}
            class:min-h-touch-target=compact_dashed || full_width_dashed
            class:border-dashed=compact_dashed || full_width_dashed
            class:px-3=compact_dashed || full_width_dashed
            class:text-center=compact_dashed || full_width_dashed
            class:font-semibold=compact_dashed || full_width_dashed
            class=("hover:border-accent", compact_dashed || full_width_dashed)
            class:grid=icon_tile || header_icon
            class:place-items-center=icon_tile || header_icon
            class=("hover:bg-surface2", icon_tile || header_icon)
            class:bg-surface=icon_tile || full_width_dashed || header_icon
            class=("focus:outline-none", icon_tile || full_width_dashed || header_icon)
            class=("focus-visible:ring-2", icon_tile || full_width_dashed || header_icon)
            class=("focus-visible:ring-accent", icon_tile || full_width_dashed || header_icon)
            class=("rounded-xl", full_width_dashed || header_icon)
            class=("text-accent", compact_dashed || header_icon)
        >
            {children()}
        </DialogTriggerButton>
    }
}

#[component]
fn DialogTriggerButton(
    children: Children,
    compact_dashed: bool,
    icon_tile: bool,
    full_width_dashed: bool,
    header_icon: bool,
    aria_label: Option<String>,
    test_id: String,
) -> impl IntoView {
    view! {
        <drawer::Trigger
            class="border border-line cursor-pointer"
            {..}
            data-testid=test_id
            aria-label=aria_label
            class:shrink-0=compact_dashed
            class:rounded-lg=compact_dashed
            class:bg-transparent=compact_dashed
            class=("py-1.5", compact_dashed)
            class:text-xs=compact_dashed
            class:h-touch-target=icon_tile
            class:w-touch-target=icon_tile
            class:rounded-md=icon_tile
            class:text-text=icon_tile
            class:w-full=full_width_dashed
            class:py-3=full_width_dashed
            class:text-sm=full_width_dashed
            class:text-dim=full_width_dashed
            class=("hover:text-text", full_width_dashed)
            class:ml-auto=header_icon
            class:h-11=header_icon
            class:w-11=header_icon
            class:flex-none=header_icon
            class=("active:scale-95", header_icon)
        >
            {children()}
        </drawer::Trigger>
    }
}

/// Closes the current dialog through its shared controller.
#[component]
pub fn DialogCloseButton(children: Children) -> impl IntoView {
    let dialog = use_dialog_control();

    view! {
        <Button variant=ButtonVariant::Secondary on_click=Callback::new(move |()| dialog.close())>
            {children()}
        </Button>
    }
}
