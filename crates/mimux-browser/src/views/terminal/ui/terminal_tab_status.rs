use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{HostSession, agents::SessionMark};
use mimux_transport::client::ConnState;
use mimux_ui_contracts::test_ids;

use super::super::{
    terminal_activity::TerminalActivityContext,
    terminal_state::{TerminalSession, TerminalSessionsContext, TerminalStatus},
};
use crate::{shared::ui::lucide_icon::LucideIcon, views::agents::agents_feed::AgentsContext};

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum TabHealth {
    #[default]
    Ready,
    Connected,
    Connecting,
    Reconnecting,
    HostUnavailable,
    Failed,
}

impl TabHealth {
    fn from_status(status: Option<TerminalStatus>) -> Self {
        match status {
            Some(TerminalStatus::Connecting) => Self::Connecting,
            Some(TerminalStatus::Reconnecting { .. }) => Self::Reconnecting,
            Some(TerminalStatus::HostUnavailable) => Self::HostUnavailable,
            Some(TerminalStatus::Failed) => Self::Failed,
            Some(TerminalStatus::Connected) => Self::Connected,
            Some(TerminalStatus::Paused) | None => Self::Ready,
        }
    }

    pub(super) const fn value(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Connected => "connected",
            Self::Connecting => "connecting",
            Self::Reconnecting => "reconnecting",
            Self::HostUnavailable => "host-unavailable",
            Self::Failed => "failed",
        }
    }
}

pub(super) fn session_health(terminal: TerminalSessionsContext, name: &HostSession) -> TabHealth {
    // A hidden session waits for the visible terminal's grid before it starts connecting.
    let status = terminal.sessions.with(|sessions| {
        sessions
            .find(name)
            .filter(|session| session.connection != ConnState::New)
            .map(TerminalSession::status)
    });
    TabHealth::from_status(status)
}

/// What the session asks of the owner, after the MUX-0325 Tinted tabs pick: its agents' needs, or
/// for a session without agents its pending attention.
pub(super) fn session_mark(
    agents: AgentsContext,
    activity: TerminalActivityContext,
    name: &HostSession,
) -> Option<SessionMark> {
    agents.session_mark(name, activity.has_pending(std::slice::from_ref(name)))
}

pub(super) const fn mark_value(mark: Option<SessionMark>) -> &'static str {
    match mark {
        None => "none",
        Some(SessionMark::Attention) => "attention",
        Some(SessionMark::Finished) => "finished",
        Some(SessionMark::Failed) => "failed",
        Some(SessionMark::NeedsOwner) => "needs-owner",
    }
}

/// Tints a tab whose agent needs the owner or failed.
#[component]
pub(super) fn TerminalTabTint(mark: Signal<Option<SessionMark>>) -> impl IntoView {
    view! {
        <span
            aria-hidden="true"
            class="terminal-tab-tint"
            data-mark=move || mark_value(mark.get())
        ></span>
    }
}

#[component]
pub(super) fn TerminalTabStatus(health: Signal<TabHealth>) -> impl IntoView {
    view! {
        <span
            aria-hidden="true"
            class="terminal-tab-status"
            data-health=move || health.get().value()
        ></span>
    }
}

/// A failed connection or a host that does not answer, else the tab's mark: a check once an agent
/// finished unseen and the attention dot for a session without agents; [`TerminalTabTint`] marks an
/// agent that needs the owner or failed.
#[component]
pub(super) fn TerminalTabNotice(
    health: Signal<TabHealth>,
    mark: Signal<Option<SessionMark>>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        {move || match (health.get(), mark.get()) {
            (TabHealth::Failed, _) => {
                view! {
                    <span
                        role="img"
                        aria-label=move || t_string!(i18n, terminal_status.failed)
                        class="terminal-tab-failure"
                    >
                        <LucideIcon icon=icondata::LuCircleX size=14 />
                    </span>
                }
                    .into_any()
            }
            (TabHealth::HostUnavailable, _) => {
                view! {
                    <span
                        role="img"
                        aria-label=move || t_string!(i18n, terminal_status.host_unavailable)
                        class="terminal-tab-failure"
                        data-tone="warning"
                    >
                        <LucideIcon icon=icondata::LuCircleAlert size=14 />
                    </span>
                }
                    .into_any()
            }
            (_, Some(SessionMark::NeedsOwner | SessionMark::Failed) | None) => ().into_any(),
            (_, Some(SessionMark::Finished)) => {
                // The tab's tint says so; the rail's third of the width leaves no room for a glyph.
                view! {
                    <span
                        role="img"
                        aria-label=move || mark_label(i18n.get_locale(), SessionMark::Finished)
                        class="terminal-tab-finished"
                    >
                        <LucideIcon icon=icondata::LuCheck size=14 />
                    </span>
                }
                    .into_any()
            }
            (_, Some(SessionMark::Attention)) => {
                view! {
                    <span
                        role="img"
                        aria-label=move || t_string!(i18n, terminal_activity.attention)
                        class="terminal-tab-attention"
                    ></span>
                }
                    .into_any()
            }
        }}
    }
}

pub(super) fn mark_label(locale: Locale, mark: SessionMark) -> String {
    match mark {
        SessionMark::NeedsOwner => td_string!(locale, agents.mark_needs_owner).to_owned(),
        SessionMark::Failed => td_string!(locale, agents.mark_failed).to_owned(),
        SessionMark::Finished => td_string!(locale, agents.mark_finished).to_owned(),
        SessionMark::Attention => td_string!(locale, terminal_activity.attention).to_owned(),
    }
}

#[component]
pub(super) fn TerminalSessionSegments(
    names: Vec<HostSession>,
    active: Memo<bool>,
) -> impl IntoView {
    let terminal = expect_context::<TerminalSessionsContext>();
    let activity = expect_context::<TerminalActivityContext>();
    let agents = expect_context::<AgentsContext>();
    view! {
        <span
            aria-hidden="true"
            class="terminal-session-segments"
            data-active=move || active.get().to_string()
        >
            {names
                .into_iter()
                .map(|name| {
                    let selected_name = name.clone();
                    view! {
                        <span
                            class="terminal-session-segment"
                            data-testid=test_ids::TERMINAL_SESSION_SEGMENT.value()
                            data-session-name=name.to_string()
                            data-rail-target=name.to_string()
                            data-selected=move || {
                                terminal
                                    .active_terminal
                                    .with(|active| active.as_ref() == Some(&selected_name))
                                    .to_string()
                            }
                            data-health={
                                let name = name.clone();
                                move || session_health(terminal, &name).value()
                            }
                            data-mark=move || mark_value(session_mark(agents, activity, &name))
                        ></span>
                    }
                })
                .collect_view()}
        </span>
    }
}
