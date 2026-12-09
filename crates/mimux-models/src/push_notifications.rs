pub mod app_items;
pub mod desk_presence;

use thiserror::Error;

use crate::{
    HostSession, MachineName, ProjectMuxSessionName, ProjectName, SessionName,
    terminal_activity::TerminalAttentionReason,
};

pub const PUSH_SUBSCRIPTIONS_MAX: usize = 16;
pub const PUSH_SUBSCRIPTION_ENDPOINT_BYTES_MAX: usize = 2048;
pub const PUSH_APP_ORIGIN_BYTES_MAX: usize = 256;
pub const PUSH_VAPID_CONTACT_BYTES_MAX: usize = 256;
pub const PUSH_VAPID_PRIVATE_KEY_BYTES: usize = 32;
pub const PUSH_P256_PUBLIC_KEY_BYTES: usize = 65;
pub const PUSH_AUTH_SECRET_BYTES: usize = 16;

const TERMINAL_SESSION_ROUTE: &str = "/terminal?term=";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PushVapidKeyPair {
    private_key: [u8; PUSH_VAPID_PRIVATE_KEY_BYTES],
    public_key: [u8; PUSH_P256_PUBLIC_KEY_BYTES],
}

impl PushVapidKeyPair {
    pub fn try_new(private_key: &[u8], public_key: &[u8]) -> Result<Self, PushKeyError> {
        let private_key = private_key
            .try_into()
            .map_err(|_| PushKeyError::PrivateKeyLength)?;
        Ok(Self {
            private_key,
            public_key: uncompressed_p256_point(public_key)?,
        })
    }

    #[must_use]
    pub const fn private_key(&self) -> &[u8; PUSH_VAPID_PRIVATE_KEY_BYTES] {
        &self.private_key
    }

    #[must_use]
    pub const fn public_key(&self) -> &[u8; PUSH_P256_PUBLIC_KEY_BYTES] {
        &self.public_key
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum PushKeyError {
    #[error("push private key must be {PUSH_VAPID_PRIVATE_KEY_BYTES} bytes")]
    PrivateKeyLength,
    #[error(
        "push public key must be an uncompressed {PUSH_P256_PUBLIC_KEY_BYTES}-byte P-256 point"
    )]
    PublicKeyShape,
    #[error("push auth secret must be {PUSH_AUTH_SECRET_BYTES} bytes")]
    AuthSecretLength,
}

fn uncompressed_p256_point(bytes: &[u8]) -> Result<[u8; PUSH_P256_PUBLIC_KEY_BYTES], PushKeyError> {
    let point: [u8; PUSH_P256_PUBLIC_KEY_BYTES] =
        bytes.try_into().map_err(|_| PushKeyError::PublicKeyShape)?;
    if point[0] != 0x04 {
        return Err(PushKeyError::PublicKeyShape);
    }
    Ok(point)
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PushSubscriptionEndpoint(String);

impl PushSubscriptionEndpoint {
    pub fn try_new(raw: String) -> Result<Self, PushSubscriptionEndpointError> {
        if raw.is_empty() || raw.len() > PUSH_SUBSCRIPTION_ENDPOINT_BYTES_MAX {
            return Err(PushSubscriptionEndpointError::Length);
        }
        if !(raw.starts_with("https://") || raw.starts_with("http://")) {
            return Err(PushSubscriptionEndpointError::Scheme);
        }
        if raw.chars().any(char::is_whitespace) {
            return Err(PushSubscriptionEndpointError::Scheme);
        }
        Ok(Self(raw))
    }
}

impl AsRef<str> for PushSubscriptionEndpoint {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum PushSubscriptionEndpointError {
    #[error("push endpoint must be 1 to {PUSH_SUBSCRIPTION_ENDPOINT_BYTES_MAX} bytes")]
    Length,
    #[error("push endpoint must be an http or https URL without whitespace")]
    Scheme,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PushAppOrigin(String);

impl PushAppOrigin {
    pub fn try_new(raw: String) -> Result<Self, PushAppOriginError> {
        if raw.is_empty() || raw.len() > PUSH_APP_ORIGIN_BYTES_MAX {
            return Err(PushAppOriginError::Length);
        }
        let host = raw
            .strip_prefix("https://")
            .or_else(|| raw.strip_prefix("http://"))
            .ok_or(PushAppOriginError::Shape)?;
        if host.is_empty()
            || host.contains(['/', '?', '#'])
            || host.chars().any(char::is_whitespace)
        {
            return Err(PushAppOriginError::Shape);
        }
        Ok(Self(raw))
    }
}

impl AsRef<str> for PushAppOrigin {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum PushAppOriginError {
    #[error("push app origin must be 1 to {PUSH_APP_ORIGIN_BYTES_MAX} bytes")]
    Length,
    #[error("push app origin must be an http or https origin without a path")]
    Shape,
}

/// The operator a push service can reach about this server's pushes, which VAPID's `sub` claim
/// names: a `mailto:` address or an `https:` URL, the forms RFC 8292 gives, on a host other than
/// `localhost` or a loopback address.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PushVapidContact(String);

impl PushVapidContact {
    pub fn try_new(raw: String) -> Result<Self, PushVapidContactError> {
        if raw.is_empty() || raw.len() > PUSH_VAPID_CONTACT_BYTES_MAX {
            return Err(PushVapidContactError::Length);
        }
        if raw
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
        {
            return Err(PushVapidContactError::Shape);
        }
        let host = if let Some(address) = raw.strip_prefix("mailto:") {
            address
                .rsplit_once('@')
                .filter(|(user, _)| !user.is_empty())
                .map(|(_, domain)| mail_domain_host(domain))
        } else if let Some(location) = raw.strip_prefix("https://") {
            location.split(['/', '?', '#']).next().map(authority_host)
        } else {
            return Err(PushVapidContactError::Scheme);
        };
        let host = host
            .filter(|host| !host.is_empty())
            .ok_or(PushVapidContactError::Shape)?;
        if names_this_machine(host) {
            return Err(PushVapidContactError::Loopback);
        }
        Ok(Self(raw))
    }

    /// The origin a subscriber loaded the app from, when it is a contact: an `https:` origin on
    /// a host other than this machine's own names.
    #[must_use]
    pub fn from_app_origin(origin: &PushAppOrigin) -> Option<Self> {
        Self::try_new(origin.as_ref().to_owned()).ok()
    }
}

impl AsRef<str> for PushVapidContact {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

fn mail_domain_host(domain: &str) -> &str {
    let domain = domain.split('?').next().unwrap_or_default();
    domain
        .strip_prefix('[')
        .and_then(|literal| literal.strip_suffix(']'))
        .unwrap_or(domain)
}

fn authority_host(authority: &str) -> &str {
    let host_and_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host_and_port)| host_and_port);
    if let Some(bracketed) = host_and_port.strip_prefix('[') {
        return bracketed.split_once(']').map_or("", |(host, _)| host);
    }
    host_and_port
        .split_once(':')
        .map_or(host_and_port, |(host, _)| host)
}

fn names_this_machine(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == "localhost"
        || host.ends_with(".localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback() || address.is_unspecified())
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum PushVapidContactError {
    #[error("push contact must be 1 to {PUSH_VAPID_CONTACT_BYTES_MAX} bytes")]
    Length,
    #[error("push contact must start with `mailto:` or `https://`")]
    Scheme,
    #[error(
        "push contact must be an email address after `mailto:` or a host after `https://`, without spaces"
    )]
    Shape,
    #[error("push contact must name a host other than `localhost` or a loopback address")]
    Loopback,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PushSubscription {
    endpoint: PushSubscriptionEndpoint,
    app_origin: PushAppOrigin,
    p256dh: [u8; PUSH_P256_PUBLIC_KEY_BYTES],
    auth: [u8; PUSH_AUTH_SECRET_BYTES],
}

impl PushSubscription {
    pub fn try_new(
        endpoint: PushSubscriptionEndpoint,
        app_origin: PushAppOrigin,
        p256dh: &[u8],
        auth: &[u8],
    ) -> Result<Self, PushKeyError> {
        Ok(Self {
            endpoint,
            app_origin,
            p256dh: uncompressed_p256_point(p256dh)?,
            auth: auth
                .try_into()
                .map_err(|_| PushKeyError::AuthSecretLength)?,
        })
    }

    #[must_use]
    pub const fn endpoint(&self) -> &PushSubscriptionEndpoint {
        &self.endpoint
    }

    #[must_use]
    pub const fn app_origin(&self) -> &PushAppOrigin {
        &self.app_origin
    }

    #[must_use]
    pub const fn p256dh(&self) -> &[u8; PUSH_P256_PUBLIC_KEY_BYTES] {
        &self.p256dh
    }

    #[must_use]
    pub const fn auth(&self) -> &[u8; PUSH_AUTH_SECRET_BYTES] {
        &self.auth
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PushNotification {
    title: String,
    body: String,
    navigate_path: String,
    tag: String,
}

impl PushNotification {
    #[must_use]
    /// Notifies of `session` on `machine`, which the link names, so whichever box of the
    /// workspace the app calls opens that machine's session.
    pub fn for_attention(
        project: &PushTarget,
        machine: &MachineName,
        session: &SessionName,
        reason: &TerminalAttentionReason,
    ) -> Self {
        let canonical = SessionName::from(project.mux_session_name.clone());
        let title = if *session == canonical {
            project.display_name.to_string()
        } else {
            format!("{} \u{b7} {session}", project.display_name)
        };
        Self {
            title,
            body: reason.to_string(),
            navigate_path: format!(
                "{TERMINAL_SESSION_ROUTE}{}",
                HostSession::remote(machine.as_remote_host().clone(), session.clone()).key()
            ),
            tag: session.to_string(),
        }
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    #[must_use]
    pub fn body(&self) -> &str {
        &self.body
    }

    #[must_use]
    pub fn navigate_path(&self) -> &str {
        &self.navigate_path
    }

    #[must_use]
    pub fn tag(&self) -> &str {
        &self.tag
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PushTarget {
    display_name: ProjectName,
    mux_session_name: ProjectMuxSessionName,
}

impl PushTarget {
    #[must_use]
    pub const fn new(display_name: ProjectName, mux_session_name: ProjectMuxSessionName) -> Self {
        Self {
            display_name,
            mux_session_name,
        }
    }

    #[must_use]
    pub const fn display_name(&self) -> &ProjectName {
        &self.display_name
    }
}

/// Push-enabled active projects, resolved against every active project's canonical name.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PushTargets {
    targets: Vec<PushTarget>,
    muted_project_session_names: Vec<ProjectMuxSessionName>,
}

impl PushTargets {
    /// `muted_project_session_names` names the other active projects, whose canonical sessions
    /// stay theirs when they match a target's indexed session.
    #[must_use]
    pub fn new(
        targets: Vec<PushTarget>,
        muted_project_session_names: Vec<ProjectMuxSessionName>,
    ) -> Self {
        Self {
            targets,
            muted_project_session_names,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.targets.is_empty()
    }

    #[must_use]
    pub fn project_for_session(&self, session: &SessionName) -> Option<&PushTarget> {
        if self
            .muted_project_session_names
            .iter()
            .any(|name| name.as_ref() == session.as_ref())
        {
            return None;
        }
        crate::find_project_session_owner(&self.targets, session, |target| &target.mux_session_name)
            .map(|(target, _)| target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal_activity::TerminalNotification;

    fn target(display_name: &str, session: &str) -> PushTarget {
        PushTarget::new(
            ProjectName::try_new(display_name.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(session.to_owned()).unwrap(),
        )
    }

    #[test]
    fn targets_own_every_indexed_session_unless_another_project_owns_the_canonical_name() {
        let targets = PushTargets::new(
            vec![target("Mimux", "mimux")],
            vec![ProjectMuxSessionName::try_new("mimux-7".to_owned()).unwrap()],
        );
        let project_name = |session: &str| {
            targets
                .project_for_session(&SessionName::try_new(session.to_owned()).unwrap())
                .map(|target| target.display_name().as_ref().to_owned())
        };

        assert_eq!(project_name("mimux").as_deref(), Some("Mimux"));
        assert_eq!(project_name("mimux-1").as_deref(), Some("Mimux"));
        assert_eq!(project_name("mimux-12").as_deref(), Some("Mimux"));
        assert_eq!(project_name("mimux-7"), None);
        assert_eq!(project_name("mimux-7-1"), None);
        assert_eq!(project_name("other"), None);
    }

    #[test]
    fn attention_notification_names_the_session_only_outside_the_canonical_one() {
        let project = target("Mimux", "mimux");
        let tower = MachineName::try_new("tower".to_owned()).unwrap();
        let canonical = PushNotification::for_attention(
            &project,
            &tower,
            &SessionName::try_new("mimux".to_owned()).unwrap(),
            &TerminalAttentionReason::Bell,
        );
        assert_eq!(canonical.title(), "Mimux");
        assert_eq!(canonical.body(), "Bell");
        assert_eq!(canonical.navigate_path(), "/terminal?term=tower:mimux");
        assert_eq!(canonical.tag(), "mimux");

        let slot = PushNotification::for_attention(
            &project,
            &tower,
            &SessionName::try_new("mimux-1".to_owned()).unwrap(),
            &TerminalAttentionReason::Notification(
                TerminalNotification::from_text("Claude Code", "Needs your input").unwrap(),
            ),
        );
        assert_eq!(slot.title(), "Mimux \u{b7} mimux-1");
        assert_eq!(slot.body(), "Claude Code: Needs your input");
        assert_eq!(slot.tag(), "mimux-1");
    }

    #[test]
    fn keys_and_subscriptions_reject_malformed_material() {
        let public = std::iter::once(4u8)
            .chain(std::iter::repeat_n(7u8, 64))
            .collect::<Vec<_>>();
        assert!(PushVapidKeyPair::try_new(&[1; 32], &public).is_ok());
        assert_eq!(
            PushVapidKeyPair::try_new(&[1; 31], &public),
            Err(PushKeyError::PrivateKeyLength)
        );
        assert_eq!(
            PushVapidKeyPair::try_new(&[1; 32], &[2; 65]),
            Err(PushKeyError::PublicKeyShape)
        );
        let endpoint =
            PushSubscriptionEndpoint::try_new("https://push.example/abc".to_owned()).unwrap();
        let origin = PushAppOrigin::try_new("https://mimux.example".to_owned()).unwrap();
        assert!(
            PushSubscription::try_new(endpoint.clone(), origin.clone(), &public, &[3; 16]).is_ok()
        );
        assert_eq!(
            PushSubscription::try_new(endpoint, origin, &public, &[3; 15]),
            Err(PushKeyError::AuthSecretLength)
        );
        assert_eq!(
            PushAppOrigin::try_new("https://mimux.example/".to_owned()),
            Err(PushAppOriginError::Shape)
        );
        assert_eq!(
            PushSubscriptionEndpoint::try_new("ftp://push.example".to_owned()),
            Err(PushSubscriptionEndpointError::Scheme)
        );
        assert_eq!(
            PushSubscriptionEndpoint::try_new(String::new()),
            Err(PushSubscriptionEndpointError::Length)
        );
    }

    #[test]
    fn vapid_contacts_are_mailto_addresses_or_https_urls_off_this_machine() {
        for contact in [
            "mailto:push@example.org",
            "https://example.org",
            "https://example.org/contact",
            "https://mimux.example:8443",
        ] {
            assert_eq!(
                PushVapidContact::try_new(contact.to_owned())
                    .unwrap()
                    .as_ref(),
                contact
            );
        }
        for (contact, error) in [
            ("", PushVapidContactError::Length),
            ("http://example.org", PushVapidContactError::Scheme),
            ("push@example.org", PushVapidContactError::Scheme),
            ("mailto:", PushVapidContactError::Shape),
            ("mailto:push", PushVapidContactError::Shape),
            ("mailto:@example.org", PushVapidContactError::Shape),
            ("https://", PushVapidContactError::Shape),
            ("https:///contact", PushVapidContactError::Shape),
            ("https://:8443", PushVapidContactError::Shape),
            ("mailto:push @example.org", PushVapidContactError::Shape),
            ("mailto:push@localhost", PushVapidContactError::Loopback),
            ("mailto:push@[127.0.0.1]", PushVapidContactError::Loopback),
            ("https://localhost", PushVapidContactError::Loopback),
            (
                "https://LOCALHOST:8443/contact",
                PushVapidContactError::Loopback,
            ),
            ("https://mimux.localhost", PushVapidContactError::Loopback),
            ("https://push@localhost", PushVapidContactError::Loopback),
            ("https://127.0.0.1:8443", PushVapidContactError::Loopback),
            ("https://[::1]:8443", PushVapidContactError::Loopback),
        ] {
            assert_eq!(
                PushVapidContact::try_new(contact.to_owned()),
                Err(error),
                "{contact}"
            );
        }
        assert_eq!(
            PushVapidContact::try_new(format!(
                "https://{}",
                "a".repeat(PUSH_VAPID_CONTACT_BYTES_MAX)
            )),
            Err(PushVapidContactError::Length)
        );
    }

    #[test]
    fn only_https_app_origins_off_this_machine_serve_as_contacts() {
        let contact = |origin: &str| {
            PushVapidContact::from_app_origin(&PushAppOrigin::try_new(origin.to_owned()).unwrap())
                .map(|contact| contact.as_ref().to_owned())
        };
        assert_eq!(
            contact("https://mimux.example").as_deref(),
            Some("https://mimux.example")
        );
        assert_eq!(contact("http://mimux.example"), None);
        assert_eq!(contact("http://localhost:3000"), None);
        assert_eq!(contact("https://localhost:8443"), None);
    }
}
