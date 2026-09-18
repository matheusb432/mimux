use leptos::prelude::*;

use super::{
    super::page_title::PageTitleHelp, DialogModalHeader, actions::DialogActions,
    backdrop::DialogPresentation, surface::DialogSurface,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DialogModalSize {
    #[default]
    Compact,
    Expanded,
}

#[component]
pub fn DialogModal(
    #[prop(into)] title: Signal<String>,
    #[prop(into)] description: String,
    #[prop(optional)] size: DialogModalSize,
    #[prop(optional)] header: DialogModalHeader,
    #[prop(optional)] title_help: Option<PageTitleHelp>,
    #[prop(into)] close_label: String,
    #[prop(optional_no_strip)] title_icon: Option<ViewFn>,
    #[prop(optional, into)] close_disabled: Signal<bool>,
    #[prop(optional)] on_dismiss: Option<Callback<()>>,
    #[prop(optional)] on_close: Option<Callback<()>>,
    #[prop(optional)] actions: Option<DialogActions>,
    children: ChildrenFn,
) -> impl IntoView {
    view! {
        <DialogSurface
            title
            description
            close_label
            close_disabled
            header
            presentation=if size == DialogModalSize::Expanded {
                DialogPresentation::Expanded
            } else {
                DialogPresentation::Compact
            }
            title_help
            on_dismiss
            on_close=on_close
            title_icon=title_icon
            actions=actions
        >
            {children()}
        </DialogSurface>
    }
}
