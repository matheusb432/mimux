use reqwest::header::HeaderMap;
use serde::de::DeserializeOwned;

use super::client_api_error::{ClientApiError, EndpointApiError};

#[derive(Clone, Debug)]
pub struct HttpResponse {
    status: u16,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl HttpResponse {
    pub(super) fn new(status: u16, headers: HeaderMap, body: Vec<u8>) -> Self {
        Self {
            status,
            headers,
            body,
        }
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    pub fn require_api_success<ApiError>(&self) -> Result<(), EndpointApiError<ApiError>>
    where
        ApiError: DeserializeOwned,
    {
        if self.is_success() {
            return Ok(());
        }

        let error = self.json().map_err(EndpointApiError::Client)?;
        Err(EndpointApiError::Api {
            status: self.status,
            error,
        })
    }

    pub fn require_api_no_content<ApiError>(&self) -> Result<(), EndpointApiError<ApiError>>
    where
        ApiError: DeserializeOwned,
    {
        self.require_api_success()?;
        if self.status == 204 && self.body.is_empty() {
            Ok(())
        } else {
            Err(ClientApiError::InvalidResponse.into())
        }
    }

    pub fn json<Response>(&self) -> Result<Response, ClientApiError>
    where
        Response: DeserializeOwned,
    {
        serde_json::from_slice(&self.body).map_err(|_| ClientApiError::InvalidResponse)
    }

    pub fn text_lossy(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::ProfileName;
    use mimux_wire::CreateProfileApiError;

    use super::*;

    #[test]
    fn typed_api_error_preserves_status_and_server_details() {
        let response = HttpResponse::new(
            409,
            HeaderMap::new(),
            br#"{"code":"already_exists","details":{"profile_name":"work"}}"#.to_vec(),
        );

        assert_eq!(
            response.require_api_success::<CreateProfileApiError>(),
            Err(EndpointApiError::Api {
                status: 409,
                error: CreateProfileApiError::AlreadyExists {
                    profile_name: ProfileName::try_new("work").unwrap(),
                },
            }),
        );
    }

    #[test]
    fn malformed_typed_api_error_is_an_invalid_response() {
        let response = HttpResponse::new(500, HeaderMap::new(), b"not json".to_vec());

        assert_eq!(
            response.require_api_success::<CreateProfileApiError>(),
            Err(EndpointApiError::Client(ClientApiError::InvalidResponse)),
        );
    }
}
