//! What an app's frame shows in place of the app's page: while mimux opens or starts it, and when
//! it cannot.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};

use crate::shared::ui::{
    button::{Button, ButtonVariant},
    lucide_icon::LucideIcon,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppFrameNotice {
    Opening,
    /// Mimux runs the app's start command, shown as its program's name and arguments.
    Starting {
        command: String,
    },
    /// The frame's grant may have lapsed, or its page reported it expired.
    Reopening,
    /// The page reported its grant expired again right after a remount gave it a new one.
    ExpiredAgain,
    StartFailed,
    Stopped,
    Unreachable,
    NotConfigured,
    ProjectUnavailable,
    ProjectPathUnusable,
    /// The request failed for a reason the message names.
    RequestFailed {
        message: String,
    },
}

impl AppFrameNotice {
    const fn is_pending(&self) -> bool {
        matches!(
            self,
            Self::Opening | Self::Starting { .. } | Self::Reopening
        )
    }

    /// Whether the failure may pass by itself, as a network loss or an app's restart does, so the
    /// frame mounts again without waiting for Retry.
    pub(crate) const fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::StartFailed | Self::Stopped | Self::Unreachable | Self::RequestFailed { .. }
        )
    }

    /// Whether Retry can help.
    const fn offers_retry(&self) -> bool {
        self.is_transient() || matches!(self, Self::ExpiredAgain)
    }
}

/// The notice's message and its optional detail in `locale`.
fn notice_text(locale: Locale, notice: &AppFrameNotice, name: &str) -> (String, Option<String>) {
    let text =
        |message: &str, detail: Option<&str>| (message.to_owned(), detail.map(str::to_owned));
    match notice {
        AppFrameNotice::Opening => text(&td_string!(locale, apps.opening, name = name), None),
        AppFrameNotice::Starting { command } => text(
            &td_string!(locale, apps.starting, name = name),
            Some(command),
        ),
        AppFrameNotice::Reopening => text(
            &td_string!(locale, apps.reopening, name = name),
            Some(td_string!(locale, apps.reopening_detail)),
        ),
        AppFrameNotice::ExpiredAgain => text(
            &td_string!(locale, apps.expired_again, name = name),
            Some(td_string!(locale, apps.expired_again_detail)),
        ),
        AppFrameNotice::StartFailed => text(
            &td_string!(locale, apps.start_failed, name = name),
            Some(td_string!(locale, apps.start_failed_detail)),
        ),
        AppFrameNotice::Stopped => text(
            &td_string!(locale, apps.stopped, name = name),
            Some(td_string!(locale, apps.stopped_detail)),
        ),
        AppFrameNotice::Unreachable => text(
            &td_string!(locale, apps.unreachable, name = name),
            Some(td_string!(locale, apps.unreachable_detail)),
        ),
        AppFrameNotice::NotConfigured => text(
            &td_string!(locale, apps.not_configured, name = name),
            Some(td_string!(locale, apps.not_configured_detail)),
        ),
        AppFrameNotice::ProjectUnavailable => {
            text(td_string!(locale, apps.project_unavailable), None)
        }
        AppFrameNotice::ProjectPathUnusable => {
            text(td_string!(locale, apps.project_path_unusable), None)
        }
        AppFrameNotice::RequestFailed { message } => text(
            &td_string!(locale, apps.request_failed, name = name),
            Some(message),
        ),
    }
}

#[component]
pub(crate) fn AppFrameStatus(
    #[prop(into)] app_name: Signal<String>,
    notice: AppFrameNotice,
    #[prop(optional)] on_retry: Option<Callback<()>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let pending = notice.is_pending();
    let command = matches!(notice, AppFrameNotice::Starting { .. });
    let retry = on_retry.filter(|_| notice.offers_retry());
    let text = Memo::new(move |_| notice_text(i18n.get_locale(), &notice, &app_name.get()));
    view! {
        <div
            class="app-frame-status"
            role=if pending { "status" } else { "alert" }
            aria-live=if pending { "polite" } else { "assertive" }
            data-pending=pending.to_string()
        >
            <span class="app-frame-status-icon" aria-hidden="true">
                <LucideIcon
                    icon=if pending { icondata::LuLoaderCircle } else { icondata::LuCircleAlert }
                    size=28
                />
            </span>
            <p class="app-frame-status-message">{move || text.get().0}</p>
            {move || {
                text.get()
                    .1
                    .map(|detail| {
                        view! {
                            <p class="app-frame-status-detail" data-command=command.to_string()>
                                {detail}
                            </p>
                        }
                    })
            }}
            {retry
                .map(|retry| {
                    view! {
                        <Button variant=ButtonVariant::Secondary on_click=retry>
                            {move || t_string!(i18n, common.retry)}
                        </Button>
                    }
                })}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_failures_that_may_pass_by_themselves_mount_again_without_retry() {
        for notice in [
            AppFrameNotice::StartFailed,
            AppFrameNotice::Stopped,
            AppFrameNotice::Unreachable,
            AppFrameNotice::RequestFailed {
                message: "The network is offline.".to_owned(),
            },
        ] {
            assert!(notice.is_transient(), "{notice:?}");
            assert!(notice.offers_retry(), "{notice:?}");
        }
        assert!(
            !AppFrameNotice::ExpiredAgain.is_transient(),
            "a page that keeps expiring waits for Retry"
        );
        assert!(AppFrameNotice::ExpiredAgain.offers_retry());
        for notice in [
            AppFrameNotice::NotConfigured,
            AppFrameNotice::ProjectUnavailable,
            AppFrameNotice::ProjectPathUnusable,
            AppFrameNotice::Opening,
            AppFrameNotice::Reopening,
        ] {
            assert!(!notice.is_transient(), "{notice:?}");
            assert!(!notice.offers_retry(), "{notice:?}");
        }
    }
}
