use leptos::prelude::*;
use mimux_models::SessionName;

use super::super::{
    TerminalSession, TerminalSessionsContext,
    terminal_state::{TerminalStatus, TerminalStatusKind},
};
use crate::shared::ui::LucideIcon;

fn use_terminal_session_status(name: SessionName) -> Memo<Option<TerminalStatus>> {
    let terminal_sessions = expect_context::<TerminalSessionsContext>().sessions;
    Memo::new(move |_| {
        terminal_sessions.with(|sessions| sessions.find(&name).map(TerminalSession::status))
    })
}

#[component]
pub(in crate::views::terminal) fn TerminalSessionStatusGlyph(
    name: SessionName,
    #[prop(default = 16)] size: u8,
) -> impl IntoView {
    let status = use_terminal_session_status(name);

    view! { {move || { status.get().map(|status| view! { <TerminalStatusGlyph status size /> }) }} }
}

/// Renders a non-color-only terminal connection state.
#[component]
pub(in crate::views::terminal) fn TerminalStatusGlyph(
    status: TerminalStatus,
    #[prop(default = 16)] size: u8,
) -> impl IntoView {
    let (icon, class, spinning) = match status.kind {
        TerminalStatusKind::Connecting => (icondata::LuLoaderCircle, "text-dim", true),
        TerminalStatusKind::Connected => (icondata::LuCircleCheck, "text-accent", false),
        TerminalStatusKind::Degraded => (icondata::LuTriangleAlert, "text-amber", false),
        TerminalStatusKind::Reconnecting => (icondata::LuRefreshCw, "text-amber", true),
        TerminalStatusKind::Failed => (icondata::LuCircleX, "text-danger", false),
    };

    view! {
        <span
            class=format!("inline-flex shrink-0 {class}")
            class:motion-safe:animate-spin=spinning
            aria-hidden="true"
            title=status.label
        >
            <LucideIcon icon size />
        </span>
    }
}
