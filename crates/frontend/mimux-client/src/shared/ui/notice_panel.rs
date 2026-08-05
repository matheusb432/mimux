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

/// Renders bordered informational content inline or over a positioned container.
#[component]
pub fn NoticePanel(
    children: Children,
    #[prop(optional)] presentation: NoticePanelPresentation,
    #[prop(optional, into)] hidden: Signal<bool>,
) -> impl IntoView {
    let inline = presentation == NoticePanelPresentation::Inline;
    let overlay = presentation == NoticePanelPresentation::Overlay;

    view! {
        <div
            class="border border-dashed border-line px-3 text-center"
            class:rounded-lg=inline
            class:py-7=inline
            class=("text-[13px]", inline)
            class:text-faint=inline
            class:absolute=overlay
            class:inset-0=overlay
            class=("z-(--z-content-overlay)", overlay)
            class:flex=overlay
            class:flex-col=overlay
            class:items-center=overlay
            class:justify-center=overlay
            class:rounded-xl=overlay
            class:bg-surface=overlay
            class:hidden=move || hidden.get()
        >
            {children()}
        </div>
    }
}
