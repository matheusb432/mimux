use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::SessionName;

use super::super::{
    terminal_activity::TerminalActivityContext,
    terminal_state::{
        TerminalSession, TerminalSessionsContext, TerminalStatus, TerminalStatusKind,
        terminal_status_label,
    },
};
use crate::shared::ui::lucide_icon::LucideIcon;

fn use_terminal_session_status(selected: SessionName) -> Memo<Option<TerminalStatus>> {
    let terminal_sessions = expect_context::<TerminalSessionsContext>().sessions;
    Memo::new(move |_| {
        terminal_sessions.with(|sessions| sessions.find(&selected).map(TerminalSession::status))
    })
}

#[component]
pub(in crate::views::terminal) fn TerminalSessionStatusGlyph(
    names: Vec<SessionName>,
    selected: SessionName,
    #[prop(default = 16)] size: u8,
) -> impl IntoView {
    let i18n = use_i18n();
    let status = use_terminal_session_status(selected);
    let activity = expect_context::<TerminalActivityContext>();
    move || {
        let status = status.get();
        if let Some(status) = status.filter(|status| *status != TerminalStatus::Connected) {
            return view! { <TerminalStatusGlyph status size show_attempt=true /> }.into_any();
        }
        if activity.has_pending(&names) {
            let glyph = view! {
                <span
                    class="inline-flex shrink-0 text-accent"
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
                    class="inline-flex shrink-0 text-faint"
                    role="img"
                    aria-label=move || t_string!(i18n, terminal_status.ready)
                    title=move || t_string!(i18n, terminal_status.ready)
                >
                    <LucideIcon icon=icondata::LuCircleDashed size />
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
        TerminalStatusKind::Degraded => icondata::LuTriangleAlert,
        TerminalStatusKind::Reconnecting => icondata::LuRefreshCw,
        TerminalStatusKind::Failed => icondata::LuCircleX,
    };
    let connecting = kind == TerminalStatusKind::Connecting;
    let connected = kind == TerminalStatusKind::Connected;
    let warning = matches!(
        kind,
        TerminalStatusKind::Degraded | TerminalStatusKind::Reconnecting
    );
    let failed = kind == TerminalStatusKind::Failed;
    let spinning = matches!(
        kind,
        TerminalStatusKind::Connecting | TerminalStatusKind::Reconnecting
    );
    let attempt = show_attempt
        .then(|| match status {
            TerminalStatus::Connecting => Some(0),
            TerminalStatus::Reconnecting { attempt } => Some(attempt.number()),
            _ => None,
        })
        .flatten();

    view! {
        <span
            class="terminal-status-glyph"
            class:text-dim=connecting
            class:text-accent=connected
            class:text-warning=warning
            class:text-danger=failed
            role="img"
            aria-label=move || terminal_status_label(i18n.get_locale(), status)
            title=move || terminal_status_label(i18n.get_locale(), status)
        >
            <span class="inline-flex" class:motion-safe:animate-spin=spinning>
                <LucideIcon icon size />
            </span>
            {attempt
                .map(|attempt| {
                    view! {
                        <span class="text-caption tabular-nums" aria-hidden="true">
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
