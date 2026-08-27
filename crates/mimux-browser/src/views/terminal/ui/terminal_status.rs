use leptos::prelude::*;
use mimux_i18n::use_i18n;
use mimux_models::SessionName;

use super::super::terminal_state::{
    TerminalSession, TerminalSessionsContext, TerminalStatus, TerminalStatusKind,
    terminal_status_label,
};
use crate::shared::ui::lucide_icon::LucideIcon;

/// Selects which session states receive a status glyph.
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(in crate::views::terminal) enum TerminalSessionStatusGlyphPresentation {
    /// Shows a glyph for every connection state.
    #[default]
    AllStatuses,
    /// Omits the stable connected state while preserving connection activity and failures.
    HideConnected,
}

impl TerminalSessionStatusGlyphPresentation {
    const fn shows(self, kind: TerminalStatusKind) -> bool {
        match self {
            Self::AllStatuses => true,
            Self::HideConnected => !matches!(kind, TerminalStatusKind::Connected),
        }
    }
}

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
    #[prop(optional)] presentation: TerminalSessionStatusGlyphPresentation,
) -> impl IntoView {
    let status = use_terminal_session_status(name);

    view! {
        {move || {
            status
                .get()
                .filter(|status| presentation.shows(status.kind()))
                .map(|status| view! { <TerminalStatusGlyph status size /> })
        }}
    }
}

/// Renders a non-color-only terminal connection state.
#[component]
pub(in crate::views::terminal) fn TerminalStatusGlyph(
    status: TerminalStatus,
    #[prop(default = 16)] size: u8,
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

    view! {
        <span
            class="inline-flex shrink-0"
            class:text-dim=connecting
            class:text-accent=connected
            class:text-warning=warning
            class:text-danger=failed
            class:motion-safe:animate-spin=spinning
            aria-hidden="true"
            title=move || terminal_status_label(i18n.get_locale(), status)
        >
            <LucideIcon icon size />
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_session_glyph_hides_only_the_connected_state() {
        let presentation = TerminalSessionStatusGlyphPresentation::HideConnected;

        assert!(!presentation.shows(TerminalStatusKind::Connected));
        for kind in [
            TerminalStatusKind::Connecting,
            TerminalStatusKind::Degraded,
            TerminalStatusKind::Reconnecting,
            TerminalStatusKind::Failed,
        ] {
            assert!(
                presentation.shows(kind),
                "expected {kind:?} to remain visible"
            );
        }
    }

    #[test]
    fn default_session_glyph_shows_the_connected_state() {
        assert!(
            TerminalSessionStatusGlyphPresentation::default().shows(TerminalStatusKind::Connected)
        );
    }
}
