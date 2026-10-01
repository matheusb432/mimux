use leptos::prelude::*;

use super::state::{ActionConfiguration, ActionId, Arrangement};
use crate::shared::ui::{
    button::{Button, ButtonSize, ButtonVariant},
    dialog::{DialogModal, DialogRoot, use_dialog_control},
    lucide_icon::LucideIcon,
    text_input::{TextInput, TextInputType},
};

#[component]
pub(super) fn ActionLibrary(
    actions: [(ActionId, RwSignal<ActionConfiguration>); ActionId::ALL.len()],
    status: RwSignal<String>,
    arrangement: RwSignal<Arrangement>,
    trigger_id: String,
) -> impl IntoView {
    let trigger_id = StoredValue::new(trigger_id);
    view! {
        <DialogRoot trigger_test_id=trigger_id.get_value()>
            <ActionLibraryContent actions status arrangement trigger_id />
        </DialogRoot>
    }
}

#[component]
fn ActionLibraryContent(
    actions: [(ActionId, RwSignal<ActionConfiguration>); ActionId::ALL.len()],
    status: RwSignal<String>,
    arrangement: RwSignal<Arrangement>,
    trigger_id: StoredValue<String>,
) -> impl IntoView {
    let dialog = use_dialog_control();
    let query = RwSignal::new(String::new());
    view! {
        <Button
            variant=ButtonVariant::Ghost
            size=ButtonSize::Compact
            aria_label="Add action"
            test_id=trigger_id.get_value()
            on_click=Callback::new(move |()| {
                query.set(String::new());
                dialog.open_from_trigger(trigger_id.get_value());
            })
        >
            <LucideIcon icon=icondata::LuPlus size=18 />
            "Add"
        </Button>
        <DialogModal
            title="Add an action"
            description="Choose a shared action for this layout. Save the arrangement when you are ready."
            close_label="Close action library"
        >
            <TextInput
                aria_label="Find an action"
                placeholder="Find an action"
                input_type=TextInputType::Search
                value=query
                on_input=Callback::new(move |value| query.set(value))
            />
            <div class="layout-story-library">
                {move || {
                    let matching = actions
                        .into_iter()
                        .filter(|(_, configuration)| {
                            configuration
                                .get()
                                .label
                                .to_lowercase()
                                .contains(&query.get().to_lowercase())
                        })
                        .collect::<Vec<_>>();
                    if matching.is_empty() {
                        return view! {
                            <p class="layout-story-hint">"No actions match this search."</p>
                        }
                            .into_any();
                    }
                    matching
                        .into_iter()
                        .map(move |(id, configuration)| {
                            view! {
                                <button
                                    type="button"
                                    class="layout-story-library-row"
                                    disabled=move || arrangement.with(|draft| draft.contains(id))
                                    on:click=move |_| {
                                        arrangement.update(|draft| draft.add(id));
                                        status
                                            .set(
                                                format!(
                                                    "{} added. Save the arrangement to apply it.",
                                                    configuration.get().label,
                                                ),
                                            );
                                        dialog.close();
                                    }
                                >
                                    {move || {
                                        view! {
                                            <LucideIcon
                                                icon=configuration.get().icon.icon()
                                                color=Some(configuration.get().color)
                                                size=20
                                            />
                                        }
                                    }}
                                    <span>{move || configuration.get().label}</span>
                                    <span class="layout-story-hint">
                                        {move || {
                                            if arrangement.with(|draft| draft.contains(id)) {
                                                "Added"
                                            } else {
                                                "+"
                                            }
                                        }}
                                    </span>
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
