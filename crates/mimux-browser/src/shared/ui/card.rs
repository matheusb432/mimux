use leptos::prelude::*;
use mimux_ui_contracts::test_ids;

/// Selects the spacing and test contract of a [`Card`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum CardPresentation {
    /// Groups settings rows with standard section spacing.
    #[default]
    Settings,
    /// Groups list rows without adding section spacing or a settings test hook.
    List,
}

/// Groups rows on a bordered surface.
#[component]
pub fn Card(
    children: Children,
    #[prop(optional)] presentation: CardPresentation,
    #[prop(optional, into)] role: Option<String>,
    #[prop(optional, into)] aria_label: Option<Signal<String>>,
) -> impl IntoView {
    let settings = presentation == CardPresentation::Settings;
    let test_id = settings.then_some(test_ids::SETTINGS_CARD.value());

    view! {
        <div
            data-testid=test_id
            class="overflow-hidden rounded-lg border border-line bg-surface"
            class=("mb-1.5", settings)
            role=role
            aria-label=move || aria_label.map(|label| label.get())
        >
            {children()}
        </div>
    }
}
