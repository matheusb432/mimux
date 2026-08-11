use reqwest::header::HeaderMap;
use serde::de::DeserializeOwned;

use super::{ClientApiError, EndpointApiError};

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

    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    pub fn require_success(&self) -> Result<(), ClientApiError> {
        if self.is_success() {
            return Ok(());
        }

        Err(ClientApiError::Server {
            status: self.status,
            message: server_error_message(self.status, &self.text_lossy()),
        })
    }

    pub fn require_no_content(&self) -> Result<(), ClientApiError> {
        self.require_success()?;
        if self.status == 204 && self.body.is_empty() {
            Ok(())
        } else {
            Err(ClientApiError::InvalidResponse)
        }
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

fn server_error_message(status: u16, body: &str) -> String {
    let body = body.trim();
    if body.is_empty() {
        format!("server error ({status})")
    } else {
        body.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::ProfileName;
    use mimux_wire::CreateProfileApiError;

    use super::*;

    #[test]
    fn server_error_preserves_non_empty_body() {
        assert_eq!(
            server_error_message(409, " profile already exists \n"),
            "profile already exists"
        );
    }

    #[test]
    fn server_error_falls_back_to_status() {
        assert_eq!(server_error_message(500, " \n"), "server error (500)");
    }

    #[test]
    fn no_content_requires_an_empty_204_response() {
        assert_eq!(
            HttpResponse::new(204, HeaderMap::new(), Vec::new()).require_no_content(),
            Ok(())
        );
        assert_eq!(
            HttpResponse::new(200, HeaderMap::new(), Vec::new()).require_no_content(),
            Err(ClientApiError::InvalidResponse)
        );
        assert_eq!(
            HttpResponse::new(204, HeaderMap::new(), b"unexpected".to_vec()).require_no_content(),
            Err(ClientApiError::InvalidResponse)
        );
    }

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
