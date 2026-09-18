use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_client::MimuxClient;
use mimux_i18n::{terminal_controls_error_message, use_i18n};
use mimux_models::terminal_controls::{TerminalControls, TerminalControlsTitle};

use super::api;
use crate::shared::{
    grpc::report_request_error,
    toast::toast_context::ToastContext,
    ui::{
        button::{Button, ButtonType, ButtonVariant},
        dialog::{
            ConfirmationDialog, ConfirmationDialogContent, DialogActions, DialogModal, DialogRoot,
        },
        field_label::FieldLabel,
        icon_button::{IconButton, IconButtonTone, IconButtonVariant},
        lucide_icon::LucideIcon,
        text_input::TextInput,
    },
};

#[component]
pub(in crate::views::terminal::terminal_layouts) fn ControlsManagement() -> impl IntoView {
    let i18n = use_i18n();
    let open = RwSignal::new(false);
    let catalog = api::use_controls();
    view! {
        <Button variant=ButtonVariant::Ghost on_click=Callback::new(move |()| open.set(true))>
            {t_string!(i18n,floating_controls.manage)}
        </Button>
        <DialogRoot open>
            <DialogModal
                title=t_string!(i18n,floating_controls.manage)
                description=""
                close_label=t_string!(i18n,common.close)
            >
                <CreateArrangement />
                <For
                    each=move || catalog.get().and_then(Result::ok).unwrap_or_default()
                    key=TerminalControls::id
                    let:controls
                >
                    <ArrangementRow controls />
                </For>
            </DialogModal>
        </DialogRoot>
    }
}
#[component]
fn CreateArrangement() -> impl IntoView {
    let i18n = use_i18n();
    let title = RwSignal::new(String::new());
    let error = RwSignal::new(String::new());
    let client = expect_context::<MimuxClient>();
    let create = Action::new_local(move |title: &TerminalControlsTitle| {
        let title = title.clone();
        let client = client.clone();
        async move { api::create_controls(&client, &title).await }
    });
    Effect::new(move |_| {
        if let Some(result) = create.value().get() {
            match result {
                Ok(_) => {
                    title.set(String::new());
                    error.set(String::new());
                }
                Err(request_error) => error.set(report_request_error(
                    "creating terminal controls failed",
                    i18n.get_locale_untracked(),
                    &request_error,
                    terminal_controls_error_message,
                )),
            }
        }
    });
    view! {
        <form
            class="flex flex-col gap-2 mb-4"
            on:submit=move |event| {
                event.prevent_default();
                if create.pending().get_untracked() {
                    return;
                }
                match TerminalControlsTitle::try_new(title.get_untracked()) {
                    Ok(title) => {
                        create.dispatch_local(title);
                    }
                    Err(_) => error.set(t_string!(i18n,floating_controls.invalid_name).to_owned()),
                }
            }
        >
            <FieldLabel for_id="new-controls-title" label=t_string!(i18n,floating_controls.name) />
            <TextInput
                id="new-controls-title"
                value=title
                aria_label=t_string!(i18n,floating_controls.name)
                placeholder=t_string!(i18n, floating_controls.name)
                max_length=64
                required=true
                disabled=create.pending()
                on_input=Callback::new(move |value| title.set(value))
            />
            <Button button_type=ButtonType::Submit disabled=create.pending()>
                {t_string!(i18n,floating_controls.create_arrangement)}
            </Button>
            <p class="text-xs text-danger" role="status">
                {move || error.get()}
            </p>
        </form>
    }
}
#[component]
fn ArrangementRow(controls: TerminalControls) -> impl IntoView {
    let i18n = use_i18n();
    let catalog = api::use_controls();
    let id = controls.id();
    let title = Signal::derive(move || {
        catalog
            .get()
            .and_then(Result::ok)
            .and_then(|controls| controls.into_iter().find(|controls| controls.id() == id))
            .map(|controls| controls.title().to_string())
            .unwrap_or_default()
    });
    let open = RwSignal::new(false);
    let client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let delete = Action::new_local(move |(): &()| {
        let client = client.clone();
        async move {
            if let Some(controls) = catalog
                .get_untracked()
                .and_then(Result::ok)
                .and_then(|controls| controls.into_iter().find(|controls| controls.id() == id))
            {
                match api::delete_controls(&client, &controls).await {
                    Ok(()) => open.set(false),
                    Err(error) => toasts.error(report_request_error(
                        "deleting terminal controls failed",
                        i18n.get_locale_untracked(),
                        &error,
                        terminal_controls_error_message,
                    )),
                }
            }
        }
    });
    view! {
        <div class="flex items-center justify-between gap-2 border-b border-line py-2">
            <span>{move || title.get()}</span>
            <IconButton
                aria_label=t_string!(i18n,floating_controls.delete)
                tone=IconButtonTone::Danger
                on_click=Callback::new(move |()| open.set(true))
            >
                <LucideIcon icon=icondata::LuTrash2 size=18 />
            </IconButton>
            <ConfirmationDialog open>
                <ConfirmationDialogContent
                    title=t_string!(i18n,floating_controls.delete)
                    description=t_string!(i18n,floating_controls.delete_hint)
                    close_label=t_string!(i18n,common.close)
                    close_disabled=delete.pending()
                >
                    <DialogActions slot:actions>
                        <IconButton
                            aria_label=t_string!(i18n,common.delete)
                            variant=IconButtonVariant::Primary
                            tone=IconButtonTone::Danger
                            disabled=delete.pending()
                            aria_busy=delete.pending()
                            on_click=Callback::new(move |()| {
                                delete.dispatch_local(());
                            })
                        >
                            <LucideIcon icon=icondata::LuTrash2 size=18 />
                        </IconButton>
                    </DialogActions>
                </ConfirmationDialogContent>
            </ConfirmationDialog>
        </div>
    }
}
