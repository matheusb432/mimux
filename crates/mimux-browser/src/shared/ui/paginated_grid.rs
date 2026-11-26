use std::{num::NonZeroUsize, ops::Range};

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;

use super::{icon_button::IconButton, lucide_icon::LucideIcon};

/// Provides reactive page state and navigation for a bounded collection.
#[derive(Clone, Copy)]
pub struct PaginationData {
    page: RwSignal<u32>,
    item_count: Signal<usize>,
    page_size: NonZeroUsize,
}

impl PaginationData {
    fn new(page: RwSignal<u32>, item_count: Signal<usize>, page_size: NonZeroUsize) -> Self {
        Self {
            page,
            item_count,
            page_size,
        }
    }

    /// Returns the current one-based page number.
    pub fn page(self) -> u32 {
        self.page.get()
    }

    /// Returns the page count, with one page representing an empty collection.
    pub fn page_count(self) -> u32 {
        let page_count = self.item_count.get().div_ceil(self.page_size.get()).max(1);

        u32::try_from(page_count).unwrap_or(u32::MAX)
    }

    /// Returns the item range visible on the current page.
    pub fn visible_range(self) -> Range<usize> {
        visible_item_range(self.page(), self.page_size.get(), self.item_count.get())
    }

    /// Reports whether navigation to an earlier page is possible.
    pub fn has_previous(self) -> bool {
        self.page() > 1
    }

    /// Reports whether navigation to a later page is possible.
    pub fn has_next(self) -> bool {
        self.page() < self.page_count()
    }

    /// Reports whether the collection needs pagination controls.
    pub fn has_multiple_pages(self) -> bool {
        self.item_count.get() > self.page_size.get()
    }

    /// Selects the first page.
    pub fn first(self) {
        self.page.set(1);
    }

    /// Selects the previous page without moving below page one.
    pub fn previous(self) {
        self.page
            .update(|page| *page = page.saturating_sub(1).max(1));
    }

    /// Selects the next page without moving beyond the final page.
    pub fn next(self) {
        let page_count = self.page_count();
        self.page
            .update(|page| *page = page.saturating_add(1).min(page_count));
    }

    /// Selects the final page.
    pub fn last(self) {
        self.page.set(self.page_count());
    }
}

/// Creates pagination state and keeps its page valid as the item count changes.
pub fn use_pagination(
    item_count: Signal<usize>,
    page_size: NonZeroUsize,
    page_initial: u32,
) -> PaginationData {
    let pagination_data =
        PaginationData::new(RwSignal::new(page_initial.max(1)), item_count, page_size);

    Effect::new(move |_| {
        let page_count = pagination_data.page_count();
        // Leaves the page untouched while it stays valid, so a count change does not rerender it.
        pagination_data.page.maybe_update(|page| {
            let clamped = (*page).clamp(1, page_count);
            std::mem::replace(page, clamped) != clamped
        });
    });

    pagination_data
}

fn visible_item_range(page: u32, page_size: usize, item_count: usize) -> Range<usize> {
    let page_index = page.saturating_sub(1) as usize;
    let start = page_index.saturating_mul(page_size).min(item_count);
    let end = start.saturating_add(page_size).min(item_count);

    start..end
}

/// Renders caller-provided grid items followed by pagination controls when needed.
///
/// Use [`PaginationData::visible_range`] to select the children passed to this component.
#[component]
pub fn PaginatedGrid(
    children: Children,
    pagination_data: PaginationData,
    #[prop(into)] aria_label: String,
    #[prop(default = false)] reserve_pagination_space: bool,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div class="ui-paginated-grid" role="group" aria-label=aria_label>
            {children()}
        </div>

        <Show
            when=move || pagination_data.has_multiple_pages()
            fallback=move || {
                reserve_pagination_space
                    .then(|| {
                        view! {
                            <div
                                class="ui-paginated-grid-pagination-placeholder"
                                aria-hidden="true"
                            ></div>
                        }
                    })
            }
        >
            <nav
                role="navigation"
                aria-label=t_string!(i18n, pagination.label)
                data-page=move || pagination_data.page().to_string()
                data-total-pages=move || pagination_data.page_count().to_string()
                class="ui-paginated-grid-pagination"
            >
                <IconButton
                    aria_label=t_string!(i18n, pagination.first_page)
                    disabled=Signal::derive(move || !pagination_data.has_previous())
                    on_click=Callback::new(move |()| pagination_data.first())
                >
                    <LucideIcon icon=icondata::LuChevronsLeft size=18 />
                </IconButton>
                <IconButton
                    aria_label=t_string!(i18n, pagination.previous_page)
                    disabled=Signal::derive(move || !pagination_data.has_previous())
                    on_click=Callback::new(move |()| pagination_data.previous())
                >
                    <LucideIcon icon=icondata::LuChevronLeft size=18 />
                </IconButton>
                <span class="ui-paginated-grid-page-label" aria-live="polite">
                    {move || {
                        format!("{} / {}", pagination_data.page(), pagination_data.page_count())
                    }}
                </span>
                <IconButton
                    aria_label=t_string!(i18n, pagination.next_page)
                    disabled=Signal::derive(move || !pagination_data.has_next())
                    on_click=Callback::new(move |()| pagination_data.next())
                >
                    <LucideIcon icon=icondata::LuChevronRight size=18 />
                </IconButton>
                <IconButton
                    aria_label=t_string!(i18n, pagination.last_page)
                    disabled=Signal::derive(move || !pagination_data.has_next())
                    on_click=Callback::new(move |()| pagination_data.last())
                >
                    <LucideIcon icon=icondata::LuChevronsRight size=18 />
                </IconButton>
            </nav>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_item_range_limits_each_page_and_the_final_remainder() {
        assert_eq!(visible_item_range(1, 30, 76), 0..30);
        assert_eq!(visible_item_range(2, 30, 76), 30..60);
        assert_eq!(visible_item_range(3, 30, 76), 60..76);
    }
}
