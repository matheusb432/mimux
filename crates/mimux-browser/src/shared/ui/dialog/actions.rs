use leptos::prelude::*;

/// A dialog's fixed action slot. Submit buttons use `form_id` to address the body form.
#[slot]
pub struct DialogActions {
    pub children: ChildrenFn,
}
