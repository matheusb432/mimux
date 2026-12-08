//! Reads the wake relay's WebTransport certificates from its `/certificates` page, so pages can
//! pin them.

use std::time::Duration;

use mimux_models::{
    connections::wake_relay::WakeRelayAddress, phone_relay::PhoneRelayCertificates,
};
use mimux_wire::phone_relay::PhoneRelayJsonError;
use reqwest::redirect::Policy;

/// The relay is a phone on the home network or tailnet, which answers in well under this.
const REQUEST_DURATION_MAX: Duration = Duration::from_secs(10);
/// A page of a few dozen certificates is a few kilobytes.
const RESPONSE_BYTES_MAX: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum WakeRelayCertificatesError {
    #[error("the wake relay did not answer")]
    Unreachable(#[source] reqwest::Error),
    #[error("the wake relay answered HTTP {0}")]
    Status(reqwest::StatusCode),
    #[error("the wake relay's certificate list exceeded {RESPONSE_BYTES_MAX} bytes")]
    TooLarge,
    #[error("the wake relay's certificate list is unreadable")]
    Unreadable(#[source] PhoneRelayJsonError),
}

#[derive(Clone)]
pub struct WakeRelayCertificateSource {
    http: reqwest::Client,
}

impl WakeRelayCertificateSource {
    /// # Errors
    ///
    /// Returns an error when the HTTP client cannot be set up.
    pub fn new() -> Result<Self, WakeRelayCertificatesError> {
        let http = reqwest::Client::builder()
            .timeout(REQUEST_DURATION_MAX)
            .redirect(Policy::none())
            .no_proxy()
            .user_agent(concat!("mimux/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(WakeRelayCertificatesError::Unreachable)?;
        Ok(Self { http })
    }

    /// The certificates `relay` lists now, with the address it listens on.
    ///
    /// # Errors
    ///
    /// Returns an error when the relay does not answer in time, refuses, or answers with more or
    /// other than a certificate list.
    pub async fn fetch(
        &self,
        relay: &WakeRelayAddress,
    ) -> Result<PhoneRelayCertificates, WakeRelayCertificatesError> {
        let mut response = self
            .http
            .get(relay.certificates_url())
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(WakeRelayCertificatesError::Unreachable)?;
        if response.status() != reqwest::StatusCode::OK {
            return Err(WakeRelayCertificatesError::Status(response.status()));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(WakeRelayCertificatesError::Unreachable)?
        {
            body.extend_from_slice(&chunk);
            if body.len() > RESPONSE_BYTES_MAX {
                return Err(WakeRelayCertificatesError::TooLarge);
            }
        }
        mimux_wire::phone_relay::phone_relay_certificates_from_json(&body)
            .map_err(WakeRelayCertificatesError::Unreadable)
    }
}
