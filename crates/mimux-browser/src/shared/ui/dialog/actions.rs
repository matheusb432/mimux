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

/// Separates circular actions from dialog content and aligns them to the trailing edge.
#[component]
pub fn DialogActions(
    children: Children,
    #[prop(optional)] presentation: DialogActionsPresentation,
) -> impl IntoView {
    let sheet = presentation == DialogActionsPresentation::Sheet;

    view! {
        <div
            class="ui-dialog-actions"
            class:ui-dialog-actions-modal=!sheet
            class:ui-dialog-actions-sheet=sheet
        >
            {children()}
        </div>
    }
}
