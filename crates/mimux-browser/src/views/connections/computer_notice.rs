//! Tells the user which computer the app calls and why, when it is not the preferred one.

use leptos::prelude::*;
use leptos_i18n::t_string;
use leptos_router::{NavigateOptions, hooks::use_location};
use mimux_i18n::use_i18n;

use super::{
    computer_monitor::PreferredComputerStatus,
    computer_switcher::report_computer_change_error,
    computers::{self, ComputerChange, ComputerSelection, computer_name},
};
use crate::shared::{
    toast::toast_context::ToastContext, ui::lucide_icon::LucideIcon,
    unsaved_changes::use_guarded_navigate,
};

const CONNECTIONS_PATH: &str = "/settings/connections";

/// Explains that the app moved to another computer, and offers the preferred one once it answers
/// again. Dismissing it lasts until the preferred computer's state changes.
#[component]
pub(crate) fn ComputerFallbackNotice() -> impl IntoView {
    let selection = expect_context::<ComputerSelection>();
    if !selection.is_fallback() {
        return ().into_any();
    }
    let i18n = use_i18n();
    let status = expect_context::<PreferredComputerStatus>();
    let toasts = expect_context::<ToastContext>();
    let location = use_location();
    let navigate = use_guarded_navigate();
    let open_connections = Callback::new(move |()| {
        navigate(CONNECTIONS_PATH, NavigateOptions::default());
    });
    let dismissed_while_answering = RwSignal::new(None::<bool>);
    let preferred = computer_name(&selection.preferred).to_owned();
    let current = computer_name(&selection.selected).to_owned();
    let selection = StoredValue::new(selection);
    let answering = status.answering;
    let visible = move || {
        location.pathname.get() != CONNECTIONS_PATH
            && dismissed_while_answering.get() != Some(answering.get())
    };
    let message = {
        let preferred = preferred.clone();
        let current = current.clone();
        move || {
            if answering.get() {
                t_string!(
                    i18n,
                    connections.preferred_back_notice,
                    preferred = preferred.as_str()
                )
            } else {
                t_string!(
                    i18n,
                    connections.fallback_notice,
                    preferred = preferred.as_str(),
                    current = current.as_str()
                )
            }
        }
    };
    let switch_back = move |_| {
        let result = selection.with_value(|selection| {
            computers::change(selection, ComputerChange::SwitchTo(&selection.preferred))
        });
        if let Err(error) = result {
            toasts.error(report_computer_change_error(
                i18n.get_locale_untracked(),
                error,
            ));
        }
    };
    let dismiss = move |_| dismissed_while_answering.set(Some(answering.get_untracked()));
    view! {
        <Show when=visible>
            <aside
                class="connection-notice"
                role="status"
                data-computer-fallback=move || {
                    if answering.get() { "preferred-answering" } else { "preferred-silent" }
                }
            >
                <span>{message.clone()}</span>
                <Show
                    when=move || answering.get()
                    fallback=move || {
                        view! {
                            <button
                                type="button"
                                class="connection-notice-action"
                                on:click=move |_| open_connections.run(())
                            >
                                {t_string!(i18n, connections.title)}
                            </button>
                        }
                    }
                >
                    <button type="button" class="connection-notice-action" on:click=switch_back>
                        {t_string!(i18n, connections.switch_back)}
                    </button>
                </Show>
                <button type="button" class="connection-notice-action" on:click=dismiss>
                    {{
                        let current = current.clone();
                        move || {
                            if answering.get() {
                                t_string!(
                                    i18n, connections.stay_on_computer, computer = current.as_str()
                                )
                            } else {
                                t_string!(i18n, connections.dismiss_notice).to_owned()
                            }
                        }
                    }}
                </button>
            </aside>
        </Show>
    }
    .into_any()
}

/// Names the computer the app calls and opens Connections, when the app knows several computers.
#[component]
pub(crate) fn CurrentComputerButton(on_open: Callback<()>) -> impl IntoView {
    let selection = expect_context::<ComputerSelection>();
    if !selection.has_alternatives() {
        return ().into_any();
    }
    let i18n = use_i18n();
    let fallback = selection.is_fallback();
    let current = computer_name(&selection.selected).to_owned();
    let preferred = computer_name(&selection.preferred).to_owned();
    let name = current.clone();
    let label = move || {
        if fallback {
            t_string!(
                i18n,
                connections.fallback_computer_label,
                computer = current.as_str(),
                preferred = preferred.as_str()
            )
        } else {
            t_string!(
                i18n,
                connections.current_computer_label,
                computer = current.as_str()
            )
        }
    };
    view! {
        <button
            type="button"
            class="current-computer"
            data-computer-fallback=fallback.to_string()
            aria-label=label
            on:click=move |_| on_open.run(())
        >
            <LucideIcon icon=icondata::LuMonitor size=16 />
            <span class="current-computer-name">{name}</span>
        </button>
    }
    .into_any()
}
