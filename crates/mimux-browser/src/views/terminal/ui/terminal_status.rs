use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::HostSession;

use super::super::{
    terminal_activity::TerminalActivityContext,
    terminal_state::{
        TerminalSession, TerminalSessionsContext, TerminalStatus, TerminalStatusKind,
        terminal_status_label,
    },
};
use crate::shared::ui::lucide_icon::LucideIcon;

/// Announces the active terminal's connection status to assistive technology.
#[component]
pub(in crate::views::terminal) fn TerminalStatusAnnouncement() -> impl IntoView {
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;

    view! {
        <span class="terminal-status-announcement" aria-live="polite" role="status">
            {move || {
                terminal_sessions
                    .with(|sessions| {
                        terminal_sessions_ctx
                            .active_terminal
                            .get()
                            .as_ref()
                            .and_then(|name| sessions.find(name))
                            .map(|session| {
                                terminal_status_label(i18n.get_locale(), session.status())
                            })
                    })
            }}
        </span>
    }
}

fn use_terminal_session_status(selected: HostSession) -> Memo<Option<TerminalStatus>> {
    let terminal_sessions = expect_context::<TerminalSessionsContext>().sessions;
    Memo::new(move |_| {
        terminal_sessions.with(|sessions| sessions.find(&selected).map(TerminalSession::status))
    })
}

#[component]
pub(in crate::views::terminal) fn TerminalSessionStatusGlyph(
    names: Vec<HostSession>,
    selected: HostSession,
    #[prop(default = 16)] size: u8,
) -> impl IntoView {
    let i18n = use_i18n();
    let status = use_terminal_session_status(selected);
    let activity = expect_context::<TerminalActivityContext>();
    move || {
        let status = status.get();
        if let Some(status) = status
            .filter(|status| !matches!(status, TerminalStatus::Connected | TerminalStatus::Paused))
        {
            return view! { <TerminalStatusGlyph status size show_attempt=true /> }.into_any();
        }
        if activity.has_pending(&names) {
            let glyph = view! {
                <span
                    class="terminal-status-idle"
                    role="img"
                    aria-label=move || t_string!(i18n, terminal_activity.attention)
                    title=move || t_string!(i18n, terminal_activity.attention)
                    data-terminal-activity="attention"
                >
                    <LucideIcon icon=icondata::LuBellDot size />
                </span>
            };
            return glyph.into_any();
        }
        if let Some(status) = status {
            view! { <TerminalStatusGlyph status size /> }.into_any()
        } else {
            let glyph = view! {
                <span
                    class="terminal-status-ended"
                    role="img"
                    aria-label=move || t_string!(i18n, terminal_status.ready)
                    title=move || t_string!(i18n, terminal_status.ready)
                >
                    <LucideIcon icon=icondata::LuCircle size />
                </span>
            };
            glyph.into_any()
        }
    }
}

/// Renders a non-color-only terminal connection state.
#[component]
pub(in crate::views::terminal) fn TerminalStatusGlyph(
    status: TerminalStatus,
    #[prop(default = 16)] size: u8,
    #[prop(optional)] show_attempt: bool,
) -> impl IntoView {
    let i18n = use_i18n();
    let kind = status.kind();
    let icon = match kind {
        TerminalStatusKind::Connecting => icondata::LuLoaderCircle,
        TerminalStatusKind::Connected => icondata::LuCircleCheck,
        TerminalStatusKind::Reconnecting => icondata::LuRefreshCw,
        TerminalStatusKind::Paused => icondata::LuCircle,
        TerminalStatusKind::HostUnavailable => icondata::LuCircleAlert,
        TerminalStatusKind::Failed => icondata::LuCircleX,
    };
    let connecting = kind == TerminalStatusKind::Connecting;
    let connected = kind == TerminalStatusKind::Connected;
    let warning = matches!(
        kind,
        TerminalStatusKind::Reconnecting | TerminalStatusKind::HostUnavailable
    );
    let failed = kind == TerminalStatusKind::Failed;
    let spinning = matches!(
        kind,
        TerminalStatusKind::Connecting | TerminalStatusKind::Reconnecting
    );
    let attempt = match status {
        TerminalStatus::Connecting if show_attempt => Some(0),
        TerminalStatus::Reconnecting { attempt } if show_attempt => Some(attempt.number()),
        _ => None,
    };

    view! {
        <span
            class="terminal-status-glyph"
            class:terminal-status-connecting=connecting
            class:terminal-status-connected=connected
            class:terminal-status-warning=warning
            class:terminal-status-failed=failed
            role="img"
            aria-label=move || terminal_status_label(i18n.get_locale(), status)
            title=move || terminal_status_label(i18n.get_locale(), status)
        >
            <span class="terminal-status-icon" class:terminal-status-spinning=spinning>
                <LucideIcon icon size />
            </span>
            {attempt
                .map(|attempt| {
                    view! {
                        <span class="terminal-status-retry-count" aria-hidden="true">
                            {format!(
                                "{attempt}/{}",
                                mimux_transport::limits::RECONNECT_ATTEMPTS_MAX,
                            )}
                        </span>
                    }
                })}
        </span>
    }
}
