use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    preview::ComponentPreview,
    shared::ui::button::{Button, ButtonSize, ButtonVariant},
};

#[variant]
fn primary_interactive() -> AnyView {
    let activation_count = RwSignal::new(0_u32);

    view! {
        <ComponentPreview>
            <Button on_click=Callback::new(move |()| {
                activation_count.update(|count| *count = count.saturating_add(1));
            })>
                {move || match activation_count.get() {
                    0 => "Activate".to_owned(),
                    count => format!("Activated {count}"),
                }}
            </Button>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn secondary() -> AnyView {
    view! {
        <ComponentPreview>
            <Button variant=ButtonVariant::Secondary on_click=Callback::new(|()| {})>
                "Secondary"
            </Button>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn danger() -> AnyView {
    view! {
        <ComponentPreview>
            <Button variant=ButtonVariant::Danger on_click=Callback::new(|()| {})>
                "Delete"
            </Button>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn ghost_compact() -> AnyView {
    view! {
        <ComponentPreview>
            <Button
                variant=ButtonVariant::Ghost
                size=ButtonSize::Compact
                on_click=Callback::new(|()| {})
            >
                "Ghost"
            </Button>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn accent_subtle() -> AnyView {
    view! {
        <ComponentPreview>
            <Button variant=ButtonVariant::AccentSubtle on_click=Callback::new(|()| {})>
                "Accent subtle"
            </Button>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn disabled() -> AnyView {
    view! {
        <ComponentPreview>
            <Button disabled=Signal::derive(|| true) on_click=Callback::new(|()| {})>
                "Disabled"
            </Button>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn loading() -> AnyView {
    view! {
        <ComponentPreview>
            <Button loading=Signal::derive(|| true) on_click=Callback::new(|()| {})>
                "Saving"
            </Button>
        </ComponentPreview>
    }
    .into_any()
}

/// Semantic button variants, sizes, and non-interactive states.
#[story(id = "button", name = "Button")]
const BUTTON: () = &[
    primary_interactive,
    secondary,
    danger,
    ghost_compact,
    accent_subtle,
    disabled,
    loading,
];
