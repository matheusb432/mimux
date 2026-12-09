//! The card on the owner's phone: the switch clients turn, and the worker that publishes the card
//! while it is on. The card is off whenever the server starts.

use std::{
    path::Path,
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use mimux_application::ports::PhoneCardPublisher;
use mimux_infra::pushward::{PushWard, PushWardKeyFile};
use mimux_models::{agents::AgentTime, phone_card::PhoneCardState};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

use crate::{agents::AgentMonitor, config_file::ServerConfigPath};

mod worker;

pub(crate) use worker::{FollowedAgents, PhoneCardAgents};
use worker::{PhoneCardCommand, PhoneCardWorker};

const COMMANDS_PENDING_MAX: usize = 8;
/// How long reading the state waits for the worker to look for the key file.
const READ_DURATION_MAX: Duration = Duration::from_secs(2);

/// The publisher whose key file `config_path` names, where `~/` stands for `home`: none in
/// hermetic mode, which contacts nothing.
pub(crate) fn compose_publisher(
    hermetic: bool,
    config_path: &ServerConfigPath,
    home: &Path,
) -> Option<PushWard> {
    if hermetic {
        return None;
    }
    PushWardKeyFile::from_config(config_path.as_path(), home)
        .map_err(anyhow::Error::new)
        .inspect(|key_file| {
            tracing::info!(
                key_file = %key_file.as_path().display(),
                "the phone card reads its key from this file"
            );
        })
        .and_then(PushWard::new)
        .inspect_err(|error| {
            tracing::error!(
                error = format!("{error:#}"),
                "the phone card cannot be published"
            );
        })
        .ok()
}

pub(crate) static PHONE_CARD_UNCONFIGURED_MESSAGE: LazyLock<String> = LazyLock::new(|| {
    format!(
        "this machine holds no key for the phone card; save a PushWard API key in the file \
         `[phone_card] key_file` names in config.toml, by default `{}` beside it",
        PushWardKeyFile::NAME_DEFAULT
    )
});

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub(crate) enum PhoneCardSwitchError {
    #[error("{}", PHONE_CARD_UNCONFIGURED_MESSAGE.as_str())]
    Unconfigured,
    #[error("too many phone card requests are pending")]
    Busy,
    #[error("mimux-server is stopping")]
    Stopping,
}

struct PhoneCardMonitorInner {
    state: watch::Sender<PhoneCardState>,
    /// The worker's inbox, absent on a server that runs none.
    commands: Mutex<Option<mpsc::Sender<PhoneCardCommand>>>,
    publisher: Option<PushWard>,
}

/// Switches the card and publishes its state; [`PhoneCardMonitor::run`] shows it.
#[derive(Clone)]
pub(crate) struct PhoneCardMonitor(Arc<PhoneCardMonitorInner>);

impl PhoneCardMonitor {
    pub(crate) fn new(publisher: Option<PushWard>) -> Self {
        Self(Arc::new(PhoneCardMonitorInner {
            state: watch::Sender::new(PhoneCardState::Unconfigured),
            commands: Mutex::new(None),
            publisher,
        }))
    }

    pub(crate) fn publisher(&self) -> Option<PushWard> {
        self.0.publisher.clone()
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<PhoneCardState> {
        self.0.state.subscribe()
    }

    /// Looks for the key file again without waiting, so a watcher sees a key added meanwhile.
    pub(crate) fn request_refresh(&self) {
        if let Some(commands) = &*self.commands() {
            let _ = commands.try_send(PhoneCardCommand::Refresh);
        }
    }

    /// The state, after looking for the key file again unless the worker is busy with the card.
    pub(crate) async fn state(&self) -> PhoneCardState {
        let (reply, read) = oneshot::channel();
        if self.send(PhoneCardCommand::Read(reply)).is_ok()
            && let Ok(Ok(state)) = tokio::time::timeout(READ_DURATION_MAX, read).await
        {
            return state;
        }
        *self.0.state.borrow()
    }

    /// Shows the card, unless it shows, and returns the state that left.
    pub(crate) async fn turn_on(&self) -> Result<PhoneCardState, PhoneCardSwitchError> {
        let (reply, state) = oneshot::channel();
        self.send(PhoneCardCommand::TurnOn(reply))?;
        match state.await {
            Ok(PhoneCardState::Unconfigured) => Err(PhoneCardSwitchError::Unconfigured),
            Ok(state) => Ok(state),
            Err(_) => Err(PhoneCardSwitchError::Stopping),
        }
    }

    /// Takes the card off the phone, if it shows, and returns the state that left.
    pub(crate) async fn turn_off(&self) -> Result<PhoneCardState, PhoneCardSwitchError> {
        let (reply, state) = oneshot::channel();
        match self.send(PhoneCardCommand::TurnOff(reply)) {
            Err(PhoneCardSwitchError::Unconfigured) => return Ok(PhoneCardState::Unconfigured),
            sent => sent?,
        }
        state.await.map_err(|_| PhoneCardSwitchError::Stopping)
    }

    fn commands(&self) -> MutexGuard<'_, Option<mpsc::Sender<PhoneCardCommand>>> {
        self.0
            .commands
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, command: PhoneCardCommand) -> Result<(), PhoneCardSwitchError> {
        let commands = self.commands();
        let Some(commands) = &*commands else {
            return Err(PhoneCardSwitchError::Unconfigured);
        };
        commands.try_send(command).map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => PhoneCardSwitchError::Busy,
            mpsc::error::TrySendError::Closed(_) => PhoneCardSwitchError::Stopping,
        })
    }

    fn publish(&self, state: PhoneCardState) {
        self.0.state.send_if_modified(|previous| {
            let changed = *previous != state;
            *previous = state;
            changed
        });
    }

    /// Takes switches at once, and answers them while the returned worker runs, until
    /// `cancellation`, which ends a card that shows.
    pub(crate) fn run<P: PhoneCardPublisher>(
        self,
        publisher: P,
        agents: impl PhoneCardAgents,
        clock: impl Fn() -> AgentTime + Send + Sync + 'static,
        cancellation: CancellationToken,
    ) -> impl Future<Output = ()> + Send {
        let (sender, commands) = mpsc::channel(COMMANDS_PENDING_MAX);
        *self.commands() = Some(sender);
        PhoneCardWorker::new(self, publisher, agents, clock, commands, cancellation).run()
    }
}

impl PhoneCardAgents for AgentMonitor {
    fn follow(&self) -> FollowedAgents {
        let (snapshot, interest) = self.subscribe();
        FollowedAgents {
            snapshot,
            history: self.subscribe_history(),
            _interest: interest,
        }
    }
}

#[cfg(test)]
pub(crate) mod stand_in;
#[cfg(test)]
mod tests;
