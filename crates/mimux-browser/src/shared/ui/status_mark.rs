//! A compact status for a screen header, in a tone color, that opens its details on tap.

use leptos::prelude::*;

use super::{lucide_icon::LucideIcon, spinner::Spinner};

/// How a [`StatusMark`] reads at a glance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatusMarkTone {
    /// Work in progress, with a spinner instead of an icon.
    #[default]
    Progress,
    /// News that asks nothing of the user.
    Info,
    Warning,
    Danger,
}

impl StatusMarkTone {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Progress => "progress",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Danger => "danger",
        }
    }
}

/// A round status button for the end of a screen's header, beside its actions, so it covers no
/// content and leaves the title its room: an icon, or a spinner for work in progress, in a tone
/// color. `label` says the status to assistive technology and as the button's tooltip; the tap
/// opens its details.
#[component]
pub fn StatusMark(
    #[prop(into)] tone: Signal<StatusMarkTone>,
    #[prop(into)] icon: Signal<icondata::Icon>,
    #[prop(into)] label: Signal<String>,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] state: Signal<&'static str>,
    on_open: Callback<()>,
) -> impl IntoView {
    let progress = move || tone.get() == StatusMarkTone::Progress;
    view! {
        <span class="ui-status-mark-layer" role="status">
            <button
                type="button"
                class="ui-status-mark"
                data-tone=move || tone.get().as_str()
                data-state=move || state.get()
                data-testid=test_id
                aria-label=move || label.get()
                title=move || label.get()
                aria-haspopup="dialog"
                on:click=move |_| on_open.run(())
            >
                <Spinner active=Signal::derive(progress) />
                <Show when=move || {
                    !progress()
                }>{move || view! { <LucideIcon icon=icon.get() size=18 /> }}</Show>
            </button>
        </span>
    }
}
