use std::{io, time::Duration};

use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::UnixStream,
};
use tokio_stream::{StreamExt as _, wrappers::UnixListenerStream};

use super::{
    LocalEndpoint,
    listener::{BindUdsError, LocalListener, OwnedSocketPath},
};
use crate::{GuiActivation, GuiInstance};

#[derive(Debug)]
pub struct ActivationListener {
    incoming: UnixListenerStream,
    _ownership: OwnedSocketPath,
}

impl ActivationListener {
    pub async fn next_activation(&mut self) -> io::Result<GuiActivation> {
        let mut connection = self
            .incoming
            .next()
            .await
            .ok_or(io::ErrorKind::UnexpectedEof)??;
        let mut bytes = [0; 2];
        tokio::time::timeout(Duration::from_secs(1), connection.read_exact(&mut bytes))
            .await
            .map_err(|_| io::ErrorKind::TimedOut)??;
        let activation = GuiActivation::decode(bytes)?;
        connection.write_all(&[1]).await?;
        Ok(activation)
    }
}

pub(crate) async fn claim(
    endpoint: &LocalEndpoint,
    activation: GuiActivation,
    timeout: Duration,
) -> io::Result<GuiInstance> {
    match LocalListener::bind(endpoint, timeout).await {
        Ok(listener) => {
            let (incoming, ownership) = listener.into_parts();
            Ok(GuiInstance::First(ActivationListener {
                incoming,
                _ownership: ownership,
            }))
        }
        Err(BindUdsError::AlreadyOwned { .. }) => tokio::time::timeout(timeout, async {
            let mut connection = UnixStream::connect(endpoint.path()).await?;
            connection.write_all(&activation.encode()).await?;
            let mut acknowledgement = [0];
            connection.read_exact(&mut acknowledgement).await?;
            if acknowledgement != [1] {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid GUI acknowledgement",
                ));
            }
            Ok(GuiInstance::AlreadyRunning)
        })
        .await
        .map_err(|_| io::ErrorKind::TimedOut)?,
        Err(error) => Err(io::Error::other(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(2);

    #[tokio::test]
    #[allow(clippy::panic, reason = "asserts first-launch listener ownership")]
    async fn activation_preserves_background_navigation_without_focusing() {
        let directory = tempfile::tempdir().unwrap();
        let endpoint = LocalEndpoint::gui_from_root(directory.path()).unwrap();
        let activation = GuiActivation {
            opens_diff: true,
            focuses_window: false,
        };
        let GuiInstance::First(mut first) = claim(&endpoint, activation, TIMEOUT).await.unwrap()
        else {
            panic!("first launch")
        };
        let receiver = tokio::spawn(async move {
            assert_eq!(
                first.next_activation().await.unwrap_err().kind(),
                io::ErrorKind::UnexpectedEof
            );
            assert_eq!(first.next_activation().await.unwrap(), activation);
            first
        });
        assert!(matches!(
            claim(&endpoint, activation, TIMEOUT).await.unwrap(),
            GuiInstance::AlreadyRunning
        ));
        drop(receiver.await.unwrap());
        assert!(!endpoint.path().exists());
        assert!(matches!(
            claim(&endpoint, activation, TIMEOUT).await.unwrap(),
            GuiInstance::First(_)
        ));
    }

    #[tokio::test]
    async fn gui_endpoint_rejects_foreign_file_and_unsafe_directory() {
        use std::os::unix::fs::PermissionsExt as _;
        let directory = tempfile::tempdir().unwrap();
        let endpoint = LocalEndpoint::gui_from_root(directory.path()).unwrap();
        let root = endpoint.path().parent().unwrap();
        std::fs::create_dir_all(root).unwrap();
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(endpoint.path(), b"preserve").unwrap();
        let activation = GuiActivation {
            opens_diff: false,
            focuses_window: true,
        };
        assert!(claim(&endpoint, activation, TIMEOUT).await.is_err());
        assert_eq!(std::fs::read(endpoint.path()).unwrap(), b"preserve");
        std::fs::remove_file(endpoint.path()).unwrap();
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(claim(&endpoint, activation, TIMEOUT).await.is_err());
    }
}
