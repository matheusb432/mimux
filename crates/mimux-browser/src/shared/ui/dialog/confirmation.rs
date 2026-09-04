use biji_ui::components::alert_dialog;
use leptos::{context::Provider, html, portal::Portal, prelude::*};
use mimux_ui_contracts::test_ids;

use super::{
    super::button::{Button, ButtonVariant},
    modal::{
        DIALOG_DESCRIPTION_CLASS, DIALOG_MODAL_SURFACE_CLASS, DIALOG_MODAL_VIEWPORT_CLASS,
        DIALOG_TITLE_CLASS,
    },
    root::{
        DIALOG_HIDE_CLASS, DIALOG_HIDE_DELAY, DIALOG_SCRIM_CLASS, DIALOG_SHOW_CLASS, DialogControl,
        DialogFocusReturn, use_dialog_control,
    },
};

/// Selects the visual treatment of a [`ConfirmationDialogTrigger`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConfirmationDialogTriggerPresentation {
    /// Renders a compact labeled destructive action.
    DangerAction,
    /// Renders the compact icon action used inside a tab.
    TabClose,
}

/// Provides alert-dialog state and focus-return behavior for confirmation content.
///
/// Supply `trigger_test_id` when application state opens the dialog from a custom trigger.
#[component]
pub fn ConfirmationDialog(
    children: ChildrenFn,
    #[prop(optional)] open: Option<RwSignal<bool>>,
    #[prop(optional, into)] trigger_test_id: Option<String>,
) -> impl IntoView {
    let open = open.unwrap_or_else(|| RwSignal::new(false));
    let boundary = NodeRef::<html::Div>::new();
    let dialog = DialogControl::new(open);
    dialog.set_trigger_test_id(
        trigger_test_id.unwrap_or_else(|| test_ids::DIALOG_CONFIRMATION_TRIGGER.value().to_owned()),
    );
    let trigger_test_id = dialog.trigger_test_id();

    view! {
        <alert_dialog::Root open hide_delay=DIALOG_HIDE_DELAY class="contents">
            <Provider value=dialog>
                <DialogFocusReturn open boundary trigger_test_id />
                <div node_ref=boundary class="contents">
                    {children()}
                </div>
            </Provider>
        </alert_dialog::Root>
    }
}

/// Renders the trigger that opens a [`ConfirmationDialog`].
#[component]
pub fn ConfirmationDialogTrigger(
    children: Children,
    presentation: ConfirmationDialogTriggerPresentation,
    #[prop(optional, into)] aria_label: Option<String>,
) -> impl IntoView {
    let danger_action = presentation == ConfirmationDialogTriggerPresentation::DangerAction;
    let tab_close = presentation == ConfirmationDialogTriggerPresentation::TabClose;

    view! {
        <alert_dialog::Trigger
            class="cursor-pointer bg-transparent focus:outline-none focus-visible:ring-2"
            {..}
            data-testid=test_ids::DIALOG_CONFIRMATION_TRIGGER.value()
            aria-label=aria_label
            class:min-h-touch-target=danger_action
            class:rounded-lg=danger_action
            class:border=danger_action
            class:border-line=danger_action
            class=("px-2.5", danger_action)
            class=("py-1.5", danger_action)
            class:text-xs=danger_action
            class:font-semibold=danger_action
            class:text-danger=danger_action
            class=("hover:border-danger", danger_action)
            class=("focus-visible:ring-danger", danger_action)
            class:grid=tab_close
            class:h-touch-target=tab_close
            class:w-7=tab_close
            class:flex-none=tab_close
            class:place-items-center=tab_close
            class:border-0=tab_close
            class:leading-none=tab_close
            class:text-faint=tab_close
            class=("hover:text-danger", tab_close)
            class=("focus-visible:ring-inset", tab_close)
            class=("focus-visible:ring-accent", tab_close)
        >
            {children()}
        </alert_dialog::Trigger>
    }
}

/// Renders the titled and described modal surface for a confirmation dialog.
#[component]
pub fn ConfirmationDialogContent(
    #[prop(into)] title: String,
    #[prop(into)] description: String,
    children: ChildrenFn,
) -> impl IntoView {
    let title = StoredValue::new(title);
    let description = StoredValue::new(description);

    view! {
        <Portal>
            {
                let children = children.clone();
                view! {
                    <alert_dialog::Overlay
                        class=DIALOG_SCRIM_CLASS
                        show_class=DIALOG_SHOW_CLASS
                        hide_class=DIALOG_HIDE_CLASS
                    />
                    <div class=DIALOG_MODAL_VIEWPORT_CLASS>
                        <alert_dialog::Content
                            class=DIALOG_MODAL_SURFACE_CLASS
                            show_class=DIALOG_SHOW_CLASS
                            hide_class=DIALOG_HIDE_CLASS
                        >
                            <alert_dialog::Title class=DIALOG_TITLE_CLASS>
                                {title.get_value()}
                            </alert_dialog::Title>
                            <alert_dialog::Description class=DIALOG_DESCRIPTION_CLASS>
                                {description.get_value()}
                            </alert_dialog::Description>
                            {children()}
                        </alert_dialog::Content>
                    </div>
                }
            }
        </Portal>
    }
}

/// Closes the current confirmation dialog and returns focus to its trigger.
#[component]
pub fn ConfirmationCancelButton(children: Children) -> impl IntoView {
    let dialog = use_dialog_control();

    view! {
        <Button
            test_id=test_ids::DIALOG_CONFIRMATION_CANCEL.value()
            variant=ButtonVariant::Secondary
            on_click=Callback::new(move |()| dialog.close())
        >
            {children()}
        </Button>
    }
}
