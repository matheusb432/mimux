mod usages;

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::{
    create_terminal_action_error_message, update_terminal_action_error_message, use_i18n,
};
use mimux_models::{TerminalAction, TerminalActionConfiguration, TerminalActionId};

use super::action_form::{TerminalActionForm, TerminalActionFormSubmit};
use crate::{
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::dialog::{DialogActions, DialogModal, DialogRoot},
    },
    views::terminal::terminal_actions::{
        action_configuration_label,
        api::{
            create_action::use_create_terminal_action,
            update_action::{UpdateTerminalAction, use_update_terminal_action},
        },
    },
};

#[derive(Clone)]
pub(crate) enum ActionDialogRequest {
    Create,
    Edit(TerminalAction),
}

/// Edits a shared definition without replacing the containing arrangement editor.
#[component]
pub(crate) fn SharedActionDialog(
    request: RwSignal<Option<ActionDialogRequest>>,
    on_created: Callback<TerminalActionId>,
    on_saved: Callback<String>,
) -> impl IntoView {
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let open = RwSignal::new(false);
    let label = StoredValue::new(String::new());
    let create = use_create_terminal_action(move |_, result| match result {
        Ok(id) => {
            on_created.run(id);
            on_saved.run(label.get_value());
            open.set(false);
        }
        Err(error) => toasts.error(report_request_error(
            "creating a shared terminal action failed",
            i18n.get_locale_untracked(),
            &error,
            create_terminal_action_error_message,
        )),
    });
    let update = use_update_terminal_action(move |_, result| match result {
        Ok(()) => {
            on_saved.run(label.get_value());
            open.set(false);
        }
        Err(error) => toasts.error(report_request_error(
            "updating a shared terminal action failed",
            i18n.get_locale_untracked(),
            &error,
            update_terminal_action_error_message,
        )),
    });
    let pending = Signal::derive(move || create.pending().get() || update.pending().get());
    let disabled = RwSignal::new(true);
    Effect::new(move |_| {
        if request.with(Option::is_some) {
            open.set(true);
        }
    });
    let submit = Callback::new(move |configuration: TerminalActionConfiguration| {
        if pending.get_untracked() {
            return;
        }
        label.set_value(action_configuration_label(
            i18n.get_locale_untracked(),
            &configuration,
        ));
        match request.get_untracked() {
            Some(ActionDialogRequest::Create) => {
                create.dispatch_local(configuration);
            }
            Some(ActionDialogRequest::Edit(action)) => {
                update.dispatch_local(UpdateTerminalAction {
                    action_id: action.id(),
                    configuration_observed: action.configuration().clone(),
                    configuration,
                });
            }
            None => (),
        }
    });
    view! {
        <DialogRoot open>
            {move || {
                request
                    .get()
                    .map(|entry| {
                        view! {
                            <ActionDialogContent
                                entry
                                pending
                                disabled
                                submit
                                on_close=Callback::new(move |()| {
                                    request.set(None);
                                })
                            />
                        }
                    })
            }}
        </DialogRoot>
    }
}

#[component]
fn ActionDialogContent(
    entry: ActionDialogRequest,
    pending: Signal<bool>,
    disabled: RwSignal<bool>,
    submit: Callback<TerminalActionConfiguration>,
    on_close: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let dirty = RwSignal::new(false);
    let action_id = match &entry {
        ActionDialogRequest::Edit(action) => Some(action.id()),
        ActionDialogRequest::Create => None,
    };
    let (title, initial, editing) = match entry {
        ActionDialogRequest::Create => (t_string!(i18n, command_palette.new_action), None, false),
        ActionDialogRequest::Edit(action) => (
            t_string!(i18n, command_palette.edit_shared_action),
            Some(action.configuration().clone()),
            true,
        ),
    };
    view! {
        <DialogModal
            title
            description=""
            close_label=t_string!(i18n, common.close)
            close_disabled=pending
            on_close
        >
            <TerminalActionForm
                dirty
                initial=initial.clone()
                pending
                submit_disabled=disabled
                on_submit=submit
            >
                {action_id.map(|action_id| view! { <usages::ActionUsages action_id /> })}
            </TerminalActionForm>
            <DialogActions slot:actions>
                <TerminalActionFormSubmit editing pending disabled />
            </DialogActions>
        </DialogModal>
    }
}
