//! The Resume confirmation, which names where and how an ended thread resumes before it starts a
//! session, and the threads resumed lately, whose rows stop offering Resume while they start.

use std::time::Duration;

use mimux_models::{
    HostSession, SessionName,
    agents::{AgentKey, AgentResumeCommand, AgentResumedSession, AgentThreadKey, AgentTime},
};
use mimux_wire::agents::AgentResumeRequest;

use super::{
    AgentOutcome, AgentReplyEffect, AgentRequest, AgentRequestKind, AgentsPanel, later,
    notices::NoticeTarget, requests::Pending,
};

/// How long a resumed thread's row stops offering Resume, as long as its server refuses another
/// resume of it while the first one's agent starts.
const RESUME_PENDING_DURATION: Duration = Duration::from_mins(1);
/// Bounds the threads resumed lately that the panel remembers.
const RESUMED_MAX: usize = 16;

/// The confirmation a Resume asks for before it starts a session.
#[derive(Clone, Debug)]
pub(super) struct ResumePrompt {
    key: AgentKey,
    request: AgentResumeRequest,
    view: AgentResumePromptView,
}

/// What the Resume confirmation names: the thread, the host and directory its session starts in,
/// and the exact command it types there.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentResumePromptView {
    pub title: String,
    /// Such as `gus`, or `this machine (tower)`.
    pub host: String,
    pub directory: String,
    pub command: String,
    pub stage: AgentResumeStage,
}

/// How far the Resume confirmation got.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentResumeStage {
    /// Confirming resumes the thread; `error` says why the last attempt failed.
    Ready {
        error: Option<String>,
    },
    Resuming,
}

impl AgentsPanel {
    /// Asks to confirm resuming the thread of the row at `key`, naming where and how it resumes;
    /// returns whether the confirmation shows, which it does only for an ended thread with a
    /// directory to resume in. Its last session may still run, since the host starts another.
    pub fn ask_resume(&mut self, key: &AgentKey) -> bool {
        let Some(history) = self.threads.as_ref() else {
            return false;
        };
        let Some(listing) = history
            .unclosed
            .iter()
            .chain(&history.closed)
            .find(|listing| listing.thread.key == key.thread)
        else {
            return false;
        };
        let thread = &listing.thread;
        let (Some(directory), Some(_)) = (&thread.working_directory, thread.ended) else {
            return false;
        };
        let host = match &key.host {
            Some(host) => host.to_string(),
            None => format!("this machine ({})", thread.owner),
        };
        let title = thread
            .title
            .as_ref()
            .map_or_else(|| thread.key.conversation.to_string(), ToString::to_string);
        let view = AgentResumePromptView {
            title,
            host,
            directory: directory.to_string(),
            command: AgentResumeCommand::from_thread(thread).to_string(),
            stage: AgentResumeStage::Ready { error: None },
        };
        self.resume = Some(ResumePrompt {
            key: key.clone(),
            request: AgentResumeRequest {
                host: key.host.clone(),
                thread: key.thread.clone(),
            },
            view,
        });
        true
    }

    /// Resumes the thread the confirmation names; `None` without one or while it resumes.
    pub fn confirm_resume(&mut self) -> Option<AgentRequest> {
        let prompt = self.resume.as_mut()?;
        if prompt.view.stage == AgentResumeStage::Resuming {
            return None;
        }
        prompt.view.stage = AgentResumeStage::Resuming;
        let (key, request) = (prompt.key.clone(), prompt.request.clone());
        Some(self.request(Pending::Resume(key), AgentRequestKind::Resume(request)))
    }

    /// The Resume confirmation, while it shows.
    #[must_use]
    pub fn resume_prompt(&self) -> Option<AgentResumePromptView> {
        self.resume.as_ref().map(|prompt| prompt.view.clone())
    }

    /// Dismisses the confirmation; a resume already in flight still opens its session.
    pub fn cancel_resume(&mut self) {
        self.resume = None;
    }

    /// Lands a resume of `key`'s thread in `resumed`, which the window opens.
    pub(super) fn resume_succeeded(
        &mut self,
        key: AgentKey,
        resumed: AgentResumedSession,
        now: AgentTime,
    ) -> AgentReplyEffect {
        if self.resume.as_ref().is_some_and(|prompt| prompt.key == key) {
            self.resume = None;
        }
        self.remember_resumed(key.thread.clone(), resumed.session.clone(), now);
        let session = match key.host {
            Some(host) => HostSession::remote(host, resumed.session),
            None => HostSession::local(resumed.session),
        };
        AgentReplyEffect::OpenResumed {
            session,
            kind: resumed.kind,
        }
    }

    /// Says why a resume of `key`'s thread failed: on the confirmation while it shows that
    /// thread, otherwise on its row.
    pub(super) fn resume_failed(&mut self, key: AgentKey, outcome: AgentOutcome, now: AgentTime) {
        let message = match outcome {
            AgentOutcome::Failed(message) => message,
            _ => "the server sent no session".to_owned(),
        };
        if let Some(prompt) = self.resume.as_mut().filter(|prompt| prompt.key == key) {
            prompt.view.stage = AgentResumeStage::Ready {
                error: Some(message),
            };
        } else {
            let message = format!("Couldn't resume it: {message}");
            self.show_notice(NoticeTarget::Agent(key), message, now);
        }
    }

    fn remember_resumed(&mut self, thread: AgentThreadKey, session: SessionName, now: AgentTime) {
        self.resumed.retain(|(held, _, _)| *held != thread);
        if self.resumed.len() == RESUMED_MAX {
            self.resumed.remove(0);
        }
        self.resumed.push((thread, session, now));
    }

    /// The session `thread` resumed in, while its server would refuse another resume.
    pub(super) fn resumed_in(
        &self,
        thread: &AgentThreadKey,
        now: AgentTime,
    ) -> Option<&SessionName> {
        self.resumed
            .iter()
            .find(|(held, _, at)| held == thread && later(*at, RESUME_PENDING_DURATION) > now)
            .map(|(_, session, _)| session)
    }
}
