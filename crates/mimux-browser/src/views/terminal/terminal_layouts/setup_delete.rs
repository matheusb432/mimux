use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_client::MimuxClient;
use mimux_i18n::{terminal_setup_error_message, use_i18n};
use mimux_models::{
    CmdPaletteMenuId, terminal_keybar::TerminalKeybarId, terminal_layout::TerminalLayoutId,
};

use super::api;
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            dialog::{
                ConfirmationDialog, ConfirmationDialogContent, ConfirmationDialogTrigger,
                ConfirmationDialogTriggerPresentation, DialogActions,
            },
            eyebrow::Eyebrow,
            icon_button::{IconButton, IconButtonTone, IconButtonVariant},
            lucide_icon::LucideIcon,
        },
    },
};
#[derive(Clone, Copy)]
pub(super) enum SetupDeleteTarget {
    Layout(TerminalLayoutId),
    Keybar(TerminalKeybarId),
    Menu(CmdPaletteMenuId),
}
#[component]
pub(super) fn SetupDelete(target: SetupDeleteTarget) -> impl IntoView {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let navigation = use_app_navigation();
    let open = RwSignal::new(false);
    let delete = Action::new_local(move |(): &()| {
        let client = client.clone();
        async move {
            let result = match target {
                SetupDeleteTarget::Layout(id) => api::delete_layout(&client, id).await,
                SetupDeleteTarget::Keybar(id) => api::delete_keybar(&client, id).await,
                SetupDeleteTarget::Menu(id) => api::delete_menu(&client, id).await,
            };
            match result {
                Ok(()) => {
                    open.set(false);
                    match target {
                        SetupDeleteTarget::Layout(_) => navigation.settings.terminal_layouts(),
                        SetupDeleteTarget::Keybar(_) => navigation.settings.terminal_keybars(),
                        SetupDeleteTarget::Menu(_) => navigation.settings.command_palette_menus(),
                    }
                }
                Err(error) => toasts.error(report_request_error(
                    "deleting terminal setup failed",
                    i18n.get_locale_untracked(),
                    &error,
                    terminal_setup_error_message,
                )),
            }
        }
    });
    let description = if matches!(target, SetupDeleteTarget::Layout(_)) {
        t_string!(i18n, terminal_layouts.delete_layout_hint)
    } else {
        t_string!(i18n, terminal_layouts.delete_setup_hint)
    };
    view! {
        <Eyebrow>{t_string!(i18n, project_detail.danger_zone)}</Eyebrow>
        <div class="ui-danger-zone">
            <div class="ui-delete-section">
                <p class="text-sm font-semibold text-text">
                    {t_string!(i18n, terminal_layouts.delete)}
                </p>
                <p class="mt-1 mb-3 text-xs leading-relaxed text-dim">{description}</p>
                <ConfirmationDialog open>
                    <ConfirmationDialogTrigger presentation=ConfirmationDialogTriggerPresentation::DangerAction>
                        {t_string!(i18n, terminal_layouts.delete)}
                    </ConfirmationDialogTrigger>
                    <ConfirmationDialogContent
                        close_label=t_string!(i18n, common.close)
                        close_disabled=delete.pending()
                        title=t_string!(i18n, terminal_layouts.delete_title)
                        description=description.to_owned()
                    >
                        <DialogActions slot:actions>
                            <IconButton
                                variant=IconButtonVariant::Primary
                                tone=IconButtonTone::Danger
                                aria_label=t_string!(i18n, common.delete)
                                disabled=delete.pending()
                                aria_busy=delete.pending()
                                test_id="terminal-setup-delete-confirm"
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
        </div>
    }
}
