//! Settings pickers' requests, which reach the desktop task from the window's session-bus
//! endpoint within bounds: a request longer than [`REQUEST_BYTES_MAX`] is refused before
//! decoding, one that names an invalid profile, session, or owner is refused as malformed, and
//! one arriving while [`REQUEST_CAPACITY`] others wait is refused as busy.

use mimux_application::ghostty::execute_desktop_action::ExecuteDesktopAction;
use mimux_models::{
    HostSession, ProfileId, RemoteHost, SessionName,
    ghostty::{Appearance, PreviewOwner},
};
use mimux_wire::ghostty::{Action, State, desktop_bus::REQUEST_BYTES_MAX};
use tokio::sync::{mpsc, oneshot};

/// Requests waiting for the desktop.
const REQUEST_CAPACITY: usize = 32;

/// A decoded request and where its answer goes: the desktop's state, or the failure's message.
pub struct DesktopRequest {
    pub(super) action: PickerAction,
    pub(super) reply: oneshot::Sender<Result<State, String>>,
}

/// What a settings picker asks of the desktop.
pub(super) enum PickerAction {
    /// Only the desktop's state.
    State,
    Desktop(ExecuteDesktopAction),
    Preview {
        appearance: Appearance,
        owner: PreviewOwner,
    },
    Save(PreviewOwner),
    Revert(PreviewOwner),
}

impl TryFrom<Action> for PickerAction {
    type Error = anyhow::Error;

    fn try_from(action: Action) -> anyhow::Result<Self> {
        let session = |host: Option<String>, session: String| -> anyhow::Result<HostSession> {
            let session = SessionName::try_new(session)?;
            Ok(match host {
                Some(host) => HostSession::remote(RemoteHost::try_new(host)?, session),
                None => HostSession::local(session),
            })
        };
        Ok(match action {
            Action::State => Self::State,
            Action::Refresh => Self::Desktop(ExecuteDesktopAction::Refresh),
            Action::Profile { profile } => {
                Self::Desktop(ExecuteDesktopAction::Profile(ProfileId::try_new(profile)?))
            }
            Action::Open {
                session: name,
                host,
            } => Self::Desktop(ExecuteDesktopAction::Open(session(host, name)?)),
            Action::Close {
                session: name,
                host,
            } => Self::Desktop(ExecuteDesktopAction::Close(session(host, name)?)),
            Action::Kill {
                session: name,
                host,
            } => Self::Desktop(ExecuteDesktopAction::Kill(session(host, name)?)),
            Action::Preview { appearance, owner } => Self::Preview {
                appearance,
                owner: PreviewOwner::try_new(owner)?,
            },
            Action::Save { owner } => Self::Save(PreviewOwner::try_new(owner)?),
            Action::Revert { owner } => Self::Revert(PreviewOwner::try_new(owner)?),
        })
    }
}

/// The endpoint's end, which queues requests for the desktop.
pub struct DesktopRequestSender(mpsc::Sender<DesktopRequest>);

/// The desktop's end: the queued requests, and what tells pickers that its state changed.
pub struct DesktopRequests {
    receiver: mpsc::Receiver<DesktopRequest>,
    state_changed: Box<dyn Fn() + Send + Sync>,
}

/// A queued request's answer, once the desktop gives it.
pub struct PendingAnswer(oneshot::Receiver<Result<State, String>>);

/// Why a request got no state; the picker shows the message.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum DesktopRequestFailure {
    #[error("request too large")]
    TooLarge,
    /// The request is not a JSON action.
    #[error("{0}")]
    Malformed(String),
    #[error("desktop is busy")]
    Busy,
    #[error("desktop request timed out")]
    TimedOut,
    #[error("desktop stopped")]
    Stopped,
    /// The desktop could not do what the request asked; the message is also its status.
    #[error("{0}")]
    Failed(String),
}

/// A request queue whose desktop end calls `state_changed` whenever the desktop's state changes.
pub fn channel(
    state_changed: impl Fn() + Send + Sync + 'static,
) -> (DesktopRequestSender, DesktopRequests) {
    let (sender, receiver) = mpsc::channel(REQUEST_CAPACITY);
    (
        DesktopRequestSender(sender),
        DesktopRequests {
            receiver,
            state_changed: Box::new(state_changed),
        },
    )
}

impl DesktopRequestSender {
    /// Decodes `input`, a JSON action, and queues it for the desktop without waiting.
    pub fn submit(&self, input: &str) -> Result<PendingAnswer, DesktopRequestFailure> {
        if input.len() > REQUEST_BYTES_MAX {
            return Err(DesktopRequestFailure::TooLarge);
        }
        let action = serde_json::from_str::<Action>(input)
            .map_err(anyhow::Error::from)
            .and_then(PickerAction::try_from)
            .map_err(|error| DesktopRequestFailure::Malformed(format!("{error:#}")))?;
        let (reply, answer) = oneshot::channel();
        self.0
            .try_send(DesktopRequest { action, reply })
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => DesktopRequestFailure::Busy,
                mpsc::error::TrySendError::Closed(_) => DesktopRequestFailure::Stopped,
            })?;
        Ok(PendingAnswer(answer))
    }
}

impl PendingAnswer {
    /// The desktop's state as the JSON `Execute` returns. The caller bounds the wait.
    pub async fn json(self) -> Result<String, DesktopRequestFailure> {
        let state = self
            .0
            .await
            .map_err(|_| DesktopRequestFailure::Stopped)?
            .map_err(DesktopRequestFailure::Failed)?;
        serde_json::to_string(&state)
            .map_err(|error| DesktopRequestFailure::Failed(error.to_string()))
    }
}

impl DesktopRequests {
    pub(super) async fn next(&mut self) -> Option<DesktopRequest> {
        self.receiver.recv().await
    }

    pub(super) fn notify_state_changed(&self) {
        (self.state_changed)();
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        TerminalTabTitleMode,
        ghostty::{Appearance, InheritedAppearance},
    };
    use mimux_wire::ghostty::Catalog;

    use super::*;

    fn state(message: &str) -> State {
        State {
            schema_version: 1,
            profile: 3,
            catalog: Catalog {
                profiles: Vec::new(),
                sessions: Vec::new(),
            },
            tabs: Vec::new(),
            stopped: Vec::new(),
            connected: true,
            message: message.to_owned(),
            appearance: Appearance::default(),
            inherited: InheritedAppearance {
                font: None,
                font_size_points: 12,
                theme: None,
                padding_pixels: 2,
                opacity_percent: 100,
                shader_names: Vec::new(),
                animate: true,
                shader_fps: mimux_models::ghostty::config::ShaderFrameRate::default(),
            },
            previewing: false,
            preview_owner: None,
            tab_title_mode: TerminalTabTitleMode::default(),
            remote_tabs: Vec::new(),
            remote_stopped: Vec::new(),
            offline_hosts: Vec::new(),
        }
    }

    #[tokio::test]
    async fn requests_are_refused_when_too_large_malformed_or_beyond_the_queue() {
        let (sender, mut requests) = channel(|| {});
        let padded = format!(
            "{{\"action\":\"state\"}}{}",
            " ".repeat(REQUEST_BYTES_MAX - 18)
        );
        assert_eq!(padded.len(), REQUEST_BYTES_MAX);
        assert!(sender.submit(&padded).is_ok());
        assert_eq!(
            sender.submit(&format!("{padded} ")).err(),
            Some(DesktopRequestFailure::TooLarge)
        );
        for malformed in [
            "{\"action\":\"explode\"}",
            "{\"action\":\"open\",\"session\":\"\"}",
            "{\"action\":\"revert\",\"owner\":0}",
        ] {
            assert!(
                matches!(
                    sender.submit(malformed).err(),
                    Some(DesktopRequestFailure::Malformed(_))
                ),
                "{malformed}"
            );
        }
        for _ in 1..REQUEST_CAPACITY {
            assert!(sender.submit("{\"action\":\"refresh\"}").is_ok());
        }
        assert_eq!(
            sender.submit("{\"action\":\"refresh\"}").err(),
            Some(DesktopRequestFailure::Busy)
        );

        let request = requests.next().await.unwrap();
        assert!(matches!(request.action, PickerAction::State));
        assert!(sender.submit("{\"action\":\"refresh\"}").is_ok());
        drop(requests);
        assert_eq!(
            sender.submit("{\"action\":\"refresh\"}").err(),
            Some(DesktopRequestFailure::Stopped)
        );
    }

    #[tokio::test]
    async fn an_answer_is_the_state_as_json_or_the_desktops_failure() {
        let (sender, mut requests) = channel(|| {});
        let answers = [
            sender.submit("{\"action\":\"state\"}").unwrap(),
            sender.submit("{\"action\":\"save\",\"owner\":7}").unwrap(),
            sender.submit("{\"action\":\"refresh\"}").unwrap(),
        ];
        let replies = [Ok(state("Synced")), Err("no preview".to_owned())];
        for reply in replies {
            requests.next().await.unwrap().reply.send(reply).unwrap();
        }
        // The desktop drops the last request unanswered.
        drop(requests.next().await.unwrap());

        let [synced, failed, dropped] = answers;
        let synced: State = serde_json::from_str(&synced.json().await.unwrap()).unwrap();
        assert_eq!(synced.message, "Synced");
        assert_eq!(
            failed.json().await,
            Err(DesktopRequestFailure::Failed("no preview".to_owned()))
        );
        assert_eq!(dropped.json().await, Err(DesktopRequestFailure::Stopped));
    }
}
