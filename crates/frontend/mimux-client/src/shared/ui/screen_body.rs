use leptos::prelude::*;

/// Selects the overflow and gutter policy of a [`ScreenBody`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ScreenBodyPresentation {
    /// Uses the general-purpose scrollable screen gutter.
    #[default]
    Standard,
    /// Uses the vertical rhythm shared by settings screens.
    Settings,
    /// Uses the gutter shared by file-list screens.
    Files,
    /// Uses the gutter shared by terminal and project pickers.
    Picker,
    /// Keeps viewer-owned content within a non-scrolling body.
    Viewer,
}

/// Renders screen content with a semantic overflow and gutter policy.
#[component]
pub fn ScreenBody(
    children: Children,
    #[prop(optional)] presentation: ScreenBodyPresentation,
) -> impl IntoView {
    let scrollable = presentation != ScreenBodyPresentation::Viewer;
    let vertical_padding = matches!(
        presentation,
        ScreenBodyPresentation::Standard
            | ScreenBodyPresentation::Settings
            | ScreenBodyPresentation::Viewer
    );

    view! {
        <div
            class="flex min-h-0 flex-1 flex-col px-3 pb-4"
            class:overflow-auto=scrollable
            class=("[&>*]:shrink-0", scrollable)
            class:overflow-hidden=!scrollable
            class=("pt-1.5", vertical_padding)
        >
            {children()}
        </div>
    }
}
