use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{agents::AGENT_THREADS_CLOSED_SHOWN, details::DetailsUrgency};

use crate::shared::{
    browser_storage::BrowserStorageKey,
    ui::{list_row::ListRow, lucide_icon::LucideIcon},
};

#[component]
pub(crate) fn DetailsZone(
    urgency: DetailsUrgency,
    count: Signal<usize>,
    children: ChildrenFn,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <Show when=move || { count.get() > 0 }>
            <section class="details-zone">
                <h3 class="details-zone-heading">
                    {move || match urgency {
                        DetailsUrgency::NeedsYou => t_string!(i18n, details.needs_you),
                        DetailsUrgency::ToReview => t_string!(i18n, details.to_review),
                        DetailsUrgency::Working => t_string!(i18n, details.working),
                        DetailsUrgency::Settled => t_string!(i18n, details.done),
                    }} <span>{move || count.get()}</span>
                </h3>
                {children()}
            </section>
        </Show>
    }
}

const CLOSED_OPEN: BrowserStorageKey<bool> = BrowserStorageKey::new("mimux.details.closed-open");

/// The closed threads under a heading that opens them, with `search` above them; while
/// `searching`, the rows are what it found rather than the newest.
#[component]
pub(crate) fn ClosedThreadList(
    count: Signal<usize>,
    searching: Signal<bool>,
    search: ViewFn,
    children: ChildrenFn,
) -> impl IntoView {
    let i18n = use_i18n();
    let (open, set_open) = CLOSED_OPEN.use_value();
    let children = StoredValue::new(children);
    let search = StoredValue::new(search);
    view! {
        <Show when=move || { count.get() > 0 || searching.get() }>
            <section class="details-closed">
                <ListRow
                    on_click=Callback::new(move |()| set_open.update(bool::toggle))
                    attr:aria-expanded=move || open.get().to_string()
                >
                    <LucideIcon icon=icondata::LuArchive size=18 />
                    <strong>{move || t_string!(i18n, details.closed)}</strong>
                    <span class="details-closed-count">{move || count.get()}</span>
                    <span class="details-closed-chevron" data-open=move || open.get().to_string()>
                        <LucideIcon icon=icondata::LuChevronDown size=18 />
                    </span>
                </ListRow>
                <Show when=move || {
                    open.get()
                }>
                    {search.with_value(ViewFn::run)} <Show when=move || !searching.get()>
                        <p class="details-closed-note">
                            {move || {
                                t_string!(
                                    i18n, details.closed_limit, shown = AGENT_THREADS_CLOSED_SHOWN
                                )
                            }}
                        </p>
                    </Show> {children.with_value(|children| children())}
                </Show>
            </section>
        </Show>
    }
}
