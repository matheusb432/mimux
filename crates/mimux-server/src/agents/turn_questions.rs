//! Detects the questions in the final message of each turn this machine's agents finish, when
//! `[agents.turn_questions]` turns it on, and shows them on the agent until it moves on.

use std::{
    path::Path,
    sync::{Mutex, PoisonError},
};

use futures_util::{StreamExt as _, stream::FuturesUnordered};
use mimux_infra::agent_turn_questions::{ClaudeTurnQuestionDetector, config};
use mimux_models::agents::{AgentActivityRevision, AgentThreadKey, AgentTurnMessage};
use tokio::sync::mpsc;

use super::AgentMonitor;

/// Turns waiting for detection; a burst beyond it skips the newest turns' detection.
const TURNS_QUEUED_MAX: usize = 16;
/// Detections running at once, each a `claude` process.
const DETECTIONS_CONCURRENT_MAX: usize = 3;

/// A finished turn whose final message waits for detection.
struct TurnQuestionsRequest {
    thread: AgentThreadKey,
    revision: AgentActivityRevision,
    message: AgentTurnMessage,
}

/// The detector and the turns queued for it.
pub(super) struct TurnQuestionDetection {
    detector: ClaudeTurnQuestionDetector,
    requests: mpsc::Sender<TurnQuestionsRequest>,
    /// Taken by the one loop that detects.
    queued: Mutex<Option<mpsc::Receiver<TurnQuestionsRequest>>>,
}

impl TurnQuestionDetection {
    pub(super) fn new(detector: ClaudeTurnQuestionDetector) -> Self {
        let (requests, queued) = mpsc::channel(TURNS_QUEUED_MAX);
        Self {
            detector,
            requests,
            queued: Mutex::new(Some(queued)),
        }
    }

    pub(super) fn request(
        &self,
        thread: AgentThreadKey,
        revision: AgentActivityRevision,
        message: AgentTurnMessage,
    ) {
        let request = TurnQuestionsRequest {
            thread,
            revision,
            message,
        };
        if self.requests.try_send(request).is_err() {
            tracing::warn!(
                queued_max = TURNS_QUEUED_MAX,
                "skipping a turn's question detection while too many turns wait for it"
            );
        }
    }
}

/// The detector `[agents.turn_questions]` in the user's configuration turns on: none without it,
/// for a hermetic server without an explicit `MIMUX_CONFIG`, or without an installed `claude`.
pub(crate) fn configured_turn_question_detector(
    hermetic: bool,
    home_directory: &Path,
) -> Option<ClaudeTurnQuestionDetector> {
    let override_path = std::env::var_os("MIMUX_CONFIG").filter(|path| !path.is_empty());
    if hermetic && override_path.is_none() {
        return None;
    }
    let configured = mimux_infra::remote_hosts::config_path(override_path)
        .map_err(anyhow::Error::new)
        .and_then(|path| config::read(Path::new(&path)).map_err(anyhow::Error::new));
    let configured = match configured {
        Ok(configured) => configured?,
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "detecting no questions in agents' turns"
            );
            return None;
        }
    };
    let detector = ClaudeTurnQuestionDetector::find(
        configured.model,
        std::env::var_os("PATH").as_deref(),
        Some(home_directory),
    );
    if detector.is_none() {
        tracing::error!("detecting no questions in agents' turns: `claude` is not installed");
    }
    detector
}

impl AgentMonitor {
    /// Detects the questions of queued turns, a few at a time, while detection is on.
    pub(super) async fn detect_turn_questions(&self) {
        let queued = self.0.turn_questions.as_ref().and_then(|detection| {
            detection
                .queued
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
        });
        let (Some(detection), Some(mut queued)) = (&self.0.turn_questions, queued) else {
            return std::future::pending().await;
        };
        let mut running = FuturesUnordered::new();
        loop {
            tokio::select! {
                request = queued.recv(), if running.len() < DETECTIONS_CONCURRENT_MAX => {
                    let Some(request) = request else {
                        return std::future::pending().await;
                    };
                    running.push(self.detect_turn(&detection.detector, request));
                }
                Some(()) = running.next(), if !running.is_empty() => {}
            }
        }
    }

    async fn detect_turn(
        &self,
        detector: &ClaudeTurnQuestionDetector,
        request: TurnQuestionsRequest,
    ) {
        if self.lock().registry.answered_turn(&request.thread) != Some(request.revision) {
            return;
        }
        let questions = match detector.detect(&request.message).await {
            Ok(Some(questions)) => questions,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(
                    error = format!("{:#}", anyhow::Error::new(error)),
                    conversation = %request.thread.conversation,
                    "could not detect the questions of an agent's turn"
                );
                return;
            }
        };
        let mut state = self.lock();
        if state
            .registry
            .set_turn_questions(&request.thread, request.revision, questions)
        {
            self.publish(&state);
        }
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::time::Duration;

    use mimux_infra::agent_processes::AgentHomes;
    use mimux_models::{
        SessionName,
        agents::{
            AgentConversationId, AgentEvent, AgentHarness, AgentPaneObservation, AgentReport,
            AgentTaskIds, AgentThreadAdoption, AgentTime, AgentTurnQuestion,
        },
        ask::AskModel,
        terminal_activity::{TerminalForeground, TerminalPaneId},
    };

    use super::*;
    use crate::remote_hosts::RemoteHosts;

    /// A `claude` that asks one confirmation whatever it reads, and counts its runs.
    fn fake_claude(directory: &tempfile::TempDir) -> ClaudeTurnQuestionDetector {
        use std::os::unix::fs::PermissionsExt as _;

        let program = directory.path().join("claude");
        let runs = directory.path().join("runs");
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\ncat > /dev/null\necho run >> '{}'\nprintf '%s' \
                 '{{\"is_error\":false,\"structured_output\":{{\"questions\":[{{\"kind\":\
                 \"confirmation\",\"text\":\"Should I start on step 1?\",\"options\":[]}}]}}}}'\n",
                runs.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        ClaudeTurnQuestionDetector::new(
            program,
            AskModel::try_new("claude-haiku-5-5".to_owned()).unwrap(),
        )
    }

    /// The text of the first question the first agent carries.
    fn asks(agents: &mimux_models::agents::AgentStatuses) -> Option<String> {
        let questions = agents.as_slice().first()?.turn_questions.as_ref()?;
        Some(questions.as_slice().first()?.text().to_string())
    }

    #[tokio::test]
    async fn a_finished_turns_questions_reach_its_agent_until_it_moves_on() {
        let directory = tempfile::tempdir().unwrap();
        let monitor = AgentMonitor::new(
            None,
            RemoteHosts::new(Vec::new(), mimux_infra::ssh::SshRemoteHosts::default()),
            crate::tasks_module::ModuleTaskTracker::default(),
            None,
            None,
            AgentHomes::default(),
            Some(fake_claude(&directory)),
        );
        let thread = AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new("asking".to_owned()).unwrap(),
        };
        let report = |at, event| AgentReport {
            thread: thread.clone(),
            pane: TerminalPaneId::new(1),
            observed_at: AgentTime::from_unix_micros(at),
            tasks: AgentTaskIds::default(),
            claude_home: None,
            working_directory: None,
            event,
        };
        monitor.apply_report(
            report(1, AgentEvent::PromptSubmitted),
            AgentThreadAdoption::Fresh,
        );
        monitor.lock().registry.observe_panes(
            &[AgentPaneObservation {
                pane: TerminalPaneId::new(1),
                session: SessionName::try_new("mux".to_owned()).unwrap(),
                foreground: TerminalForeground::from_process_name("claude"),
            }],
            AgentTime::from_unix_micros(2),
        );
        // A stop without a message, as an older harness reports it, asks nothing of the detector.
        monitor.apply_report(
            report(
                3,
                AgentEvent::TurnStopped {
                    background_subagents: None,
                    message: None,
                },
            ),
            AgentThreadAdoption::Fresh,
        );
        monitor.apply_report(
            report(4, AgentEvent::PromptSubmitted),
            AgentThreadAdoption::Fresh,
        );
        monitor.apply_report(
            report(
                5,
                AgentEvent::TurnStopped {
                    background_subagents: None,
                    message: AgentTurnMessage::from_text("Done.\n\nShould I start on step 1?"),
                },
            ),
            AgentThreadAdoption::Fresh,
        );

        let local = monitor.subscribe_local();
        let detected = tokio::select! {
            () = monitor.detect_turn_questions() => unreachable!("the loop runs until dropped"),
            detected = tokio::time::timeout(
                Duration::from_secs(20),
                super::super::holds_after_changes(local.clone(), || asks(&local.borrow()).is_some()),
            ) => detected,
        };
        assert_eq!(detected, Ok(true));
        assert_eq!(
            monitor.subscribe_local().borrow().as_slice()[0]
                .turn_questions
                .as_ref()
                .unwrap()
                .as_slice(),
            [AgentTurnQuestion::Confirmation(
                mimux_models::agents::AgentText::from_text("Should I start on step 1?").unwrap()
            )]
        );
        assert_eq!(
            std::fs::read_to_string(directory.path().join("runs")).unwrap(),
            "run\n"
        );

        monitor.apply_report(
            report(6, AgentEvent::PromptSubmitted),
            AgentThreadAdoption::Fresh,
        );
        assert_eq!(asks(&monitor.subscribe_local().borrow()), None);
    }
}
