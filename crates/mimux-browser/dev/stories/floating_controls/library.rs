use leptos::prelude::*;

use super::{
    catalog::Control,
    state::{CONTROL_LIMIT, Workspace},
};
use crate::shared::ui::{
    button::{Button, ButtonSize},
    dialog::{DialogModal, DialogRoot, use_dialog_control},
    lucide_icon::LucideIcon,
    text_input::{TextInput, TextInputType},
};

#[component]
pub(super) fn ControlLibrary(workspace: Workspace) -> impl IntoView {
    view! {
        <DialogRoot trigger_test_id="floating-control-library">
            <LibraryContent workspace />
        </DialogRoot>
    }
}

#[component]
fn LibraryContent(workspace: Workspace) -> impl IntoView {
    let dialog = use_dialog_control();
    let query = RwSignal::new(String::new());
    view! {
        <Button
            size=ButtonSize::Compact
            test_id="floating-control-library"
            aria_label="Add control"
            disabled=Signal::derive(move || {
                workspace.variant().controls.len() >= CONTROL_LIMIT || workspace.preview.get()
            })
            on_click=Callback::new(move |()| {
                query.set(String::new());
                dialog.open_from_trigger("floating-control-library".to_owned());
            })
        >
            <LucideIcon icon=icondata::LuPlus size=18 />
            "Add"
        </Button>
        <DialogModal
            title="Add a control"
            description="Choose a widget or any shared terminal action. It is added only to the keyboard state you are editing."
            close_label="Close control library"
        >
            <TextInput
                value=query
                input_type=TextInputType::Search
                aria_label="Find a control or action"
                placeholder="Find a control or action"
                on_input=Callback::new(move |value| query.set(value))
            />
            <div class="fc-library">
                {move || {
                    let query = query.get().to_lowercase();
                    let controls = Control::catalog()
                        .into_iter()
                        .filter(|control| {
                            format!("{} {}", control.label(), control.detail())
                                .to_lowercase()
                                .contains(&query)
                        })
                        .collect::<Vec<_>>();
                    if controls.is_empty() {
                        return view! {
                            <p class="fc-hint">
                                "No matching actions. Try another name or key combination."
                            </p>
                        }
                            .into_any();
                    }
                    controls
                        .into_iter()
                        .map(move |control| {
                            view! {
                                <button
                                    type="button"
                                    class="fc-library-item"
                                    aria-label=format!("Add {}", control.label())
                                    disabled=move || {
                                        workspace.variant().contains(control)
                                            || workspace.variant().controls.len() >= CONTROL_LIMIT
                                    }
                                    on:click=move |_| {
                                        workspace
                                            .edit(|variant| {
                                                variant.add(control);
                                            });
                                        workspace.selected.set(Some(control));
                                        workspace
                                            .status
                                            .set(
                                                format!(
                                                    "{} added to {}.",
                                                    control.label(),
                                                    workspace.mode.get_untracked().label().to_lowercase(),
                                                ),
                                            );
                                        dialog.close();
                                    }
                                >
                                    <LucideIcon icon=control.icon() size=22 />
                                    <span>
                                        <strong>{control.label()}</strong>
                                        <small>{control.detail()}</small>
                                    </span>
                                    {move || {
                                        if workspace.variant().contains(control) {
                                            "Added"
                                        } else {
                                            "+"
                                        }
                                    }}
                                </button>
                            }
                        })
                        .collect_view()
                        .into_any()
                }}
            </div>
        </DialogModal>
    }
}
