use leptos::prelude::*;

/// Retains existing layout-editor links while contextual settings own its primary entry.
#[component]
pub(crate) fn TerminalLayoutSettingsView() -> impl IntoView {
    view! { <super::layout_workspace::LayoutWorkspace /> }
}
