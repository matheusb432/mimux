use leptos::prelude::*;

use super::{actions::DialogActions, backdrop::DialogPresentation, surface::DialogSurface};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DialogSheetPresentation {
    Floating,
    KeyboardDocked,
}

#[component]
pub fn DialogSheet(
    #[prop(into)] title: String,
    #[prop(into)] description: String,
    presentation: DialogSheetPresentation,
    #[prop(into)] close_label: String,
    #[prop(optional, into)] close_disabled: Signal<bool>,
    #[prop(optional)] actions: Option<DialogActions>,
    children: ChildrenFn,
) -> impl IntoView {
    view! {
        <DialogSurface
            title=title.into()
            description
            close_label
            close_disabled
            actions=actions
            presentation=if presentation == DialogSheetPresentation::KeyboardDocked {
                DialogPresentation::KeyboardDocked
            } else {
                DialogPresentation::Sheet
            }
        >
            {children()}
        </DialogSurface>
    }
}
