use mimux_models::{
    HostSession, Profile, ProjectAppearance, ProjectId, ProjectName, RemoteHostSessions,
    terminal_catalog::{TerminalCatalog, TerminalCatalogSession},
};

use super::DecodeModelError;
use crate::pb;

impl From<TerminalCatalog> for pb::GetTerminalCatalogResponse {
    fn from(catalog: TerminalCatalog) -> Self {
        Self {
            profiles: catalog.profiles.iter().map(pb::Profile::from).collect(),
            sessions: catalog.sessions.into_iter().map(Into::into).collect(),
            remote_hosts: catalog.remote_hosts.into_iter().map(Into::into).collect(),
        }
    }
}

impl TryFrom<pb::GetTerminalCatalogResponse> for TerminalCatalog {
    type Error = DecodeModelError;

    fn try_from(catalog: pb::GetTerminalCatalogResponse) -> Result<Self, Self::Error> {
        Ok(Self {
            profiles: catalog
                .profiles
                .into_iter()
                .map(Profile::try_from)
                .collect::<Result<_, _>>()?,
            sessions: catalog
                .sessions
                .into_iter()
                .map(TerminalCatalogSession::try_from)
                .collect::<Result<_, _>>()?,
            remote_hosts: catalog
                .remote_hosts
                .into_iter()
                .map(RemoteHostSessions::try_from)
                .collect::<Result<_, _>>()?,
        })
    }
}

impl From<TerminalCatalogSession> for pb::TerminalCatalogSession {
    fn from(session: TerminalCatalogSession) -> Self {
        Self {
            project_id: session.project.to_string(),
            project_name: session.project_name.to_string(),
            session: Some(pb::HostSessionName::from(&session.session)),
            appearance: Some(pb::ProjectAppearance::from(&session.appearance)),
            live: session.live,
            in_profile: session.in_profile,
            host_offer: session.host_offer,
        }
    }
}

impl TryFrom<pb::TerminalCatalogSession> for TerminalCatalogSession {
    type Error = DecodeModelError;

    fn try_from(session: pb::TerminalCatalogSession) -> Result<Self, Self::Error> {
        Ok(Self {
            project: ProjectId::try_new(session.project_id)
                .map_err(|_| DecodeModelError::InvalidField("project_id"))?,
            project_name: ProjectName::try_new(session.project_name)
                .map_err(|_| DecodeModelError::InvalidField("project_name"))?,
            session: HostSession::try_from(
                session
                    .session
                    .ok_or(DecodeModelError::MissingField("session"))?,
            )?,
            appearance: ProjectAppearance::try_from(
                session
                    .appearance
                    .ok_or(DecodeModelError::MissingField("appearance"))?,
            )?,
            live: session.live,
            in_profile: session.in_profile,
            host_offer: session.host_offer,
        })
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{RemoteHost, SessionName};

    use super::*;

    fn session() -> TerminalCatalogSession {
        TerminalCatalogSession {
            project: ProjectId::try_new("MUX".to_owned()).unwrap(),
            project_name: ProjectName::try_new("mimux".to_owned()).unwrap(),
            session: HostSession::remote(
                RemoteHost::try_new("notebook".to_owned()).unwrap(),
                SessionName::try_new("mimux-2".to_owned()).unwrap(),
            ),
            appearance: ProjectAppearance::default(),
            live: false,
            in_profile: true,
            host_offer: true,
        }
    }

    #[test]
    fn session_decoding_requires_an_identity_and_validates_domain_values() {
        let expected = session();
        let encoded = pb::TerminalCatalogSession::from(expected.clone());
        assert_eq!(
            TerminalCatalogSession::try_from(encoded.clone()),
            Ok(expected)
        );
        assert_eq!(
            TerminalCatalogSession::try_from(pb::TerminalCatalogSession {
                session: None,
                ..encoded.clone()
            }),
            Err(DecodeModelError::MissingField("session"))
        );
        assert_eq!(
            TerminalCatalogSession::try_from(pb::TerminalCatalogSession {
                appearance: None,
                ..encoded.clone()
            }),
            Err(DecodeModelError::MissingField("appearance"))
        );
        for invalid in [
            pb::TerminalCatalogSession {
                project_id: String::new(),
                ..encoded.clone()
            },
            pb::TerminalCatalogSession {
                project_name: String::new(),
                ..encoded.clone()
            },
            pb::TerminalCatalogSession {
                appearance: Some(pb::ProjectAppearance {
                    icon: "Not An Icon".to_owned(),
                    ..pb::ProjectAppearance::from(&ProjectAppearance::default())
                }),
                ..encoded.clone()
            },
            pb::TerminalCatalogSession {
                session: Some(pb::HostSessionName {
                    session_name: "bad:name".to_owned(),
                    host: None,
                }),
                ..encoded
            },
        ] {
            assert!(TerminalCatalogSession::try_from(invalid).is_err());
        }
    }
}
