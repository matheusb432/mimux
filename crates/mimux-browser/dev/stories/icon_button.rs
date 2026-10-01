use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    preview::ComponentPreview,
    shared::ui::{
        icon_button::{IconButton, IconButtonTone, IconButtonVariant},
        lucide_icon::LucideIcon,
        text_input::{TextInput, TextInputSize},
    },
};

#[variant]
fn soft_disc() -> AnyView {
    let activation_count = RwSignal::new(0_u32);
    let activate = Callback::new(move |()| {
        activation_count.update(|count| *count = count.saturating_add(1));
    });

    view! {
        <ComponentPreview>
            <div class="flex flex-col items-start gap-4">
                <div class="flex items-center gap-1">
                    <IconButton aria_label="Add" on_click=activate>
                        <LucideIcon icon=icondata::LuPlus size=22 />
                    </IconButton>
                    <IconButton aria_label="Profile" on_click=activate>
                        <LucideIcon icon=icondata::LuUserRound size=22 />
                    </IconButton>
                    <IconButton aria_label="Settings" on_click=activate>
                        <LucideIcon icon=icondata::LuSettings size=22 />
                    </IconButton>
                </div>
                <output class="text-sm text-dim" aria-live="polite">
                    {move || format!("Activations: {}", activation_count.get())}
                </output>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn states() -> AnyView {
    let selected = RwSignal::new(true);
    let expanded = RwSignal::new(true);

    view! {
        <ComponentPreview>
            <div class="flex flex-wrap items-center gap-2">
                <IconButton
                    aria_label="Selected"
                    aria_pressed=Signal::derive(move || selected.get())
                    on_click=Callback::new(move |()| selected.update(|value| *value = !*value))
                >
                    <LucideIcon icon=icondata::LuCheck size=22 />
                </IconButton>
                <IconButton
                    aria_label="Expanded"
                    aria_expanded=Signal::derive(move || expanded.get())
                    on_click=Callback::new(move |()| expanded.update(|value| *value = !*value))
                >
                    <LucideIcon icon=icondata::LuChevronDown size=22 />
                </IconButton>
                <IconButton aria_label="Delete" tone=IconButtonTone::Danger>
                    <LucideIcon icon=icondata::LuTrash2 size=22 />
                </IconButton>
                <IconButton aria_label="Disabled" disabled=true>
                    <LucideIcon icon=icondata::LuPlus size=22 />
                </IconButton>
                <IconButton aria_label="Busy" aria_busy=true disabled=true>
                    <LucideIcon icon=icondata::LuLoaderCircle size=22 />
                </IconButton>
                <IconButton aria_label="Subdued" subdued=true compact=true>
                    <LucideIcon icon=icondata::LuArrowLeft size=20 />
                </IconButton>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn primary() -> AnyView {
    view! {
        <ComponentPreview>
            <div class="flex flex-wrap items-center gap-3">
                <IconButton aria_label="Close">
                    <LucideIcon icon=icondata::LuX size=24 />
                </IconButton>
                <IconButton aria_label="Confirm" variant=IconButtonVariant::Primary>
                    <LucideIcon icon=icondata::LuCheck size=24 />
                </IconButton>
                <IconButton aria_label="Save" variant=IconButtonVariant::Primary>
                    <LucideIcon icon=icondata::LuSave size=20 />
                </IconButton>
                <IconButton
                    aria_label="Confirm deletion"
                    variant=IconButtonVariant::Primary
                    tone=IconButtonTone::Danger
                >
                    <LucideIcon icon=icondata::LuTrash2 size=24 />
                </IconButton>
                <IconButton
                    aria_label="Confirm unavailable"
                    variant=IconButtonVariant::Primary
                    disabled=true
                >
                    <LucideIcon icon=icondata::LuCheck size=24 />
                </IconButton>
                <IconButton aria_label="Saving" variant=IconButtonVariant::Primary aria_busy=true>
                    <LucideIcon icon=icondata::LuSave size=20 />
                </IconButton>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn input_focus() -> AnyView {
    let query = RwSignal::new("Filter text".to_owned());

    view! {
        <ComponentPreview>
            <div class="flex items-center gap-1.5">
                <TextInput
                    value=query
                    on_input=Callback::new(move |value| query.set(value))
                    aria_label="Filter"
                    placeholder="Filter"
                    size=TextInputSize::Compact
                />
                <IconButton
                    aria_label="Clear filter"
                    preserve_focus=true
                    on_click=Callback::new(move |()| query.set(String::new()))
                >
                    <LucideIcon icon=icondata::LuX size=22 />
                </IconButton>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[story(id = "icon-button", name = "Icon button")]
const ICON_BUTTON: () = &[soft_disc, states, primary, input_focus];
