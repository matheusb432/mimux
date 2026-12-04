use mimux_models::{
    ProjectId, RemoteHost, RemoteHostSessions, RemoteHostUnavailable, UploadFileBytes,
    UploadFileName, files::AbsoluteFilePath,
};
use thiserror::Error;

use crate::{
    ports::{RemoteHostClient, RemoteProjectUploadError},
    terminal::remote_host_admission::{self, RemoteHostAdmissionError},
};

#[derive(Debug)]
pub struct UploadRemoteProjectFile {
    pub host: RemoteHost,
    pub project_id: ProjectId,
    pub file_name: UploadFileName,
    pub file_bytes: UploadFileBytes,
}

#[derive(Debug, Error)]
pub enum UploadRemoteProjectFileError {
    #[error("{0} is not a configured remote host")]
    UnknownHost(RemoteHost),
    #[error("{} is not answering", .0.host())]
    HostUnavailable(Box<RemoteHostUnavailable>),
    #[error(transparent)]
    Remote(#[from] RemoteProjectUploadError),
}

impl From<RemoteHostAdmissionError> for UploadRemoteProjectFileError {
    fn from(error: RemoteHostAdmissionError) -> Self {
        match error {
            RemoteHostAdmissionError::UnknownHost(host) => Self::UnknownHost(host),
            RemoteHostAdmissionError::HostUnavailable(unavailable) => {
                Self::HostUnavailable(unavailable)
            }
        }
    }
}

/// Writes a file into the current upload destination of a configured host's project with the
/// same ID, through the host's own Mimux, which resolves the project's destination there.
/// Returns the file's absolute path on that host. A host the latest listing holds as not answering
/// is refused before any connection.
#[cqrsy::command]
pub async fn execute(
    command: UploadRemoteProjectFile,
    remote_hosts: &[RemoteHostSessions],
    client: &impl RemoteHostClient,
) -> Result<AbsoluteFilePath, UploadRemoteProjectFileError> {
    remote_host_admission::admit(&command.host, remote_hosts)?;
    Ok(client
        .upload_project_file(
            &command.host,
            &command.project_id,
            &command.file_name,
            &command.file_bytes,
        )
        .await?)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use std::sync::{Arc, Mutex};

    use mimux_models::{ProjectPath, ScratchSessionBase, SessionName};

    use super::*;
    use crate::{
        files::upload_remote_project_file,
        ports::{RemoteHostCommandError, RemoteScratchSessionError},
    };

    const STORED_PATH: &str = "/srv/alpha/.mimux/uploaded/diagram (1).png";

    #[derive(Clone, Debug, PartialEq)]
    struct ReceivedUpload {
        host: RemoteHost,
        project: ProjectId,
        file_name: String,
        bytes: Vec<u8>,
    }

    /// Records each upload it receives, then stores it at [`STORED_PATH`] or refuses it.
    #[derive(Clone, Default)]
    struct Host {
        received: Arc<Mutex<Vec<ReceivedUpload>>>,
        refusal: Option<&'static str>,
    }

    impl Host {
        fn received(&self) -> Vec<ReceivedUpload> {
            self.received.lock().unwrap().clone()
        }
    }

    impl RemoteHostClient for Host {
        fn list_sessions(
            &self,
            _: &RemoteHost,
        ) -> impl Future<Output = anyhow::Result<Vec<SessionName>>> + Send {
            std::future::ready(Err(anyhow::anyhow!("uploading lists no sessions")))
        }

        fn create_project_session(
            &self,
            _: &RemoteHost,
            _: &ProjectId,
            _: &SessionName,
        ) -> impl Future<Output = Result<(), RemoteHostCommandError>> + Send {
            std::future::ready(Err(RemoteHostCommandError::Failed(anyhow::anyhow!(
                "uploading creates no session"
            ))))
        }

        fn start_scratch_session(
            &self,
            _: &RemoteHost,
            _: &ScratchSessionBase,
            _: Option<&ProjectPath>,
        ) -> impl Future<Output = Result<SessionName, RemoteScratchSessionError>> + Send {
            std::future::ready(Err(RemoteScratchSessionError::Failed(anyhow::anyhow!(
                "uploading starts no session"
            ))))
        }

        fn delete_session(
            &self,
            _: &RemoteHost,
            _: &SessionName,
        ) -> impl Future<Output = Result<bool, RemoteHostCommandError>> + Send {
            std::future::ready(Err(RemoteHostCommandError::Failed(anyhow::anyhow!(
                "uploading deletes no session"
            ))))
        }

        fn upload_project_file(
            &self,
            host: &RemoteHost,
            project: &ProjectId,
            file_name: &UploadFileName,
            file_bytes: &UploadFileBytes,
        ) -> impl Future<Output = Result<AbsoluteFilePath, RemoteProjectUploadError>> + Send
        {
            self.received.lock().unwrap().push(ReceivedUpload {
                host: host.clone(),
                project: project.clone(),
                file_name: file_name.as_str().to_owned(),
                bytes: file_bytes.as_slice().to_vec(),
            });
            std::future::ready(match self.refusal {
                Some(reason) => Err(RemoteProjectUploadError::Refused(reason.to_owned())),
                None => Ok(AbsoluteFilePath::try_new(STORED_PATH.to_owned()).unwrap()),
            })
        }
    }

    fn host(name: &str) -> RemoteHost {
        RemoteHost::try_new(name.to_owned()).unwrap()
    }

    /// Configured hosts named `names`, each listed as answering.
    fn answering(names: &[&str]) -> Vec<RemoteHostSessions> {
        names
            .iter()
            .map(|name| RemoteHostSessions {
                connection: mimux_models::RemoteHostConnection::default(),
                host: host(name),
                listing: mimux_models::RemoteHostListing::Running(Vec::new()),
                wake: mimux_models::RemoteHostWake::default(),
                wakeable_hosts: Vec::new(),
            })
            .collect()
    }

    fn upload(host_name: &str) -> UploadRemoteProjectFile {
        UploadRemoteProjectFile {
            host: host(host_name),
            project_id: ProjectId::try_new("ALP".to_owned()).unwrap(),
            file_name: UploadFileName::try_new("diagram.png".to_owned()).unwrap(),
            file_bytes: UploadFileBytes::try_new(b"invented bytes".to_vec()).unwrap(),
        }
    }

    #[tokio::test]
    async fn a_configured_host_stores_the_file_through_its_own_mimux() {
        let client = Host::default();
        let path = upload_remote_project_file::execute(
            upload("notebook"),
            &answering(&["build-box", "notebook"]),
            &client,
        )
        .await
        .unwrap();
        assert_eq!(path.into_inner(), STORED_PATH);
        assert_eq!(
            client.received(),
            [ReceivedUpload {
                host: host("notebook"),
                project: ProjectId::try_new("ALP".to_owned()).unwrap(),
                file_name: "diagram.png".to_owned(),
                bytes: b"invented bytes".to_vec(),
            }]
        );
    }

    #[tokio::test]
    async fn an_unknown_host_or_one_held_as_not_answering_is_refused_without_contacting_it() {
        let client = Host::default();
        let error =
            upload_remote_project_file::execute(upload("rig"), &answering(&["notebook"]), &client)
                .await
                .unwrap_err();
        assert!(
            matches!(&error, UploadRemoteProjectFileError::UnknownHost(unknown) if *unknown == host("rig")),
            "{error:?}"
        );

        let mut away = answering(&["notebook"]);
        away[0].listing = mimux_models::RemoteHostListing::Unreachable {
            cause: mimux_models::RemoteHostUnavailableCause::AsleepOrOff,
            reason: "Tailscale holds notebook as offline".to_owned(),
            last_known_sessions: Vec::new(),
        };
        let error = upload_remote_project_file::execute(upload("notebook"), &away, &client)
            .await
            .unwrap_err();
        assert!(
            matches!(&error, UploadRemoteProjectFileError::HostUnavailable(unavailable)
                if unavailable.host() == &host("notebook")),
            "{error:?}"
        );
        assert_eq!(client.received(), Vec::new());
    }

    #[tokio::test]
    async fn the_hosts_refusal_keeps_its_category_and_explanation() {
        let client = Host {
            refusal: Some("the Mimux on notebook refused the upload: project is paused"),
            ..Host::default()
        };
        let error = upload_remote_project_file::execute(
            upload("notebook"),
            &answering(&["notebook"]),
            &client,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(
                &error,
                UploadRemoteProjectFileError::Remote(RemoteProjectUploadError::Refused(_))
            ),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            "the Mimux on notebook refused the upload: project is paused"
        );
    }
}
