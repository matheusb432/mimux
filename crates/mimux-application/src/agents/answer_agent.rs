use std::time::Duration;

use mimux_models::{
    RemoteHost,
    agents::{
        AgentActivityRevision, AgentAnswer, AgentAnswerError, AgentDialogScreen, AgentInputTarget,
        AgentThreadKey,
    },
};
use thiserror::Error;

use crate::ports::{AgentInputClient, RemoteAgentAnswerError, RemoteAgentClient};

#[derive(Debug)]
pub struct AnswerAgent {
    /// A configured host running the agent, absent for this machine.
    pub host: Option<RemoteHost>,
    pub thread: AgentThreadKey,
    pub revision: AgentActivityRevision,
    pub answer: AgentAnswer,
}

/// How long Claude Code has, after the last key of an answer typed into its question dialog, to
/// report the dialog's call finished.
pub const QUESTION_DIALOG_CLOSE_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Error)]
pub enum AnswerAgentError {
    #[error("{0} is not a configured remote host")]
    UnknownHost(RemoteHost),
    #[error("the agent is not running")]
    NotFound,
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Unreachable(String),
    #[error("typing the answer failed")]
    Failed(#[source] anyhow::Error),
    #[error(
        "the answer was typed, but the agent's question dialog is still open; finish it in the \
         agent's pane"
    )]
    DialogStillOpen,
    #[error(
        "an answer was already typed into the agent's question dialog, which is still open; \
         finish it in the agent's pane"
    )]
    AlreadyTyped,
    /// Another host's Mimux typed this answer, or refused it after an earlier one, into a
    /// question dialog that is still open there.
    #[error("{0}")]
    RemoteDialogOpen(String),
    #[error(
        "the agent's terminal shows another dialog than the one answered, so nothing was typed; \
         read the agent again"
    )]
    DialogNotShown,
    /// Another host's Mimux refused this answer, since the agent's terminal there shows another
    /// dialog.
    #[error("{0}")]
    RemoteDialogNotShown(String),
}

/// This machine's agents, as far as answering them needs.
pub trait AgentAnswerLedger: Send + Sync + 'static {
    /// The input that gives `answer` to the agent, if it still shows the activity `revision`
    /// names and the answer fits it.
    fn answer_input(
        &self,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        answer: &AgentAnswer,
    ) -> Result<AgentInputTarget, AgentAnswerError>;

    /// Checks that `screen`, what the agent's terminal shows, holds the dialog of the activity
    /// `revision` names. When it shows another request the agent waits on, the agent shows that
    /// one from now.
    fn confirm_dialog_shown(
        &self,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        screen: &AgentDialogScreen,
    ) -> Result<(), AgentAnswerError>;

    /// Records an answer the agent's terminal took, unless the agent moved on meanwhile.
    fn record_answer(
        &self,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        answer: &AgentAnswer,
    );

    /// Resolves true once the agent no longer shows the activity `revision` names, or false
    /// once `wait` passed first.
    fn moved_past(
        &self,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        wait: Duration,
    ) -> impl Future<Output = bool> + Send;
}

/// Answers an agent on this machine by typing into its terminal, or on another host through
/// that host's Mimux. The caller admits one answer at a time, so two answers cannot both take
/// one revision. An answer to a dialog is typed only once the agent's terminal shows that dialog.
/// An answer typed into a question dialog succeeds once Claude Code reports the dialog's call
/// finished, within [`QUESTION_DIALOG_CLOSE_WAIT`] of the last key.
#[cqrsy::command]
pub async fn execute(
    command: AnswerAgent,
    configured_hosts: &[RemoteHost],
    ledger: &impl AgentAnswerLedger,
    input: &impl AgentInputClient,
    remote: &impl RemoteAgentClient,
) -> Result<(), AnswerAgentError> {
    let AnswerAgent {
        host,
        thread,
        revision,
        answer,
    } = command;
    if let Some(host) = host {
        if !configured_hosts.contains(&host) {
            return Err(AnswerAgentError::UnknownHost(host));
        }
        return remote
            .answer_agent(&host, &thread, revision, &answer)
            .await
            .map_err(|error| match error {
                RemoteAgentAnswerError::NotFound(_) => AnswerAgentError::NotFound,
                RemoteAgentAnswerError::Conflict(reason) => AnswerAgentError::Refused(reason),
                RemoteAgentAnswerError::DialogOpen(reason) => {
                    AnswerAgentError::RemoteDialogOpen(reason)
                }
                RemoteAgentAnswerError::DialogNotShown(reason) => {
                    AnswerAgentError::RemoteDialogNotShown(reason)
                }
                RemoteAgentAnswerError::Unreachable(reason) => {
                    AnswerAgentError::Unreachable(reason)
                }
                RemoteAgentAnswerError::Failed(error) => AnswerAgentError::Failed(error),
            });
    }
    let target = ledger
        .answer_input(&thread, revision, &answer)
        .map_err(refusal)?;
    if answer.answers_dialog() {
        let screen = input
            .read_agent_screen(target.pane)
            .await
            .map_err(AnswerAgentError::Failed)?;
        ledger
            .confirm_dialog_shown(&thread, revision, &screen)
            .map_err(refusal)?;
    }
    input
        .send_agent_input(target.pane, target.input)
        .await
        .map_err(AnswerAgentError::Failed)?;
    ledger.record_answer(&thread, revision, &answer);
    if answer.types_into_question_dialog()
        && !ledger
            .moved_past(&thread, revision, QUESTION_DIALOG_CLOSE_WAIT)
            .await
    {
        return Err(AnswerAgentError::DialogStillOpen);
    }
    Ok(())
}

fn refusal(error: AgentAnswerError) -> AnswerAgentError {
    match error {
        AgentAnswerError::UnknownAgent => AnswerAgentError::NotFound,
        AgentAnswerError::Stale | AgentAnswerError::Mismatched => {
            AnswerAgentError::Refused(error.to_string())
        }
        AgentAnswerError::Typed => AnswerAgentError::AlreadyTyped,
        AgentAnswerError::NotShown => AnswerAgentError::DialogNotShown,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use mimux_models::{
        agents::{AgentConversationId, AgentDialogScreen, AgentHarness, AgentInput},
        terminal_activity::TerminalPaneId,
    };

    use super::*;
    use crate::agents::answer_agent;

    #[derive(Default)]
    struct Fakes {
        typed: Mutex<Vec<AgentInput>>,
        recorded: Mutex<Vec<AgentActivityRevision>>,
        relayed: Mutex<Vec<RemoteHost>>,
        screens_read: Mutex<usize>,
        refusal: Option<AgentAnswerError>,
        other_dialog_shown: bool,
        dialog_closes: bool,
    }

    impl AgentAnswerLedger for Fakes {
        fn answer_input(
            &self,
            _thread: &AgentThreadKey,
            _revision: AgentActivityRevision,
            _answer: &AgentAnswer,
        ) -> Result<AgentInputTarget, AgentAnswerError> {
            match self.refusal {
                Some(error) => Err(error),
                None => Ok(AgentInputTarget {
                    pane: TerminalPaneId::new(3),
                    input: AgentInput::Digit(1),
                }),
            }
        }

        fn confirm_dialog_shown(
            &self,
            _thread: &AgentThreadKey,
            _revision: AgentActivityRevision,
            _screen: &AgentDialogScreen,
        ) -> Result<(), AgentAnswerError> {
            if self.other_dialog_shown {
                return Err(AgentAnswerError::NotShown);
            }
            Ok(())
        }

        fn record_answer(
            &self,
            _thread: &AgentThreadKey,
            revision: AgentActivityRevision,
            _answer: &AgentAnswer,
        ) {
            self.recorded.lock().unwrap().push(revision);
        }

        fn moved_past(
            &self,
            _thread: &AgentThreadKey,
            _revision: AgentActivityRevision,
            wait: Duration,
        ) -> impl Future<Output = bool> + Send {
            assert_eq!(wait, QUESTION_DIALOG_CLOSE_WAIT);
            std::future::ready(self.dialog_closes)
        }
    }

    impl AgentInputClient for Fakes {
        fn send_agent_input(
            &self,
            _pane: TerminalPaneId,
            input: AgentInput,
        ) -> impl Future<Output = anyhow::Result<()>> + Send {
            self.typed.lock().unwrap().push(input);
            std::future::ready(Ok(()))
        }

        fn read_agent_screen(
            &self,
            _pane: TerminalPaneId,
        ) -> impl Future<Output = anyhow::Result<AgentDialogScreen>> + Send {
            *self.screens_read.lock().unwrap() += 1;
            std::future::ready(Ok(AgentDialogScreen::from_pane_text("")))
        }

        fn send_resume_command(
            &self,
            _session: &mimux_models::SessionName,
            _command: &mimux_models::agents::AgentResumeCommand,
        ) -> impl Future<Output = anyhow::Result<()>> + Send {
            std::future::ready(Ok(()))
        }
    }

    impl RemoteAgentClient for Fakes {
        fn answer_agent(
            &self,
            host: &RemoteHost,
            _thread: &AgentThreadKey,
            _revision: AgentActivityRevision,
            _answer: &AgentAnswer,
        ) -> impl Future<Output = Result<(), RemoteAgentAnswerError>> + Send {
            self.relayed.lock().unwrap().push(host.clone());
            std::future::ready(Ok(()))
        }
    }

    fn command(host: Option<&str>) -> AnswerAgent {
        AnswerAgent {
            host: host.map(|host| RemoteHost::try_new(host.to_owned()).unwrap()),
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new("conversation".to_owned()).unwrap(),
            },
            revision: AgentActivityRevision::new(4),
            answer: AgentAnswer::AllowOnce,
        }
    }

    async fn answer(fakes: &Fakes, host: Option<&str>) -> Result<(), AnswerAgentError> {
        let configured = [RemoteHost::try_new("gus".to_owned()).unwrap()];
        answer_agent::execute(command(host), &configured, fakes, fakes, fakes).await
    }

    #[tokio::test]
    async fn local_answers_type_their_input_and_record_the_revision() {
        let fakes = Fakes::default();
        answer(&fakes, None).await.unwrap();
        assert_eq!(*fakes.typed.lock().unwrap(), [AgentInput::Digit(1)]);
        assert_eq!(
            *fakes.recorded.lock().unwrap(),
            [AgentActivityRevision::new(4)]
        );
    }

    #[tokio::test]
    async fn question_dialog_answers_succeed_only_once_their_dialog_closes() {
        let configured: [RemoteHost; 0] = [];
        for typed in [
            AgentAnswer::Option(0),
            AgentAnswer::Questions("0".parse().unwrap()),
        ] {
            let dialog_answer = || AnswerAgent {
                answer: typed.clone(),
                ..command(None)
            };
            let open = Fakes::default();
            assert!(
                matches!(
                    answer_agent::execute(dialog_answer(), &configured, &open, &open, &open).await,
                    Err(AnswerAgentError::DialogStillOpen)
                ),
                "{typed:?}"
            );
            assert_eq!(open.typed.lock().unwrap().len(), 1);
            assert_eq!(open.recorded.lock().unwrap().len(), 1);

            let closes = Fakes {
                dialog_closes: true,
                ..Fakes::default()
            };
            answer_agent::execute(dialog_answer(), &configured, &closes, &closes, &closes)
                .await
                .unwrap();
            answer(&open, None).await.unwrap();
        }
    }

    #[tokio::test]
    async fn refused_answers_type_nothing() {
        let fakes = Fakes {
            refusal: Some(AgentAnswerError::Stale),
            ..Fakes::default()
        };
        assert!(matches!(
            answer(&fakes, None).await,
            Err(AnswerAgentError::Refused(_))
        ));
        assert_eq!(*fakes.typed.lock().unwrap(), []);
        assert_eq!(*fakes.recorded.lock().unwrap(), []);
    }

    #[tokio::test]
    async fn an_answer_to_a_dialog_the_terminal_does_not_show_types_nothing() {
        let fakes = Fakes {
            other_dialog_shown: true,
            ..Fakes::default()
        };
        assert!(matches!(
            answer(&fakes, None).await,
            Err(AnswerAgentError::DialogNotShown)
        ));
        assert_eq!(*fakes.screens_read.lock().unwrap(), 1);
        assert_eq!(*fakes.typed.lock().unwrap(), []);
        assert_eq!(*fakes.recorded.lock().unwrap(), []);

        let configured: [RemoteHost; 0] = [];
        let retry = AnswerAgent {
            answer: AgentAnswer::Retry,
            ..command(None)
        };
        answer_agent::execute(retry, &configured, &fakes, &fakes, &fakes)
            .await
            .unwrap();
        assert_eq!(*fakes.screens_read.lock().unwrap(), 1);
    }

    #[tokio::test]
    async fn other_hosts_answer_through_their_mimux_when_configured() {
        let fakes = Fakes::default();
        answer(&fakes, Some("gus")).await.unwrap();
        assert_eq!(fakes.relayed.lock().unwrap().len(), 1);
        assert!(matches!(
            answer(&fakes, Some("elsewhere")).await,
            Err(AnswerAgentError::UnknownHost(_))
        ));
        assert_eq!(*fakes.typed.lock().unwrap(), []);
    }
}
