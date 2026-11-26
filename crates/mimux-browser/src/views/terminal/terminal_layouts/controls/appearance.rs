use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, terminal_control_appearance_error_message, use_i18n};
use mimux_models::terminal_controls::{TerminalControlAppearance, TerminalControlOpacityBehavior};

use super::state::Workspace;
use crate::shared::{
    grpc::report_request_error,
    toast::toast_context::ToastContext,
    ui::{
        button::{Button, ButtonVariant},
        dialog::{DialogActions, DialogModal, DialogRoot},
        icon_button::{IconButton, IconButtonVariant},
        list_item_text::ListItemText,
        lucide_icon::LucideIcon,
        radio::Radio,
    },
};

#[component]
pub(super) fn ControlAppearanceDialog(workspace: Workspace) -> impl IntoView {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let open = RwSignal::new(false);
    let draft = RwSignal::new(TerminalControlOpacityBehavior::default());
    Effect::new(move |_| {
        if let Some(appearance) = workspace.appearance_request().get() {
            draft.set(appearance.opacity_behavior());
            open.set(true);
        }
    });
    let save = Action::new_local(
        move |input: &(TerminalControlAppearance, TerminalControlOpacityBehavior)| {
            let client = client.clone();
            let (appearance, opacity_behavior) = *input;
            async move {
                match super::api::update_control_appearance(&client, appearance, opacity_behavior)
                    .await
                {
                    Ok(()) => {
                        workspace.error.set(false);
                        workspace
                            .status
                            .set(t_string!(i18n, floating_controls.opacity_saved).to_owned());
                        open.set(false);
                        workspace.appearance_request().set(None);
                    }
                    Err(error) => {
                        // A conflicting save needs the current revision before the next try.
                        super::api::refresh_control_appearances().await;
                        toasts.error(report_request_error(
                            "saving terminal control appearance failed",
                            i18n.get_locale_untracked(),
                            &error,
                            terminal_control_appearance_error_message,
                        ));
                    }
                }
            }
        },
    );
    let pending = save.pending();
    view! {
        <DialogRoot open>
            {move || {
                workspace
                    .appearance_request()
                    .get()
                    .map(|appearance| {
                        let label = workspace.label(appearance.target());
                        let default = appearance.target().default_opacity_behavior();
                        view! {
                            <DialogModal
                                title=td_string!(
                                    i18n.get_locale(),floating_controls.opacity_title,label=label.as_str()
                                )
                                description=t_string!(i18n,floating_controls.opacity_hint)
                                close_label=t_string!(i18n,common.close)
                                close_disabled=pending
                                on_close=Callback::new(move |()| {
                                    workspace.appearance_request().set(None);
                                })
                            >
                                <OpacityOptions draft pending=Signal::from(pending) />
                                <Button
                                    variant=ButtonVariant::Ghost
                                    disabled=Signal::derive(move || {
                                        pending.get() || draft.get() == default
                                    })
                                    on_click=Callback::new(move |()| draft.set(default))
                                >
                                    <LucideIcon icon=icondata::LuUndo2 size=16 />
                                    {t_string!(i18n,floating_controls.opacity_reset)}
                                </Button>
                                <DialogActions slot:actions>
                                    <IconButton
                                        variant=IconButtonVariant::Primary
                                        aria_label=t_string!(i18n,floating_controls.opacity_save)
                                        aria_busy=pending
                                        disabled=Signal::derive(move || {
                                            pending.get()
                                                || draft.get() == appearance.opacity_behavior()
                                        })
                                        on_click=Callback::new(move |()| {
                                            save.dispatch_local((appearance, draft.get_untracked()));
                                        })
                                    >
                                        <LucideIcon icon=icondata::LuSave size=18 />
                                    </IconButton>
                                </DialogActions>
                            </DialogModal>
                        }
                    })
            }}
        </DialogRoot>
    }
}

#[component]
fn OpacityOptions(
    draft: RwSignal<TerminalControlOpacityBehavior>,
    pending: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <fieldset class="ui-form-panel controls-appearance-panel" disabled=move || pending.get()>
            {TerminalControlOpacityBehavior::ALL
                .into_iter()
                .map(|behavior| {
                    view! {
                        <Radio
                            name="terminal-control-opacity"
                            value=behavior.id()
                            checked=Signal::derive(move || { draft.get() == behavior })
                            on_change=Callback::new(move |()| {
                                draft.set(behavior);
                            })
                        >
                            <ListItemText>
                                <span>{opacity_label(i18n.get_locale(), behavior)}</span>
                                <span>{opacity_detail(i18n.get_locale(), behavior)}</span>
                            </ListItemText>
                        </Radio>
                    }
                })
                .collect_view()}
        </fieldset>
    }
}

fn opacity_label(locale: Locale, behavior: TerminalControlOpacityBehavior) -> String {
    match behavior {
        TerminalControlOpacityBehavior::Opaque => {
            td_string!(locale, floating_controls.opacity_opaque).to_owned()
        }
        TerminalControlOpacityBehavior::TranslucentUntilInteraction => {
            td_string!(locale, floating_controls.opacity_interactive).to_owned()
        }
        TerminalControlOpacityBehavior::Translucent => {
            td_string!(locale, floating_controls.opacity_translucent).to_owned()
        }
    }
}

fn opacity_detail(locale: Locale, behavior: TerminalControlOpacityBehavior) -> String {
    match behavior {
        TerminalControlOpacityBehavior::Opaque => {
            td_string!(locale, floating_controls.opacity_opaque_hint).to_owned()
        }
        TerminalControlOpacityBehavior::TranslucentUntilInteraction => {
            td_string!(locale, floating_controls.opacity_interactive_hint).to_owned()
        }
        TerminalControlOpacityBehavior::Translucent => {
            td_string!(locale, floating_controls.opacity_translucent_hint).to_owned()
        }
    }
}
