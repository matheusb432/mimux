//! The address of a wake relay: a page another device serves, such as the home phone's, that
//! wakes the computers on their home network while none of them answers.

use std::fmt;

use thiserror::Error;

/// Bounds what a configuration or a server answer can make a client keep and show.
const WAKE_RELAY_ADDRESS_LENGTH_MAX: usize = 256;

/// An `http` or `https` URL naming a host, without credentials or a fragment, which a client
/// opens as a link.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WakeRelayAddress(url::Url);

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum WakeRelayAddressError {
    #[error("is longer than {WAKE_RELAY_ADDRESS_LENGTH_MAX} bytes")]
    TooLong,
    #[error("is not a URL")]
    NotUrl,
    #[error("is not an `http` or `https` URL")]
    NotHttp,
    #[error("names no host")]
    NoHost,
    #[error("carries a user name or password")]
    Credentials,
    #[error("carries a fragment")]
    Fragment,
}

impl WakeRelayAddress {
    /// # Errors
    ///
    /// Returns an error when `value` is not an `http` or `https` URL that names a host, or
    /// carries credentials or a fragment.
    pub fn parse(value: &str) -> Result<Self, WakeRelayAddressError> {
        if value.len() > WAKE_RELAY_ADDRESS_LENGTH_MAX {
            return Err(WakeRelayAddressError::TooLong);
        }
        let url = url::Url::parse(value).map_err(|_| WakeRelayAddressError::NotUrl)?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(WakeRelayAddressError::NotHttp);
        }
        if url.host().is_none() {
            return Err(WakeRelayAddressError::NoHost);
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(WakeRelayAddressError::Credentials);
        }
        if url.fragment().is_some() {
            return Err(WakeRelayAddressError::Fragment);
        }
        Ok(Self(url))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Display for WakeRelayAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::str::FromStr for WakeRelayAddress {
    type Err = WakeRelayAddressError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_http_address_on_the_tailnet_parses_and_reads_back_normalized() {
        let address = WakeRelayAddress::parse("http://home-phone:7979").unwrap();
        assert_eq!(address.as_str(), "http://home-phone:7979/");
        assert_eq!(
            WakeRelayAddress::parse("https://phone.example.ts.net/wake")
                .unwrap()
                .as_str(),
            "https://phone.example.ts.net/wake"
        );
    }

    #[test]
    fn addresses_a_link_should_not_open_are_rejected() {
        for (value, error) in [
            ("home-phone:7979", WakeRelayAddressError::NotHttp),
            ("not a url", WakeRelayAddressError::NotUrl),
            ("javascript:alert(1)", WakeRelayAddressError::NotHttp),
            ("file:///etc/passwd", WakeRelayAddressError::NotHttp),
            (
                "http://user:secret@phone:7979/",
                WakeRelayAddressError::Credentials,
            ),
            ("http://phone:7979/#wake", WakeRelayAddressError::Fragment),
        ] {
            assert_eq!(WakeRelayAddress::parse(value), Err(error), "{value}");
        }
        let long = format!("http://phone/{}", "a".repeat(WAKE_RELAY_ADDRESS_LENGTH_MAX));
        assert_eq!(
            WakeRelayAddress::parse(&long),
            Err(WakeRelayAddressError::TooLong)
        );
    }
}
