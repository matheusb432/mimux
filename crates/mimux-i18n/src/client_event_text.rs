use mimux_models::{
    RemoteHostPowerDown,
    connections::client_event::{
        ClientEventKind, GatewayMoveCause, LoggedSeverity, SessionClose, SessionOpenInterruption,
        SessionOpenStage, TerminalFailureCause, TerminalOpenStage,
    },
};

use crate::{Locale, host_state::host_sleep_duration, td_string};

/// A duration in `locale`'s short words as the connection log shows it, such as "340 ms", "12 s",
/// or "1 h 5 min".
#[must_use]
pub fn client_event_duration(locale: Locale, duration: std::time::Duration) -> String {
    match duration.as_secs() {
        0 => td_string!(
            locale,
            connections.log_duration_milliseconds,
            milliseconds = duration.as_millis()
        ),
        seconds @ 1..60 => td_string!(locale, connections.log_duration_seconds, seconds = seconds),
        _ => host_sleep_duration(locale, duration),
    }
}

/// What a client event says in `locale` as the connection log lists it, such as "Connection lost
/// after 2 min".
#[must_use]
pub fn client_event_text(locale: Locale, kind: &ClientEventKind) -> String {
    let duration = |duration| client_event_duration(locale, duration);
    let previous = |from: &Option<mimux_models::MachineName>| {
        from.as_ref().map_or_else(
            || td_string!(locale, connections.log_previous_computer).to_owned(),
            ToString::to_string,
        )
    };
    match kind {
        ClientEventKind::PageStarted(_) => {
            td_string!(locale, connections.log_event_started).to_owned()
        }
        ClientEventKind::PageHidden => td_string!(locale, connections.log_event_hidden).to_owned(),
        ClientEventKind::PageShown { hidden_for } => td_string!(
            locale,
            connections.log_event_shown,
            duration = duration(*hidden_for)
        ),
        ClientEventKind::SessionOpened {
            bootstrap,
            handshake,
        } => td_string!(
            locale,
            connections.log_event_opened,
            duration = duration(bootstrap.saturating_add(*handshake))
        ),
        ClientEventKind::SessionOpenFailed { stage, after, .. } => {
            open_failed_text(locale, *stage, duration(*after))
        }
        ClientEventKind::SessionClosed { lifetime, close } => {
            let duration = duration(*lifetime);
            match close {
                SessionClose::Lost { .. } => {
                    td_string!(locale, connections.log_event_lost, duration = duration)
                }
                SessionClose::Clean { .. } => {
                    td_string!(locale, connections.log_event_closed, duration = duration)
                }
            }
        }
        ClientEventKind::SessionOpenInterrupted {
            after,
            interruption,
            ..
        } => open_interrupted_text(locale, *interruption, duration(*after)),
        ClientEventKind::SessionUnresponsive { .. } => {
            td_string!(locale, connections.log_event_unresponsive).to_owned()
        }
        ClientEventKind::TerminalOpenFailed { stage, after } => {
            terminal_open_failed_text(locale, *stage, duration(*after))
        }
        ClientEventKind::TerminalFailed { cause } => terminal_failed_text(locale, *cause),
        ClientEventKind::GatewayMoved {
            from,
            cause: GatewayMoveCause::Unreachable,
        } => td_string!(
            locale,
            connections.log_event_moved_unreachable,
            from = previous(from)
        ),
        ClientEventKind::GatewayMoved {
            from,
            cause: GatewayMoveCause::Chosen,
        } => td_string!(
            locale,
            connections.log_event_moved_chosen,
            from = previous(from)
        ),
        ClientEventKind::BoxGoingDown {
            down: RemoteHostPowerDown::Sleep(_),
        } => td_string!(locale, connections.log_event_going_to_sleep).to_owned(),
        ClientEventKind::BoxGoingDown {
            down: RemoteHostPowerDown::Shutdown(_),
        } => td_string!(locale, connections.log_event_shutting_down).to_owned(),
        ClientEventKind::ServiceWorkerFallback { .. } => {
            td_string!(locale, connections.log_event_fallback).to_owned()
        }
        ClientEventKind::Panic { message } => td_string!(
            locale,
            connections.log_event_panic,
            message = message.as_str()
        ),
        ClientEventKind::Logged {
            severity,
            message,
            repeats,
        } => logged_event_text(locale, *severity, message.as_str(), *repeats),
    }
}

fn open_failed_text(locale: Locale, stage: SessionOpenStage, duration: String) -> String {
    match stage {
        SessionOpenStage::Bootstrap => td_string!(
            locale,
            connections.log_event_bootstrap_failed,
            duration = duration
        ),
        SessionOpenStage::Handshake => td_string!(
            locale,
            connections.log_event_handshake_failed,
            duration = duration
        ),
    }
}

fn open_interrupted_text(
    locale: Locale,
    interruption: SessionOpenInterruption,
    duration: String,
) -> String {
    match interruption {
        SessionOpenInterruption::Abandoned => td_string!(
            locale,
            connections.log_event_open_abandoned,
            duration = duration
        ),
        SessionOpenInterruption::PageHidden => td_string!(
            locale,
            connections.log_event_open_left_pending,
            duration = duration
        ),
    }
}

fn terminal_open_failed_text(locale: Locale, stage: TerminalOpenStage, duration: String) -> String {
    match stage {
        TerminalOpenStage::Session => td_string!(
            locale,
            connections.log_event_terminal_no_session,
            duration = duration
        ),
        TerminalOpenStage::Stream => td_string!(
            locale,
            connections.log_event_terminal_no_stream,
            duration = duration
        ),
        TerminalOpenStage::Hello => td_string!(
            locale,
            connections.log_event_terminal_no_answer,
            duration = duration
        ),
    }
}

fn terminal_failed_text(locale: Locale, cause: TerminalFailureCause) -> String {
    match cause {
        TerminalFailureCause::RetriesSpent => {
            td_string!(locale, connections.log_event_terminal_retries_spent).to_owned()
        }
        TerminalFailureCause::ConnectionLost => {
            td_string!(locale, connections.log_event_terminal_lost).to_owned()
        }
        TerminalFailureCause::Rejected => {
            td_string!(locale, connections.log_event_terminal_rejected).to_owned()
        }
    }
}

fn logged_event_text(
    locale: Locale,
    severity: LoggedSeverity,
    message: &str,
    repeats: u32,
) -> String {
    let text = match severity {
        LoggedSeverity::Error => td_string!(locale, connections.log_event_error, message = message),
        LoggedSeverity::Warning => {
            td_string!(locale, connections.log_event_warning, message = message)
        }
    };
    if repeats == 0 {
        text
    } else {
        td_string!(
            locale,
            connections.log_event_repeats,
            text = text,
            count = repeats
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Locale;

    #[test]
    fn connection_log_lines_say_what_happened_with_their_durations() {
        use std::time::Duration;

        use mimux_models::connections::client_event::{
            ClientEventKind, ClientEventText, GatewayMoveCause, LoggedSeverity, SessionClose,
            TerminalOpenStage,
        };

        use super::{client_event_duration, client_event_text};

        let lost = ClientEventKind::SessionClosed {
            lifetime: Duration::from_secs(125),
            close: SessionClose::Lost {
                message: ClientEventText::cut("Connection lost."),
            },
        };
        assert_eq!(
            client_event_text(Locale::en, &lost),
            "Connection lost after 2 min"
        );
        assert_eq!(
            client_event_text(Locale::pt_BR, &lost),
            "Conexão perdida após 2 min"
        );
        let opened = ClientEventKind::SessionOpened {
            bootstrap: Duration::from_millis(120),
            handshake: Duration::from_millis(80),
        };
        assert_eq!(
            client_event_text(Locale::en, &opened),
            "Connected in 200 ms"
        );
        assert_eq!(
            client_event_text(
                Locale::en,
                &ClientEventKind::GatewayMoved {
                    from: None,
                    cause: GatewayMoveCause::Unreachable,
                }
            ),
            "Left the previous computer, which stopped answering"
        );
        assert_eq!(
            client_event_text(
                Locale::pt_BR,
                &ClientEventKind::Logged {
                    severity: LoggedSeverity::Error,
                    message: ClientEventText::cut("loading sessions failed"),
                    repeats: 3,
                }
            ),
            "Erro: loading sessions failed (mais 3 vezes)"
        );
        assert_eq!(
            client_event_duration(Locale::en, Duration::from_millis(12_400)),
            "12 s"
        );
        let unanswered = ClientEventKind::TerminalOpenFailed {
            stage: TerminalOpenStage::Hello,
            after: Duration::from_millis(2_100),
        };
        assert_eq!(
            client_event_text(Locale::en, &unanswered),
            "A terminal got no answer from the computer (2 s)"
        );
        assert_eq!(
            client_event_text(Locale::pt_BR, &unanswered),
            "Um terminal não teve resposta do computador (2 s)"
        );
    }
}
