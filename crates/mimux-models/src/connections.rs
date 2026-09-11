use std::fmt;

use thiserror::Error;

#[derive(Clone)]
pub struct ConnectionCredential(String);

#[derive(Debug, Error)]
#[error("the connection credential is invalid")]
pub struct ConnectionCredentialError;

impl ConnectionCredential {
    pub fn parse(value: String) -> Result<Self, ConnectionCredentialError> {
        if value.len() != 64
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(ConnectionCredentialError);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        Self(
            bytes
                .into_iter()
                .flat_map(|byte| {
                    [
                        char::from(HEX[usize::from(byte >> 4)]),
                        char::from(HEX[usize::from(byte & 15)]),
                    ]
                })
                .collect(),
        )
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ConnectionCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ConnectionCredential([redacted])")
    }
}

#[derive(Clone)]
pub struct PairingCredential(String);

impl PairingCredential {
    pub fn parse(value: String) -> Result<Self, ConnectionCredentialError> {
        if value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_digit()) {
            return Ok(Self(value));
        }
        ConnectionCredential::parse(value).map(|credential| Self(credential.0))
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PairingCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("PairingCredential([redacted])")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PairedDeviceId(String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionLabel(String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionOrigin(url::Url);

#[derive(Debug, Error)]
#[error("the connection value is invalid")]
pub struct ConnectionValueError;

impl PairedDeviceId {
    pub fn parse(value: String) -> Result<Self, ConnectionValueError> {
        if value.len() != 32
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(ConnectionValueError);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn from_credential(credential: &ConnectionCredential) -> Self {
        Self(credential.expose()[..32].to_owned())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl ConnectionLabel {
    pub fn parse(value: &str) -> Result<Self, ConnectionValueError> {
        let value = value.trim();
        if value.is_empty() || value.chars().count() > 80 || value.chars().any(char::is_control) {
            return Err(ConnectionValueError);
        }
        Ok(Self(value.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl ConnectionOrigin {
    pub fn parse(value: &str) -> Result<Self, ConnectionValueError> {
        if value.len() > 256 {
            return Err(ConnectionValueError);
        }
        let url = url::Url::parse(value).map_err(|_| ConnectionValueError)?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(ConnectionValueError);
        }
        Ok(Self(url))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str().trim_end_matches('/')
    }

    #[must_use]
    pub fn is_secure(&self) -> bool {
        self.0.scheme() == "https"
    }

    #[must_use]
    pub fn authority(&self) -> &str {
        &self.0[url::Position::BeforeHost..url::Position::AfterPort]
    }
}

#[derive(Clone, Debug)]
pub struct PairedDevice {
    pub id: PairedDeviceId,
    pub label: ConnectionLabel,
    pub origin: ConnectionOrigin,
    pub created_at: i64,
}

#[derive(Clone, Debug)]
pub struct LanConfiguration {
    pub enabled: bool,
    pub port: u16,
}

#[derive(Clone, Debug)]
pub enum TailscaleAccess {
    Enabled(ConnectionOrigin),
    Available,
    Conflict(String),
    Unavailable(String),
}
