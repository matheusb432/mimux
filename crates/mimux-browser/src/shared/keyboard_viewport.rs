use leptos::prelude::*;

/// One uninterrupted period during which the software keyboard is shown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SoftwareKeyboardShowing(u32);

impl SoftwareKeyboardShowing {
    pub(crate) fn after(previous: Option<Self>) -> Self {
        Self(previous.map_or(0, |Self(id)| id.wrapping_add(1)))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SoftwareKeyboardContext {
    pub shown: Signal<bool>,
    pub showing: Signal<Option<SoftwareKeyboardShowing>>,
    pub inset_height_px: Signal<f64>,
}
