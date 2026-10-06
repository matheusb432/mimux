use leptos::{html, leptos_dom::helpers::AnimationFrameRequestHandle, prelude::*};
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::rgb_color::RgbColor;

use super::{
    dialog::{DialogModal, DialogRoot},
    text_input::TextInput,
};

mod hsv_color;
use hsv_color::{ColorComponent, HsvColor};

#[derive(Clone, Copy)]
struct ColorInputState {
    color: RwSignal<HsvColor>,
    hex: RwSignal<String>,
    pending: StoredValue<Option<RgbColor>>,
    frame: StoredValue<Option<AnimationFrameRequestHandle>, LocalStorage>,
    on_input: Callback<String>,
}

impl ColorInputState {
    fn new(color: RgbColor, on_input: Callback<String>) -> Self {
        let state = Self {
            color: RwSignal::new(HsvColor::from_rgb(color)),
            hex: RwSignal::new(color.to_string()),
            pending: StoredValue::new(None),
            frame: StoredValue::new_local(None),
            on_input,
        };
        on_cleanup(move || state.cancel_frame());
        state
    }

    fn reset(self, color: RgbColor) {
        self.color.set(HsvColor::from_rgb(color));
        self.hex.set(color.to_string());
    }

    fn select(self, color: HsvColor) {
        self.color.set(color);
        self.hex.set(color.rgb().to_string());
        self.queue(color.rgb());
    }

    fn queue(self, color: RgbColor) {
        self.pending.set_value(Some(color));
        if self.frame.with_value(Option::is_some) {
            return;
        }
        match request_animation_frame_with_handle(move || {
            self.frame.set_value(None);
            self.flush();
        }) {
            Ok(frame) => self.frame.set_value(Some(frame)),
            Err(_) => self.flush(),
        }
    }

    fn cancel_frame(self) {
        if let Some(frame) = self.frame.try_update_value(Option::take).flatten() {
            frame.cancel();
        }
    }

    fn flush(self) {
        self.cancel_frame();
        if let Some(color) = self.pending.try_update_value(Option::take).flatten() {
            self.on_input.run(color.to_string());
        }
    }
}

/// Edits RGB colors in an app-owned spectrum dialog; updates are coalesced per frame.
#[component]
pub fn ColorInput(
    #[prop(into)] value: Signal<String>,
    #[prop(into)] aria_label: String,
    on_input: Callback<String>,
    #[prop(optional, into)] id: Option<String>,
    #[prop(optional, into)] name: Option<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    let i18n = use_i18n();
    let open = RwSignal::new(false);
    let state = ColorInputState::new(
        RgbColor::try_new(&value.get_untracked()).unwrap_or(RgbColor::from_rgb(0, 0, 0)),
        on_input,
    );
    let trigger_test_id = test_id
        .or_else(|| id.clone())
        .unwrap_or_else(|| "color-input-trigger".to_owned());
    let hex_input_id = StoredValue::new(format!("{trigger_test_id}-hex"));
    Effect::new(move |_| {
        if let Ok(color) = RgbColor::try_new(&value.get())
            && state.pending.with_value(Option::is_none)
            && color != state.color.get_untracked().rgb()
        {
            state.reset(color);
        }
        if disabled.get() {
            state.flush();
            open.set(false);
        }
    });

    view! {
        <DialogRoot open trigger_test_id=trigger_test_id.clone()>
            <button
                id=id.clone()
                data-testid=trigger_test_id.clone()
                type="button"
                class="ui-color-input"
                aria-label=aria_label.clone()
                aria-haspopup="dialog"
                aria-expanded=move || open.get().to_string()
                prop:disabled=move || disabled.get()
                on:click=move |_| {
                    state.flush();
                    if let Ok(color) = RgbColor::try_new(&value.get_untracked()) {
                        state.reset(color);
                    }
                    open.set(true);
                }
            >
                <span
                    class="ui-color-input-swatch"
                    style:background-color=move || value.get()
                ></span>
            </button>
            <input
                type="hidden"
                name=name.clone()
                prop:value=move || value.get()
                prop:disabled=move || disabled.get()
            />
            <DialogModal
                title=aria_label.clone()
                description=""
                close_label=t_string!(i18n, common.close).to_owned()
                on_dismiss=Callback::new(move |()| {
                    state.flush();
                    open.set(false);
                })
                on_close=Callback::new(move |()| state.flush())
            >
                <ColorInputSpectrum state />
                <div class="ui-color-input-sliders">
                    <ColorInputSlider state component=ColorComponent::Hue />
                    <ColorInputSlider state component=ColorComponent::Saturation />
                    <ColorInputSlider state component=ColorComponent::Brightness />
                </div>
                <ColorInputHex state input_id=hex_input_id.get_value() />
            </DialogModal>
        </DialogRoot>
    }
}

#[component]
fn ColorInputSpectrum(state: ColorInputState) -> impl IntoView {
    let spectrum = NodeRef::<html::Div>::new();
    let pointer = StoredValue::new(None::<i32>);
    let select_position = move |event: &web_sys::PointerEvent| {
        let Some(element) = spectrum.get_untracked() else {
            return;
        };
        let bounds = element.get_bounding_client_rect();
        if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
            return;
        }
        let x = (f64::from(event.client_x()) - bounds.left()) / bounds.width();
        let y = (f64::from(event.client_y()) - bounds.top()) / bounds.height();
        if let Some(color) = state.color.get_untracked().with_position(x, y) {
            state.select(color);
        }
    };

    view! {
        <div
            node_ref=spectrum
            class="ui-color-spectrum"
            aria-hidden="true"
            style:background-color=move || {
                format!("hsl({} 100% 50%)", state.color.get().component(ColorComponent::Hue))
            }
            on:pointerdown=move |event: web_sys::PointerEvent| {
                if !event.is_primary() || event.button() != 0 {
                    return;
                }
                event.prevent_default();
                if let Some(element) = spectrum.get_untracked() {
                    if element.set_pointer_capture(event.pointer_id()).is_ok() {
                        pointer.set_value(Some(event.pointer_id()));
                    }
                    select_position(&event);
                }
            }
            on:pointermove=move |event: web_sys::PointerEvent| {
                if pointer.get_value() == Some(event.pointer_id()) {
                    select_position(&event);
                }
            }
            on:pointerup=move |event: web_sys::PointerEvent| {
                if pointer.get_value() == Some(event.pointer_id()) {
                    select_position(&event);
                    pointer.set_value(None);
                    state.flush();
                    if let Some(element) = spectrum.get_untracked() {
                        let _ = element.release_pointer_capture(event.pointer_id());
                    }
                }
            }
            on:lostpointercapture=move |_| {
                pointer.set_value(None);
                state.flush();
            }
        >
            <span
                class="ui-color-spectrum-marker"
                style:left=move || {
                    format!("{}%", state.color.get().component(ColorComponent::Saturation))
                }
                style:top=move || {
                    format!("{}%", 100.0 - state.color.get().component(ColorComponent::Brightness))
                }
                style:background-color=move || state.color.get().rgb().to_string()
            ></span>
        </div>
    }
}

#[component]
fn ColorInputSlider(state: ColorInputState, component: ColorComponent) -> impl IntoView {
    let i18n = use_i18n();
    let label = match component {
        ColorComponent::Hue => t_string!(i18n, color_picker.hue),
        ColorComponent::Saturation => t_string!(i18n, color_picker.saturation),
        ColorComponent::Brightness => t_string!(i18n, color_picker.brightness),
    }
    .to_owned();
    view! {
        <label class="ui-color-slider-label">
            <span>{label.clone()}</span>
            <input
                type="range"
                class="ui-color-slider"
                class:ui-color-slider-hue=matches!(component, ColorComponent::Hue)
                min="0"
                max=component.maximum()
                step="1"
                aria-label=label
                prop:value=move || state.color.get().component(component)
                on:input=move |event| {
                    if let Some(color) = state
                        .color
                        .get_untracked()
                        .with_component(component, &event_target_value(&event))
                    {
                        state.select(color);
                    }
                }
                on:change=move |_| state.flush()
            />
        </label>
    }
}

#[component]
fn ColorInputHex(state: ColorInputState, input_id: String) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div class="ui-color-input-footer">
            <span
                class="ui-color-preview"
                aria-hidden="true"
                style:background-color=move || state.color.get().rgb().to_string()
            ></span>
            <TextInput
                id=input_id
                value=state.hex
                aria_label=t_string!(i18n, color_picker.hex).to_owned()
                placeholder="#rrggbb"
                autocomplete="off"
                max_length=7
                error=Signal::derive(move || {
                    RgbColor::try_new(&state.hex.get())
                        .err()
                        .map(|_| t_string!(i18n, color_picker.hex_invalid).to_owned())
                })
                on_input=Callback::new(move |raw: String| {
                    if let Ok(color) = RgbColor::try_new(&raw.clone()) {
                        state.color.set(HsvColor::from_rgb(color));
                        state.queue(color);
                    }
                    state.hex.set(raw);
                })
            />
        </div>
    }
}
