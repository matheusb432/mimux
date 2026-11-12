//! Taking an agent thread up again after its session is gone: the command that resumes its
//! conversation, and the session it resumes in.

use std::fmt;

use super::{AgentHarness, AgentThread, AgentWorkingDirectory};
use crate::{SessionName, terminal::shell_word};

/// The shell command that resumes a thread's conversation in its directory: `claude --resume`,
/// under the thread's Claude home when it has one, or `codex resume`, each with its conversation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentResumeCommand(String);

impl AgentResumeCommand {
    #[must_use]
    pub fn from_thread(thread: &AgentThread) -> Self {
        let conversation = thread.key.conversation.as_ref();
        let command = thread.key.harness.command();
        Self(match thread.key.harness {
            AgentHarness::ClaudeCode => {
                let home = thread
                    .claude_home
                    .as_ref()
                    .map_or_else(String::new, |home| {
                        format!("CLAUDE_CONFIG_DIR={} ", shell_word(home.as_ref()))
                    });
                format!("{home}{command} --resume {conversation}")
            }
            AgentHarness::Codex => format!("{command} resume {conversation}"),
        })
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The command for a shell that runs anywhere: a `cd` into `directory`, then the command.
    #[must_use]
    pub fn in_directory(&self, directory: &AgentWorkingDirectory) -> String {
        format!("cd {} && {}", shell_word(directory.as_ref()), self.0)
    }
}

impl fmt::Display for AgentResumeCommand {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Where clients open a resumed thread's session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentResumedSessionKind {
    /// A project's session, which opens as its tab.
    Project,
    /// A session outside every project, which opens as a scratch session.
    Scratch,
}

/// The session a thread resumed in, on its owner's machine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentResumedSession {
    pub session: SessionName,
    pub kind: AgentResumedSessionKind,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{
        AgentThreadEnd, AgentThreadEndReason, AgentThreadReview, AgentThreadReviewDecision,
        AgentThreadReviewState, AgentTime, ClaudeHome,
        thread::tests::{host, thread, version},
    };

    #[test]
    fn resume_commands_name_the_conversation_its_harness_and_its_claude_home() {
        let mut claude = thread("tower", version(1, 2), 10);
        claude.working_directory =
            AgentWorkingDirectory::try_new("/work/my orchard".to_owned()).ok();
        let directory = claude.working_directory.clone().unwrap();
        assert_eq!(
            AgentResumeCommand::from_thread(&claude).as_str(),
            "claude --resume main"
        );
        assert_eq!(
            AgentResumeCommand::from_thread(&claude).in_directory(&directory),
            "cd '/work/my orchard' && claude --resume main"
        );
        claude.claude_home = ClaudeHome::try_new("/home/ana/.claude-work".to_owned()).ok();
        assert_eq!(
            AgentResumeCommand::from_thread(&claude).as_str(),
            "CLAUDE_CONFIG_DIR=/home/ana/.claude-work claude --resume main"
        );
        claude.claude_home = ClaudeHome::try_new("/home/ana/it's".to_owned()).ok();
        assert_eq!(
            AgentResumeCommand::from_thread(&claude).as_str(),
            r"CLAUDE_CONFIG_DIR='/home/ana/it'\''s' claude --resume main"
        );
        let mut codex = claude;
        codex.key.harness = AgentHarness::Codex;
        assert_eq!(
            AgentResumeCommand::from_thread(&codex).as_str(),
            "codex resume main"
        );
    }

    #[test]
    fn a_resumed_thread_revives_under_its_key_past_the_review_that_closed_it() {
        use crate::{
            agents::{
                AgentEvent, AgentRegistry, AgentReport, AgentSessionStartSource, AgentTaskIds,
                AgentThreadAdoption,
            },
            terminal_activity::TerminalPaneId,
        };

        let at = AgentTime::from_unix_micros;
        let tower = host("tower");
        let mut ended = thread("tower", version(3, 7), 10);
        ended.ended = Some(AgentThreadEnd {
            at: at(20),
            reason: AgentThreadEndReason::PaneClosed,
        });
        let closed = AgentThreadReview::write(
            None,
            tower.clone(),
            AgentThreadReviewDecision::Closed(ended.version),
            at(30),
        );
        assert!(matches!(
            ended.review_state(Some(&closed), at(31)),
            AgentThreadReviewState::Closed { .. }
        ));

        let resume = AgentReport {
            thread: ended.key.clone(),
            pane: TerminalPaneId::new(9),
            observed_at: at(40),
            tasks: AgentTaskIds::default(),
            claude_home: None,
            working_directory: None,
            event: AgentEvent::SessionStarted(AgentSessionStartSource::Other),
        };
        let adoption = AgentThreadAdoption::decide(Some(ended.clone()), &tower, &resume, at(40));
        let mut registry = AgentRegistry::default();
        assert!(registry.apply_adopting(resume, adoption, at(40)).changed());
        let revived = registry.take_dirty(&tower);
        assert_eq!(revived.len(), 1);
        let revived = &revived[0];
        assert_eq!(revived.key, ended.key);
        assert_eq!(revived.ended, None);
        assert!(revived.version > ended.version);
        assert_eq!(
            revived.review_state(Some(&closed), at(41)),
            AgentThreadReviewState::AwaitingReview
        );
    }
}
