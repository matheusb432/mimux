use leptos::prelude::*;

/// Selects the placement of a [`NoticePanel`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum NoticePanelPresentation {
    /// Participates in the surrounding layout.
    #[default]
    Inline,
    /// Covers its positioned container while preserving that container's size.
    Overlay,
}

impl NoticePanelPresentation {
    #[inline]
    const fn as_str(self) -> &'static str {
        match self {
            Self::Inline => "inline",
            Self::Overlay => "overlay",
        }
    }
}

/// Renders bordered informational content inline or over a positioned container.
#[component]
pub fn NoticePanel(
    children: Children,
    #[prop(optional)] presentation: NoticePanelPresentation,
    #[prop(optional, into)] hidden: Signal<bool>,
) -> impl IntoView {
    view! {
        <div
            class="ui-notice-panel"
            data-presentation=presentation.as_str()
            class:ui-notice-panel-hidden=move || hidden.get()
        >
            {children()}
        </div>
    }
}
