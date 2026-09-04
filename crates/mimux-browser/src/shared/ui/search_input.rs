use leptos::{html, leptos_dom::helpers::request_animation_frame, prelude::*};

use super::{
    header_icon_button::HeaderIconButton,
    lucide_icon::LucideIcon,
    text_input::{TextInput, TextInputSize, TextInputType},
};

/// Owns disclosure and focus state for a header search input.
#[derive(Clone, Copy)]
pub struct SearchInputController {
    open: RwSignal<bool>,
    input: NodeRef<html::Input>,
    trigger: NodeRef<html::Button>,
}

impl SearchInputController {
    /// Reports whether the search input is open and subscribes the caller.
    pub fn is_open(self) -> bool {
        self.open.get()
    }

    /// Reports whether the search input is open without subscribing the caller.
    pub fn is_open_untracked(self) -> bool {
        self.open.get_untracked()
    }

    /// Opens the search input. The shared effect focuses it after rendering.
    pub fn open(self) {
        self.open.set(true);
        if let Some(input) = self.input.get() {
            let _ = input.focus();
        }
    }

    /// Hides the search input without moving focus.
    pub fn dismiss(self) {
        let _ = self.open.try_set(false);
    }

    /// Closes the search input and restores focus to its trigger.
    pub fn close(self) {
        self.open.set(false);
        request_animation_frame(move || {
            if let Some(trigger) = self.trigger.get() {
                let _ = trigger.focus();
            }
        });
    }
}

/// Creates disclosure and focus state shared by a search trigger and input.
pub fn use_search_input() -> SearchInputController {
    use_search_input_with_open(RwSignal::new(false))
}

/// Creates a search controller around disclosure state owned by its feature.
pub fn use_search_input_with_open(open: RwSignal<bool>) -> SearchInputController {
    let controller = SearchInputController {
        open,
        input: NodeRef::new(),
        trigger: NodeRef::new(),
    };

    Effect::new(move |_| {
        if !controller.is_open() {
            return;
        }
        request_animation_frame(move || {
            if controller.is_open_untracked()
                && let Some(input) = controller.input.get()
            {
                let _ = input.focus();
            }
        });
    });

    controller
}

/// Renders the icon button that opens a [`SearchInput`].
#[component]
pub fn SearchInputTrigger(
    controller: SearchInputController,
    #[prop(into)] aria_label: String,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] active_aria_label: Option<String>,
    #[prop(optional, into)] active: Signal<bool>,
    #[prop(into)] test_id: String,
) -> impl IntoView {
    let aria_label = StoredValue::new(aria_label);
    let active_aria_label = StoredValue::new(active_aria_label);
    let trigger_disabled = Signal::derive(move || disabled.get() || controller.is_open());
    let selected = Signal::derive(move || controller.is_open() || active.get());
    let current_aria_label = Signal::derive(move || {
        if active.get() {
            active_aria_label
                .get_value()
                .unwrap_or_else(|| aria_label.get_value())
        } else {
            aria_label.get_value()
        }
    });

    view! {
        <HeaderIconButton
            node_ref=controller.trigger
            aria_label=current_aria_label
            aria_pressed=selected
            test_id
            disabled=trigger_disabled
            preserve_focus=true
            on_click=Callback::new(move |()| controller.open())
        >
            <LucideIcon icon=icondata::LuSearch size=22 />
        </HeaderIconButton>
    }
}

/// Renders a controlled header search field over its relative positioning parent.
///
/// Closing clears `query` and restores focus to the associated [`SearchInputTrigger`].
#[component]
pub fn SearchInput(
    controller: SearchInputController,
    query: RwSignal<String>,
    #[prop(into)] aria_label: String,
    #[prop(into)] placeholder: String,
    #[prop(optional, into)] submitting: Signal<bool>,
    #[prop(optional)] on_submit: Option<Callback<String>>,
    #[prop(optional)] trailing: Option<Children>,
    #[prop(optional)] input_size: TextInputSize,
    #[prop(optional)] dismiss_on_blur: bool,
    #[prop(optional)] on_clear: Option<Callback<()>>,
    #[prop(optional)] max_length: usize,
    #[prop(into)] input_test_id: String,
    #[prop(into)] close_test_id: String,
    #[prop(into)] close_aria_label: String,
) -> impl IntoView {
    let input_disabled = Signal::derive(move || submitting.get());
    let trailing = trailing.map(|children| children());

    view! {
        <form
            data-search-input-surface="true"
            class="absolute inset-0 z-(--z-content-overlay) flex min-w-0 origin-right items-center gap-1.5 motion-safe:transition-[opacity,scale] motion-safe:duration-200 motion-safe:ease-out"
            class:pointer-events-none=move || !controller.is_open()
            class:pointer-events-auto=move || controller.is_open()
            class:opacity-0=move || !controller.is_open()
            class:opacity-100=move || controller.is_open()
            class:scale-95=move || !controller.is_open()
            class:scale-100=move || controller.is_open()
            class:invisible=move || !controller.is_open()
            attr:aria-hidden=move || (!controller.is_open()).then_some("true")
            inert=move || !controller.is_open()
            on:focusout=move |_| {
                if !dismiss_on_blur {
                    return;
                }
                request_animation_frame(move || {
                    let remains_inside = document()
                        .active_element()
                        .and_then(|element| {
                            element.closest("[data-search-input-surface]").ok().flatten()
                        })
                        .is_some();
                    if !remains_inside {
                        controller.dismiss();
                    }
                });
            }
            on:submit=move |event| {
                event.prevent_default();
                if !controller.is_open_untracked() || submitting.get_untracked() {
                    return;
                }
                if let Some(on_submit) = on_submit.as_ref() {
                    on_submit.run(query.get_untracked());
                }
            }
        >
            <label class="min-w-0 flex-1">
                <span class="sr-only">{aria_label.clone()}</span>
                <TextInput
                    node_ref=controller.input
                    test_id=input_test_id
                    aria_label
                    placeholder
                    input_type=TextInputType::Search
                    size=input_size
                    disabled=input_disabled
                    max_length
                    value=query
                    on_input=Callback::new(move |value| query.set(value))
                />
            </label>
            {trailing}
            <HeaderIconButton
                test_id=close_test_id
                aria_label=close_aria_label
                disabled=input_disabled
                on_click=Callback::new(move |()| {
                    if let Some(on_clear) = on_clear.as_ref() {
                        on_clear.run(());
                    } else {
                        query.set(String::new());
                    }
                    controller.close();
                })
            >
                <LucideIcon icon=icondata::LuX size=21 />
            </HeaderIconButton>
        </form>
    }
}
