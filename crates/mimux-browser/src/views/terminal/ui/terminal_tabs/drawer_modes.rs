//! The workspace's section row: each section's icon over its short label, and the guide of the
//! section shown at the row's end. The gallery renders it without a workspace.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;

use crate::shared::ui::guided_tour::{GuidedTourControl, GuidedTourIcon};

#[component]
pub(crate) fn DrawerModes(
    /// The shown section's guide, which the row's end starts.
    #[prop(into)]
    guide: Signal<Option<GuidedTourControl>>,
    /// Runs before the guide starts, such as closing the drawer over it.
    on_guide: Callback<()>,
    children: Children,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div class="terminal-drawer-modes">
            {children()}
            {move || {
                guide
                    .get()
                    .map(|tour| {
                        view! {
                            <button
                                type="button"
                                class="ui-tab-rail-control terminal-drawer-guide"
                                aria-label=move || t_string!(i18n, guided_tour.start)
                                on:click=move |_| {
                                    on_guide.run(());
                                    tour.start();
                                }
                            >
                                <GuidedTourIcon control=tour />
                            </button>
                        }
                    })
            }}
        </div>
    }
}

/// One section of the row.
#[component]
pub(crate) fn DrawerMode(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] selected: Signal<bool>,
    on_select: Callback<()>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(default = None)] test_id: Option<&'static str>,
    /// The section's icon.
    children: Children,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="ui-tab-rail-control terminal-drawer-mode"
            data-testid=test_id
            aria-pressed=move || selected.get().to_string()
            data-selected=move || selected.get().to_string()
            prop:disabled=disabled
            on:click=move |_| {
                if !disabled.get_untracked() {
                    on_select.run(());
                }
            }
        >
            <span class="terminal-drawer-mode-glyph" aria-hidden="true">
                {children()}
            </span>
            <span class="terminal-drawer-mode-label">{move || label.get()}</span>
        </button>
    }
}
