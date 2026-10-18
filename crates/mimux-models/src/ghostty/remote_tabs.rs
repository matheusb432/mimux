//! Desktop tabs attached to sessions on other hosts.

use crate::{HostSession, ProjectId, RemoteHost, SessionName};

/// A tab that attaches to a project session running on another host.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteTab {
    pub host: RemoteHost,
    pub project: ProjectId,
    pub session: SessionName,
}

impl RemoteTab {
    #[must_use]
    pub fn host_session(&self) -> HostSession {
        HostSession::remote(self.host.clone(), self.session.clone())
    }
}
