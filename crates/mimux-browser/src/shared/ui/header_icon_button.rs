use leptos::{html, prelude::*};

use super::icon_button::IconButton;

/// Renders an accessible icon-only action for a screen or panel header.
///
/// Use `node_ref`, `aria_controls`, and `aria_expanded` when the button controls a popover.
/// `preserve_focus` supports actions that should not blur a neighboring input on pointer press.
#[component]
pub fn HeaderIconButton(
    children: Children,
    on_click: Callback<()>,
    #[prop(into)] aria_label: Signal<String>,
    #[prop(optional)] node_ref: NodeRef<html::Button>,
    #[prop(optional, into)] test_id: MaybeProp<String>,
    #[prop(optional, into)] aria_controls: MaybeProp<String>,
    #[prop(optional, into)] aria_expanded: MaybeProp<bool>,
    #[prop(optional, into)] aria_pressed: MaybeProp<bool>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] aria_busy: Signal<bool>,
    #[prop(optional)] preserve_focus: bool,
) -> impl IntoView {
    view! {
        <IconButton
            node_ref=node_ref
            test_id=test_id
            aria_label_signal=aria_label
            aria_controls=aria_controls
            aria_expanded=aria_expanded
            aria_pressed=aria_pressed
            disabled=disabled
            aria_busy=aria_busy
            preserve_focus
            on_click=on_click
        >
            {children()}
        </IconButton>
    }
}
