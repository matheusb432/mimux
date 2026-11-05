//! A project on the Details screen, after the MUX-0337 "Projects fold, the most urgent opens"
//! pick: a row with its mark, its most urgent entry named and the rest counted, and a yellow count
//! of what needs the user, over its entries while it is open.

use leptos::prelude::*;

use crate::shared::ui::{
    guided_tour::GuidedTourAnchor, list_row::ListRow, lucide_icon::LucideIcon,
};

pub(crate) const PROJECT_ANCHOR: GuidedTourAnchor = GuidedTourAnchor::new("details-project");

/// How a part of a folded project's line reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DetailsSummaryTone {
    Plain,
    /// Something needs the user.
    Warning,
    /// An agent's turn failed.
    Danger,
}

impl DetailsSummaryTone {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Warning => "warning",
            Self::Danger => "danger",
        }
    }
}

/// One part of a folded project's line, such as "atlas-2 wants permission" or "1 working".
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DetailsSummarySegment {
    pub(crate) text: String,
    pub(crate) tone: DetailsSummaryTone,
}

#[component]
pub(crate) fn DetailsProject(
    /// The project's mark, or Other's.
    mark: ViewFn,
    #[prop(into)] name: Signal<String>,
    #[prop(into)] summary: Signal<Vec<DetailsSummarySegment>>,
    #[prop(into)] needs_you: Signal<usize>,
    #[prop(into)] open: Signal<bool>,
    on_toggle: Callback<()>,
    /// The project's entries, mounted while it is open.
    children: ChildrenFn,
) -> impl IntoView {
    view! {
        <section class="details-project" data-open=move || open.get().to_string()>
            <ListRow
                on_click=on_toggle
                attr:aria-expanded=move || open.get().to_string()
                attr:data-tour=PROJECT_ANCHOR.value()
            >
                {mark.run()}
                <span class="details-project-text">
                    <span class="details-project-name">{name}</span>
                    <span class="details-project-summary">
                        {move || {
                            summary
                                .get()
                                .into_iter()
                                .enumerate()
                                .map(|(index, segment)| {
                                    view! {
                                        {(index > 0).then_some(" · ")}
                                        <span data-tone=segment.tone.as_str()>{segment.text}</span>
                                    }
                                })
                                .collect_view()
                        }}
                    </span>
                </span>
                <Show when=move || { needs_you.get() > 0 }>
                    <span class="details-project-count">{move || needs_you.get()}</span>
                </Show>
                <span class="details-project-chevron" aria-hidden="true">
                    <LucideIcon icon=icondata::LuChevronDown size=18 />
                </span>
            </ListRow>
            <Show when=move || open.get()>
                <div class="details-project-entries">{children()}</div>
            </Show>
        </section>
    }
}
