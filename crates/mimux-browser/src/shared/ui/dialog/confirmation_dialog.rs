use biji_ui::components::alert_dialog;
use leptos::{context::Provider, html, portal::Portal, prelude::*};
use mimux_ui_contracts::test_ids;

use super::{
    modal::{
        DIALOG_DESCRIPTION_CLASS, DIALOG_MODAL_SURFACE_CLASS, DIALOG_MODAL_VIEWPORT_CLASS,
        DIALOG_TITLE_CLASS,
    },
    root::{
        DIALOG_HIDE_CLASS, DIALOG_HIDE_DELAY, DIALOG_SCRIM_CLASS, DIALOG_SHOW_CLASS,
        DialogCloseButton, DialogControl, DialogFocusReturn,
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
            class="ui-confirmation-trigger"
            {..}
            data-testid=test_ids::DIALOG_CONFIRMATION_TRIGGER.value()
            aria-label=aria_label
            class:ui-confirmation-trigger-danger=danger_action
            class:ui-confirmation-trigger-tab-close=tab_close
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
    #[prop(into)] close_label: String,
    #[prop(optional, into)] close_disabled: Signal<bool>,
    #[prop(optional)] on_close: Option<Callback<()>>,
    #[prop(optional)] children: Option<ChildrenFn>,
) -> impl IntoView {
    let close_label = StoredValue::new(close_label);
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
                            <div class="mb-3 flex shrink-0 items-start gap-3">
                                <alert_dialog::Title class=format!(
                                    "{DIALOG_TITLE_CLASS} min-w-0 flex-1",
                                )>{title.get_value()}</alert_dialog::Title>
                                <DialogCloseButton
                                    label=close_label.get_value()
                                    disabled=close_disabled
                                    on_close=Callback::new(move |()| {
                                        if let Some(on_close) = on_close {
                                            on_close.run(());
                                        }
                                    })
                                />
                            </div>
                            <alert_dialog::Description class=DIALOG_DESCRIPTION_CLASS>
                                {description.get_value()}
                            </alert_dialog::Description>
                            {children.as_ref().map(|children| children())}
                        </alert_dialog::Content>
                    </div>
                }
            }
        </Portal>
    }
}
