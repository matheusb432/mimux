use reqwest::header::HeaderMap;
use serde::de::DeserializeOwned;

use super::ClientApiError;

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
}
