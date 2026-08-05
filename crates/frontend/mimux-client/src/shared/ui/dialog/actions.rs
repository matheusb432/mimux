use leptos::prelude::*;

/// Selects the layout used by a dialog action row.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DialogActionsPresentation {
    /// Places actions in the modal content area.
    #[default]
    Modal,
    /// Docks actions to the bottom of a sheet with a separating border.
    Sheet,
}

/// Renders a dialog action row with equal-width action slots.
#[component]
pub fn DialogActions(
    children: Children,
    #[prop(optional)] presentation: DialogActionsPresentation,
) -> impl IntoView {
    let sheet = presentation == DialogActionsPresentation::Sheet;

    view! {
        <div
            class="grid grid-flow-col auto-cols-fr gap-2"
            class=("shrink-0", sheet)
            class=("border-t", sheet)
            class=("border-line", sheet)
            class=("bg-bg2", sheet)
            class=("px-4", sheet)
            class=("py-3", sheet)
        >
            {children()}
        </div>
    }
}
