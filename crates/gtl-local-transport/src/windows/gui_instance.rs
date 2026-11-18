use std::{io, time::Duration};

use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::windows::named_pipe::NamedPipeServer,
};
use windows_sys::Win32::Foundation::ERROR_NO_DATA;

use super::{LocalEndpoint, open_pipe, security};
use crate::{GuiActivation, GuiInstance};

#[derive(Debug)]
pub struct ActivationListener {
    endpoint: LocalEndpoint,
    server: NamedPipeServer,
}

impl ActivationListener {
    pub async fn next_activation(&mut self) -> io::Result<GuiActivation> {
        let result: io::Result<GuiActivation> = async {
            self.server.connect().await?;
            let mut bytes = [0; 2];
            tokio::time::timeout(Duration::from_secs(1), self.server.read_exact(&mut bytes))
                .await
                .map_err(|_| io::ErrorKind::TimedOut)??;
            let activation = GuiActivation::decode(bytes)?;
            self.server.write_all(&[1]).await?;
            Ok(activation)
        }
        .await;
        let next = security::create_pipe(&self.endpoint.name, &self.endpoint.user_sid, false)?;
        drop(std::mem::replace(&mut self.server, next));
        match result {
            Err(error) if error.raw_os_error() == Some(ERROR_NO_DATA.cast_signed()) => {
                Err(io::ErrorKind::UnexpectedEof.into())
            }
            result => result,
        }
    }
}

pub(crate) async fn claim(
    endpoint: &LocalEndpoint,
    activation: GuiActivation,
    timeout: Duration,
) -> io::Result<GuiInstance> {
    match security::create_pipe(&endpoint.name, &endpoint.user_sid, true) {
        Ok(server) => Ok(GuiInstance::First(ActivationListener {
            endpoint: endpoint.clone(),
            server,
        })),
        Err(create_error) => tokio::time::timeout(timeout, async {
            let mut connection = open_pipe(&endpoint.name, timeout)
                .await
                .map_err(|_| create_error)?;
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[allow(clippy::panic, reason = "asserts first-launch listener ownership")]
    async fn launches_preserve_background_activation_and_private_namespace() {
        let directory = tempfile::tempdir().unwrap();
        let endpoint = LocalEndpoint::gui_from_root(directory.path()).unwrap();
        assert_ne!(
            endpoint.path(),
            LocalEndpoint::from_root(directory.path()).unwrap().path()
        );
        let activation = GuiActivation {
            opens_diff: true,
            focuses_window: false,
        };
        let timeout = Duration::from_secs(2);
        let GuiInstance::First(mut first) = claim(&endpoint, activation, timeout).await.unwrap()
        else {
            panic!("first launch")
        };
        let receiver = tokio::spawn(async move {
            assert_eq!(first.next_activation().await.unwrap(), activation);
            first
        });
        assert!(matches!(
            claim(&endpoint, activation, timeout).await.unwrap(),
            GuiInstance::AlreadyRunning
        ));
        drop(receiver.await.unwrap());
    }
}
