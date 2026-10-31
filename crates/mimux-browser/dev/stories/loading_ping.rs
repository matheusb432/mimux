use holt_book::{story, variant};
use leptos::prelude::*;
use leptos_use_timeout_fn::use_timeout_fn;

use crate::{
    preview::ComponentPreview,
    shared::ui::{
        button::{Button, ButtonVariant},
        icon_button::IconButton,
        loading_ping::LoadingPing,
        lucide_icon::LucideIcon,
    },
};

#[variant]
fn delayed_feedback() -> AnyView {
    let pending = RwSignal::new(false);
    let mounted = RwSignal::new(true);
    let finish = use_timeout_fn(move |()| pending.set(false), 100.0);
    view! {
        <ComponentPreview>
            <div class="loading-story">
                <Button on_click=Callback::new(move |()| {
                    pending.set(true);
                    (finish.start)(());
                })>"Load for 100 ms"</Button>
                <Button on_click=Callback::new(move |()| pending.set(true))>"Start loading"</Button>
                <Button
                    variant=ButtonVariant::Secondary
                    on_click=Callback::new(move |()| pending.set(false))
                >
                    "Finish loading"
                </Button>
                <Button
                    variant=ButtonVariant::Ghost
                    on_click=Callback::new(move |()| mounted.update(|value| *value = !*value))
                >
                    "Toggle mount"
                </Button>
                <Show when=move || mounted.get()>
                    <LoadingPing active=pending label="Loading projects" />
                    <Button loading=pending>"Save"</Button>
                    <IconButton aria_busy=pending aria_label="Save icon">
                        <LucideIcon icon=icondata::LuSave />
                    </IconButton>
                </Show>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[story(id = "loading-ping", name = "Loading ping")]
const LOADING_PING: () = &[delayed_feedback];
