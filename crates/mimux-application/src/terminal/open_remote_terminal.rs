use mimux_models::{
    HostSession, RemoteHost, RemoteHostListing, RemoteHostSessions, SessionName,
    terminal::{TerminalVisibility, dimensions::TerminalDimensions},
};
use thiserror::Error;

use crate::ports::{RemoteHostClient, RemoteTerminalClient, TerminalClientError, TerminalSession};

pub struct OpenRemoteTerminal {
    pub host: RemoteHost,
    pub session_name: SessionName,
    pub dimensions: TerminalDimensions,
    pub visibility: TerminalVisibility,
}

pub struct OpenedRemoteTerminal {
    pub session: Box<dyn TerminalSession>,
    /// The host's sessions as asking it found them, when its latest listing predated the session.
    pub observation: Option<RemoteHostSessions>,
}

#[derive(Debug, Error)]
pub enum OpenRemoteTerminalError {
    #[error("{0} is not a configured remote host")]
    UnknownHost(RemoteHost),
    #[error("terminal session does not exist: {0}")]
    SessionNotFound(HostSession),
    #[error("listing {host}'s sessions")]
    Listing {
        host: RemoteHost,
        #[source]
        source: anyhow::Error,
    },
    #[error(transparent)]
    Terminal(#[from] TerminalClientError),
    #[error("terminal open worker failed")]
    Worker(#[source] tokio::task::JoinError),
}

/// Attaches to a session on a configured host. A latest listing that shows the session ended may
/// predate it, as for a session started moments ago, so the host is asked before refusing; while
/// the host is unreachable or not yet listed, the attachment reports what it finds.
pub async fn execute(
    command: OpenRemoteTerminal,
    remote_hosts: &[RemoteHostSessions],
    client: &impl RemoteHostClient,
    terminals: &impl RemoteTerminalClient,
) -> Result<OpenedRemoteTerminal, OpenRemoteTerminalError> {
    let listing = remote_hosts
        .iter()
        .find(|state| state.host == command.host)
        .map(|state| &state.listing)
        .ok_or_else(|| OpenRemoteTerminalError::UnknownHost(command.host.clone()))?;
    let observation = if listing.lists_as_ended(&command.session_name) {
        let sessions = client
            .list_sessions(&command.host)
            .await
            .map_err(|source| OpenRemoteTerminalError::Listing {
                host: command.host.clone(),
                source,
            })?;
        if !sessions.contains(&command.session_name) {
            return Err(OpenRemoteTerminalError::SessionNotFound(
                HostSession::remote(command.host, command.session_name),
            ));
        }
        Some(RemoteHostSessions {
            connection: mimux_models::RemoteHostConnection::default(),
            host: command.host.clone(),
            listing: RemoteHostListing::Running(sessions),
        })
    } else {
        None
    };
    let terminals = terminals.clone();
    let session = tokio::task::spawn_blocking(move || {
        terminals.open(
            &command.host,
            &command.session_name,
            command.dimensions,
            command.visibility,
        )
    })
    .await
    .map_err(OpenRemoteTerminalError::Worker)??;
    Ok(OpenedRemoteTerminal {
        session,
        observation,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use mimux_models::{
        ProjectId, ProjectPath, ScratchSessionBase, UploadFileBytes, UploadFileName,
        files::AbsoluteFilePath,
    };

    use super::*;
    use crate::{
        ports::{RemoteProjectUploadError, RemoteScratchSessionError, TerminalIo},
        terminal::open_remote_terminal,
    };

    #[derive(Clone)]
    struct Host {
        sessions: Vec<SessionName>,
        opened: Arc<AtomicUsize>,
    }

    struct Session;

    impl TerminalSession for Session {
        fn take_io(&mut self) -> Option<TerminalIo> {
            None
        }

        fn resize(&self, _: TerminalDimensions) -> anyhow::Result<()> {
            Ok(())
        }

        fn shutdown(self: Box<Self>) {}
    }

    impl RemoteHostClient for Host {
        fn list_sessions(
            &self,
            _: &RemoteHost,
        ) -> impl Future<Output = anyhow::Result<Vec<SessionName>>> + Send {
            std::future::ready(Ok(self.sessions.clone()))
        }

        fn create_project_session(
            &self,
            _: &RemoteHost,
            _: &ProjectId,
            _: &SessionName,
        ) -> impl Future<Output = anyhow::Result<()>> + Send {
            std::future::ready(Err(anyhow::anyhow!("attaching creates no session")))
        }

        fn start_scratch_session(
            &self,
            _: &RemoteHost,
            _: &ScratchSessionBase,
            _: Option<&ProjectPath>,
        ) -> impl Future<Output = Result<SessionName, RemoteScratchSessionError>> + Send {
            std::future::ready(Err(RemoteScratchSessionError::Failed(anyhow::anyhow!(
                "attaching starts no session"
            ))))
        }

        fn delete_session(
            &self,
            _: &RemoteHost,
            _: &SessionName,
        ) -> impl Future<Output = anyhow::Result<bool>> + Send {
            std::future::ready(Err(anyhow::anyhow!("attaching deletes no session")))
        }

        fn upload_project_file(
            &self,
            _: &RemoteHost,
            _: &ProjectId,
            _: &UploadFileName,
            _: &UploadFileBytes,
        ) -> impl Future<Output = Result<AbsoluteFilePath, RemoteProjectUploadError>> + Send
        {
            std::future::ready(Err(RemoteProjectUploadError::Failed(anyhow::anyhow!(
                "attaching uploads no file"
            ))))
        }
    }

    impl RemoteTerminalClient for Host {
        fn open(
            &self,
            _: &RemoteHost,
            _: &SessionName,
            _: TerminalDimensions,
            _: TerminalVisibility,
        ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
            self.opened.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(Session))
        }
    }

    fn host() -> RemoteHost {
        RemoteHost::try_new("notebook".to_owned()).unwrap()
    }

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    async fn open(
        listed: &[&str],
        live: &[&str],
        name: &str,
    ) -> (Result<OpenedRemoteTerminal, OpenRemoteTerminalError>, usize) {
        let client = Host {
            sessions: live.iter().map(|name| session(name)).collect(),
            opened: Arc::default(),
        };
        let result = open_remote_terminal::execute(
            OpenRemoteTerminal {
                host: host(),
                session_name: session(name),
                dimensions: TerminalDimensions::try_new(80, 24).unwrap(),
                visibility: TerminalVisibility::Shown,
            },
            &[RemoteHostSessions {
                connection: mimux_models::RemoteHostConnection::default(),
                host: host(),
                listing: RemoteHostListing::Running(
                    listed.iter().map(|name| session(name)).collect(),
                ),
            }],
            &client,
            &client,
        )
        .await;
        (result, client.opened.load(Ordering::SeqCst))
    }

    #[tokio::test]
    async fn a_session_newer_than_the_listing_attaches_after_asking_the_host() {
        let (opened, attaches) = open(&["alpha"], &["alpha", "fresh"], "fresh").await;
        let observation = opened.unwrap().observation.unwrap();
        assert_eq!(
            observation.listing,
            RemoteHostListing::Running(vec![session("alpha"), session("fresh")])
        );
        assert_eq!(attaches, 1);

        let (listed, _) = open(&["alpha"], &["alpha"], "alpha").await;
        assert!(
            listed.unwrap().observation.is_none(),
            "a listed session needs no check"
        );
    }

    #[tokio::test]
    async fn a_session_the_host_does_not_list_is_refused_without_attaching() {
        let (refused, attaches) = open(&["alpha"], &["alpha"], "gone").await;
        assert!(matches!(
            refused,
            Err(OpenRemoteTerminalError::SessionNotFound(_))
        ));
        assert_eq!(attaches, 0);
    }
}
