use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::SessionName;
use mimux_ui_contracts::test_ids;

use super::super::{
    terminal_activity::TerminalActivityContext,
    terminal_state::{TerminalSession, TerminalSessionsContext, TerminalStatus},
};

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum TabHealth {
    #[default]
    Ready,
    Connected,
    Attention,
    Connecting,
    Degraded,
    Reconnecting,
    Failed,
}

impl TabHealth {
    fn from_status(status: Option<TerminalStatus>, attention: bool) -> Self {
        match status {
            Some(TerminalStatus::Connecting) => Self::Connecting,
            Some(TerminalStatus::Degraded) => Self::Degraded,
            Some(TerminalStatus::Reconnecting { .. }) => Self::Reconnecting,
            Some(TerminalStatus::Failed) => Self::Failed,
            _ if attention => Self::Attention,
            Some(TerminalStatus::Connected) => Self::Connected,
            None => Self::Ready,
        }
    }

    pub(super) const fn value(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Connected => "connected",
            Self::Attention => "attention",
            Self::Connecting => "connecting",
            Self::Degraded => "degraded",
            Self::Reconnecting => "reconnecting",
            Self::Failed => "failed",
        }
    }
}

pub(super) fn session_health(
    terminal: TerminalSessionsContext,
    activity: TerminalActivityContext,
    name: &SessionName,
) -> TabHealth {
    let status = terminal
        .sessions
        .with(|sessions| sessions.find(name).map(TerminalSession::status));
    TabHealth::from_status(status, activity.has_pending(std::slice::from_ref(name)))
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

#[component]
pub(super) fn TerminalTabNotice(health: Signal<TabHealth>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        {move || match health.get() {
            TabHealth::Failed => {
                view! {
                    <span
                        role="img"
                        aria-label=move || t_string!(i18n, terminal_status.failed)
                        class="inline-flex shrink-0 text-terminal-failure"
                    >
                        <crate::shared::ui::lucide_icon::LucideIcon
                            icon=icondata::LuCircleX
                            size=14
                        />
                    </span>
                }
                    .into_any()
            }
            TabHealth::Attention => {
                view! {
                    <span
                        role="img"
                        aria-label=move || t_string!(i18n, terminal_activity.attention)
                        class="terminal-tab-attention"
                    ></span>
                }
                    .into_any()
            }
            _ => ().into_any(),
        }}
    }
}

#[component]
pub(super) fn TerminalSessionSegments(
    names: Vec<SessionName>,
    active: Memo<bool>,
) -> impl IntoView {
    let terminal = expect_context::<TerminalSessionsContext>();
    let activity = expect_context::<TerminalActivityContext>();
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
                            data-health=move || session_health(terminal, activity, &name).value()
                        ></span>
                    }
                })
                .collect_view()}
        </span>
    }
}

#[component]
pub(crate) fn TerminalNoticeBadge() -> impl IntoView {
    let i18n = use_i18n();
    let terminal = expect_context::<TerminalSessionsContext>();
    let activity = expect_context::<TerminalActivityContext>();
    let notices = Memo::new(move |_| {
        let selected = activity.selected();
        terminal.sessions.with(|sessions| {
            sessions
                .sessions()
                .iter()
                .filter(|session| selected.as_ref() != Some(&session.name))
                .fold((0usize, false), |(count, failing), session| {
                    let failed = session.status() == TerminalStatus::Failed;
                    (
                        count
                            + usize::from(
                                failed || activity.has_pending(std::slice::from_ref(&session.name)),
                            ),
                        failing || failed,
                    )
                })
        })
    });
    view! {
        <span
            role="status"
            data-testid=test_ids::TERMINAL_NOTICE_BADGE.value()
            aria-label=move || {
                t_string!(i18n, terminal_activity.notice_count, count = notices.get().0)
            }
            class="terminal-notice-badge"
            class:hidden=move || notices.get().0 == 0
            class:bg-terminal-failure=move || notices.get().1
            class:text-on-terminal-failure=move || notices.get().1
            class:bg-text=move || !notices.get().1
        >
            {move || notices.get().0}
        </span>
    }
}
