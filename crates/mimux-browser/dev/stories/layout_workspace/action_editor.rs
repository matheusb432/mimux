use leptos::prelude::*;
use leptos_use::use_timeout_fn;
use mimux_models::rgb_color::RgbColor;

use super::state::{ActionConfiguration, ActionIcon, ActionId, Workspace};
use crate::{
    button::ButtonType,
    color_input::ColorInput,
    dialog::{DialogActions, DialogModal, use_dialog_control},
    field_label::FieldLabel,
    icon_button::{IconButton, IconButtonVariant},
    lucide_icon::LucideIcon,
    selectable_tile::SelectableTile,
    text_input::TextInput,
};

#[component]
pub(super) fn ActionEditor(workspace: Workspace, id: ActionId) -> impl IntoView {
    let dialog = use_dialog_control();
    let saved = workspace.action(id);
    let draft = RwSignal::new(saved.get_untracked());
    let pending = RwSignal::new(false);
    let save = use_timeout_fn(
        move |()| {
            let current = draft.get_untracked();
            let configuration = ActionConfiguration {
                label: current.label.trim().to_owned(),
                command: current.command.trim().to_owned(),
                ..current
            };
            workspace.status.set(format!(
                "{} saved everywhere it is used.",
                configuration.label
            ));
            saved.set(configuration);
            pending.set(false);
            dialog.close();
        },
        450.0,
    );
    let start_save = Callback::new(move |()| (save.start)(()));
    let disabled = Signal::derive(move || {
        draft.with(|draft| draft.label.trim().is_empty() || draft.command.trim().is_empty())
            || draft.get() == saved.get()
    });
    view! {
        <DialogModal
            title="Edit action"
            description="Changes apply everywhere this action is used."
            close_label="Close action editor"
            close_disabled=pending
        >
            <form
                id="layout-story-action-form"
                class="layout-story-form"
                on:submit=move |event| {
                    event.prevent_default();
                    if !disabled.get_untracked() && !pending.get_untracked() {
                        pending.set(true);
                        start_save.run(());
                    }
                }
            >
                <fieldset disabled=move || pending.get()>
                    <ActionFields draft />
                    <ActionAppearance draft />
                    <ActionUsage workspace id />
                </fieldset>
            </form>
            <DialogActions slot:actions>
                <span class="layout-story-save-label">"Save action"</span>
                <IconButton
                    aria_label="Save action"
                    button_type=ButtonType::Submit
                    form_id="layout-story-action-form"
                    variant=IconButtonVariant::Primary
                    disabled
                    aria_busy=pending
                >
                    <LucideIcon icon=icondata::LuSave size=22 />
                </IconButton>
            </DialogActions>
        </DialogModal>
    }
}

#[component]
fn ActionFields(draft: RwSignal<ActionConfiguration>) -> impl IntoView {
    view! {
        <div class="layout-story-action-preview" aria-label="Action appearance preview">
            {move || {
                view! {
                    <LucideIcon
                        icon=draft.get().icon.icon()
                        color=Some(draft.get().color)
                        size=22
                    />
                }
            }}
            <strong>{move || draft.get().label}</strong>
        </div>
        <div class="layout-story-field">
            <FieldLabel for_id="layout-story-action-label" label="Label" />
            <TextInput
                id="layout-story-action-label"
                value=Signal::derive(move || draft.get().label)
                on_input=Callback::new(move |label| draft.update(|draft| draft.label = label))
                placeholder="Run tests"
                aria_label="Action label"
                error=Signal::derive(move || {
                    draft.get().label.trim().is_empty().then(|| "Enter a label.".to_owned())
                })
                required=true
                max_length=64
            />
        </div>
        <div class="layout-story-field">
            <FieldLabel for_id="layout-story-action-command" label="Command" />
            <TextInput
                id="layout-story-action-command"
                value=Signal::derive(move || draft.get().command)
                on_input=Callback::new(move |command| draft.update(|draft| draft.command = command))
                placeholder="just test"
                aria_label="Action command"
                error=Signal::derive(move || {
                    draft.get().command.trim().is_empty().then(|| "Enter a command.".to_owned())
                })
                required=true
                max_length=4096
            />
            <p class="layout-story-hint">"Sends this command followed by Enter."</p>
        </div>
    }
}

#[component]
fn ActionAppearance(draft: RwSignal<ActionConfiguration>) -> impl IntoView {
    view! {
        <div class="layout-story-appearance">
            <fieldset>
                <legend>"Icon"</legend>
                <div class="layout-story-icons">
                    {ActionIcon::ALL
                        .into_iter()
                        .map(move |icon| {
                            view! {
                                <SelectableTile
                                    aria_label=icon.label()
                                    selected=Signal::derive(move || draft.get().icon == icon)
                                    on_click=Callback::new(move |()| {
                                        draft.update(|draft| draft.icon = icon);
                                    })
                                >
                                    <LucideIcon icon=icon.icon() size=20 />
                                </SelectableTile>
                            }
                        })
                        .collect_view()}
                </div>
            </fieldset>
            <div class="layout-story-field">
                <FieldLabel for_id="layout-story-action-color" label="Color" />
                <ColorInput
                    id="layout-story-action-color"
                    aria_label="Action color"
                    value=Signal::derive(move || draft.get().color.to_string())
                    on_input=Callback::new(move |value| {
                        if let Ok(color) = RgbColor::try_new(value) {
                            draft.update(|draft| draft.color = color);
                        }
                    })
                />
            </div>
        </div>
    }
}

#[component]
fn ActionUsage(workspace: Workspace, id: ActionId) -> impl IntoView {
    view! {
        <details class="layout-story-usages">
            <summary>{move || format!("Used in {} places", workspace.usages(id).len())}</summary>
            <ul>
                {move || {
                    workspace
                        .usages(id)
                        .into_iter()
                        .map(|usage| view! { <li>{usage}</li> })
                        .collect_view()
                }}
            </ul>
        </details>
    }
}
