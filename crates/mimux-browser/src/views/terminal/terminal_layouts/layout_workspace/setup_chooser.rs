use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_client::MimuxClient;
use mimux_i18n::{terminal_setup_error_message, use_i18n};
use mimux_models::{
    SetField,
    terminal_layout::{TerminalLayoutChanges, TerminalLayoutId},
};

use super::{Section, Setup, Workspace, api};
use crate::shared::{
    grpc::report_request_error,
    toast::toast_context::ToastContext,
    ui::{
        dialog::{DialogModal, DialogRoot, use_dialog_control},
        lucide_icon::LucideIcon,
        status_state::{StatusState, StatusStateVariant},
    },
};

#[component]
pub(super) fn SetupChooser(workspace: Workspace) -> impl IntoView {
    view! {
        <DialogRoot>
            <SetupChooserContent workspace />
        </DialogRoot>
    }
}

#[component]
fn SetupChooserContent(workspace: Workspace) -> impl IntoView {
    let i18n = use_i18n();
    let dialog = use_dialog_control();
    let keybars = api::use_terminal_keybars();
    let menus = api::use_root_menus();
    let controls = super::super::controls::api::use_controls();
    let client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let choices = Signal::derive(move || match workspace.section.get() {
        Section::Controls => controls.get().map(|result| {
            result.map(|controls| {
                controls
                    .into_iter()
                    .map(|controls| (Setup::Controls(controls.id()), controls.title().to_string()))
                    .collect()
            })
        }),
        Section::Keybar => keybars.get().map(|result| {
            result.map(|keybars| {
                keybars
                    .into_iter()
                    .map(|keybar| (Setup::Keybar(keybar.id()), keybar.title().to_string()))
                    .collect::<Vec<_>>()
            })
        }),
        Section::Menu => menus.get().map(|result| {
            result.map(|menus| {
                menus
                    .into_iter()
                    .map(|menu| (Setup::Menu(menu.menu_id()), menu.label().to_string()))
                    .collect()
            })
        }),
    });
    let assign = Action::new_local(move |input: &(TerminalLayoutId, Setup)| {
        let (id, setup) = *input;
        let client = client.clone();
        async move {
            let changes = match setup {
                Setup::Controls(id) => TerminalLayoutChanges {
                    controls_id: SetField::Set(id),
                    ..Default::default()
                },
                Setup::Keybar(id) => TerminalLayoutChanges {
                    keybar_id: SetField::Set(id),
                    ..Default::default()
                },
                Setup::Menu(id) => TerminalLayoutChanges {
                    menu_id: SetField::Set(id),
                    ..Default::default()
                },
            };
            match api::update_layout(&client, id, &changes).await {
                Ok(()) => dialog.close(),
                Err(error) => toasts.error(report_request_error(
                    "changing a layout's setup failed",
                    i18n.get_locale_untracked(),
                    &error,
                    terminal_setup_error_message,
                )),
            }
        }
    });
    view! {
        <div class="layout-workspace-panel-heading" data-tour=super::SETUP_TOUR_ANCHOR.value()>
            <h2>
                {move || match workspace.section.get() {
                    Section::Keybar => t_string!(i18n, terminal_layouts.keybar_field),
                    Section::Menu => t_string!(i18n, command_palette.title),
                    Section::Controls => t_string!(i18n,floating_controls.arrangement),
                }}
            </h2>
            <button
                type="button"
                class="layout-workspace-setup-change"
                data-testid="layout-workspace-change-setup"
                aria-haspopup="dialog"
                aria-expanded=move || dialog.is_open().to_string()
                aria-label=move || match workspace.section.get() {
                    Section::Keybar => t_string!(i18n, terminal_layouts.change_keybar),
                    Section::Menu => t_string!(i18n, terminal_layouts.change_menu),
                    Section::Controls => t_string!(i18n,floating_controls.change),
                }
                on:click=move |_| {
                    dialog.open_from_trigger("layout-workspace-change-setup".to_owned());
                }
            >
                <span>
                    {move || {
                        choices
                            .get()
                            .and_then(Result::ok)
                            .and_then(|choices| {
                                choices
                                    .into_iter()
                                    .find(|(setup, _)| {
                                        Some(*setup) == workspace.setup(workspace.section.get())
                                    })
                            })
                            .map(|(_, title)| title)
                    }}
                </span>
                <span class="layout-workspace-change-label">
                    {t_string!(i18n, terminal_layouts.change)}
                </span>
                <LucideIcon icon=icondata::LuChevronDown size=16 />
            </button>
        </div>
        {move || {
            let title = match workspace.section.get() {
                Section::Keybar => t_string!(i18n, terminal_layouts.choose_keybar),
                Section::Menu => t_string!(i18n, terminal_layouts.choose_menu),
                Section::Controls => t_string!(i18n,floating_controls.choose),
            };
            view! {
                <DialogModal
                    title
                    description=t_string!(i18n, terminal_layouts.choose_hint)
                    close_label=t_string!(i18n, common.close)
                    close_disabled=assign.pending()
                >
                    <fieldset
                        class="layout-workspace-setup-options"
                        disabled=move || assign.pending().get()
                    >
                        <For
                            each=move || choices.get().and_then(Result::ok).unwrap_or_default()
                            key=|(id, _)| *id
                            let:choice
                        >
                            <button
                                type="button"
                                aria-pressed=move || {
                                    (workspace.setup(workspace.section.get()) == Some(choice.0))
                                        .to_string()
                                }
                                on:click=move |_| {
                                    if let Some(layout) = workspace.layout.get_untracked() {
                                        if layout_setup_matches(workspace, choice.0) {
                                            dialog.close();
                                        } else {
                                            assign.dispatch_local((layout.id(), choice.0));
                                        }
                                    }
                                }
                            >
                                <span>{choice.1}</span>
                                <span
                                    class="layout-workspace-selected-check"
                                    data-hidden=move || {
                                        (workspace.setup(workspace.section.get()) != Some(choice.0))
                                            .to_string()
                                    }
                                >
                                    <LucideIcon icon=icondata::LuCheck size=18 />
                                </span>
                            </button>
                        </For>
                    </fieldset>
                    <Show when=move || workspace.section.get() == Section::Controls>
                        <super::super::controls::management::ControlsManagement />
                    </Show>
                    <Show when=move || workspace.section.get() != Section::Controls>
                        <super::setup_creator::SetupCreator
                            section=workspace.section.into()
                            on_created=Callback::new(move |setup| {
                                if let Some(layout) = workspace.layout.get_untracked() {
                                    assign.dispatch_local((layout.id(), setup));
                                }
                            })
                        />
                    </Show>
                    {move || match choices.get() {
                        None => {
                            view! {
                                <StatusState
                                    message=t_string!(i18n, terminal_layouts.loading)
                                    variant=StatusStateVariant::Loading
                                />
                            }
                                .into_any()
                        }
                        Some(Err(_)) => {
                            view! {
                                <StatusState
                                    message=t_string!(i18n, terminal_layouts.load_failed)
                                    variant=StatusStateVariant::Error
                                />
                            }
                                .into_any()
                        }
                        Some(Ok(choices)) if choices.is_empty() => {
                            view! {
                                <StatusState message=t_string!(i18n, terminal_layouts.empty) />
                            }
                                .into_any()
                        }
                        _ => ().into_any(),
                    }}
                </DialogModal>
            }
        }}
    }
}

fn layout_setup_matches(workspace: Workspace, setup: Setup) -> bool {
    workspace.setup(workspace.section.get_untracked()) == Some(setup)
}
