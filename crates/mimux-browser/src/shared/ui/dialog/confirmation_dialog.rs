use leptos::prelude::*;
use mimux_ui_contracts::test_ids;

use super::{
    actions::DialogActions,
    backdrop::DialogPresentation,
    root::{DialogRoot, use_dialog_control},
    surface::DialogSurface,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConfirmationDialogTriggerPresentation {
    DangerAction,
    TabClose,
}

#[component]
pub fn ConfirmationDialog(
    children: ChildrenFn,
    #[prop(optional)] open: Option<RwSignal<bool>>,
    #[prop(optional, into)] trigger_test_id: Option<String>,
) -> impl IntoView {
    view! {
        <DialogRoot
            open=open.unwrap_or_else(|| RwSignal::new(false))
            trigger_test_id=trigger_test_id
                .unwrap_or_else(|| test_ids::DIALOG_CONFIRMATION_TRIGGER.value().to_owned())
        >
            {children()}
        </DialogRoot>
    }
}

#[component]
pub fn ConfirmationDialogTrigger(
    children: Children,
    presentation: ConfirmationDialogTriggerPresentation,
    #[prop(optional, into)] aria_label: Option<String>,
) -> impl IntoView {
    let control = use_dialog_control();
    view! {
        <button
            type="button"
            class="ui-confirmation-trigger"
            data-testid=test_ids::DIALOG_CONFIRMATION_TRIGGER.value()
            aria-label=aria_label
            aria-haspopup="dialog"
            aria-expanded=move || control.is_open().to_string()
            aria-controls=control.id.get_value()
            class:ui-confirmation-trigger-danger=presentation
                == ConfirmationDialogTriggerPresentation::DangerAction
            class:ui-confirmation-trigger-tab-close=presentation
                == ConfirmationDialogTriggerPresentation::TabClose
            on:click=move |_| {
                control.open_from_trigger(test_ids::DIALOG_CONFIRMATION_TRIGGER.value().to_owned());
            }
        >
            {children()}
        </button>
    }
}

#[component]
pub fn ConfirmationDialogContent(
    #[prop(into)] title: String,
    #[prop(into)] description: String,
    #[prop(into)] close_label: String,
    #[prop(optional, into)] close_disabled: Signal<bool>,
    #[prop(optional)] on_dismiss: Option<Callback<()>>,
    #[prop(optional)] on_close: Option<Callback<()>>,
    #[prop(optional)] actions: Option<DialogActions>,
    #[prop(optional)] children: Option<ChildrenFn>,
) -> impl IntoView {
    view! {
        <DialogSurface
            title=title.into()
            description
            close_label
            close_disabled
            on_dismiss
            on_close=on_close
            actions=actions
            presentation=DialogPresentation::Confirmation
        >
            {children.as_ref().map(|children| children())}
        </DialogSurface>
    }
}
