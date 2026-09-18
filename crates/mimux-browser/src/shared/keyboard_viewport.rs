use leptos::prelude::*;

#[derive(Clone, Copy)]
pub(crate) struct SoftwareKeyboardContext {
    pub shown: Signal<bool>,
    pub inset_height_px: Signal<f64>,
}
