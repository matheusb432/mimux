use futures_util::{
    future::{Either, select},
    pin_mut,
};
use gloo_timers::future::TimeoutFuture;
use reqwest::{Method, RequestBuilder, Url};
use serde::{Serialize, de::DeserializeOwned};
use thiserror::Error;

use super::{
    client_api_error::{ClientApiError, EndpointApiError},
    http_response::HttpResponse,
};

const REQUEST_TIMEOUT_MS: u32 = 15_000;
const UPLOAD_REQUEST_TIMEOUT_MS: u32 = 300_000;

#[derive(Clone, Debug)]
pub struct HttpClient {
    client: reqwest::Client,
    origin: Url,
}

#[derive(Debug, Error)]
pub enum HttpClientInitError {
    #[error("the client requires a browser window")]
    MissingWindow,
    #[error("the browser location did not expose its origin")]
    MissingOrigin,
    #[error("the browser origin is not a valid URL: {message}")]
    InvalidOrigin { message: String },
    #[error("the shared HTTP client could not be created: {message}")]
    ClientBuild { message: String },
}

impl HttpClient {
    pub fn from_browser() -> Result<Self, HttpClientInitError> {
        let origin = web_sys::window()
            .ok_or(HttpClientInitError::MissingWindow)?
            .location()
            .origin()
            .map_err(|_| HttpClientInitError::MissingOrigin)?;
        let origin = Url::parse(&origin).map_err(|error| HttpClientInitError::InvalidOrigin {
            message: error.to_string(),
        })?;

        Self::new(origin)
    }

    fn new(origin: Url) -> Result<Self, HttpClientInitError> {
        let client = reqwest::Client::builder().build().map_err(|error| {
            HttpClientInitError::ClientBuild {
                message: error.to_string(),
            }
        })?;

        Ok(Self { client, origin })
    }

    pub async fn get_json_with_api_error<Response, ApiError>(
        &self,
        path: &str,
    ) -> Result<Response, EndpointApiError<ApiError>>
    where
        Response: DeserializeOwned,
        ApiError: DeserializeOwned,
    {
        let request = self.request(Method::GET, path)?;
        let response = self
            .send_response(request)
            .await
            .map_err(EndpointApiError::Client)?;
        response.require_api_success()?;
        response.json().map_err(EndpointApiError::Client)
    }

    pub async fn get_response(&self, path: &str) -> Result<HttpResponse, ClientApiError> {
        self.send_response(self.request(Method::GET, path)?).await
    }

    pub async fn post_json_with_api_error<Body, ApiError>(
        &self,
        path: &str,
        body: &Body,
    ) -> Result<(), EndpointApiError<ApiError>>
    where
        Body: Serialize + ?Sized,
        ApiError: DeserializeOwned,
    {
        let request = self.request(Method::POST, path)?.json(body);
        self.send_response(request)
            .await
            .map_err(EndpointApiError::Client)?
            .require_api_no_content()
    }

    pub async fn post_multipart_json_with_api_error<Response, ApiError>(
        &self,
        path: &str,
        form: reqwest::multipart::Form,
    ) -> Result<Response, EndpointApiError<ApiError>>
    where
        Response: DeserializeOwned,
        ApiError: DeserializeOwned,
    {
        let request = self.request(Method::POST, path)?.multipart(form);
        let response = self
            .send_response_with_timeout(request, UPLOAD_REQUEST_TIMEOUT_MS)
            .await
            .map_err(EndpointApiError::Client)?;
        response.require_api_success()?;
        response.json().map_err(EndpointApiError::Client)
    }

    pub async fn patch_json_with_api_error<Body, ApiError>(
        &self,
        path: &str,
        body: &Body,
    ) -> Result<(), EndpointApiError<ApiError>>
    where
        Body: Serialize + ?Sized,
        ApiError: DeserializeOwned,
    {
        let request = self.request(Method::PATCH, path)?.json(body);
        self.send_response(request)
            .await
            .map_err(EndpointApiError::Client)?
            .require_api_no_content()
    }

    pub async fn delete_with_api_error<ApiError>(
        &self,
        path: &str,
    ) -> Result<(), EndpointApiError<ApiError>>
    where
        ApiError: DeserializeOwned,
    {
        let request = self.request(Method::DELETE, path)?;
        self.send_response(request)
            .await
            .map_err(EndpointApiError::Client)?
            .require_api_no_content()
    }

    fn request(&self, method: Method, path: &str) -> Result<RequestBuilder, ClientApiError> {
        Ok(self.client.request(method, self.request_url(path)?))
    }

    fn request_url(&self, path: &str) -> Result<Url, ClientApiError> {
        if !path.starts_with('/') {
            return Err(ClientApiError::InvalidRequest {
                path: path.to_owned(),
            });
        }
        self.origin
            .join(path)
            .map_err(|_| ClientApiError::InvalidRequest {
                path: path.to_owned(),
            })
    }

    async fn send_response(&self, request: RequestBuilder) -> Result<HttpResponse, ClientApiError> {
        self.send_response_with_timeout(request, REQUEST_TIMEOUT_MS)
            .await
    }

    async fn send_response_with_timeout(
        &self,
        request: RequestBuilder,
        timeout_ms: u32,
    ) -> Result<HttpResponse, ClientApiError> {
        let request = async {
            let response = request
                .send()
                .await
                .map_err(|error| ClientApiError::from_request(&error))?;
            let status = response.status().as_u16();
            let headers = response.headers().clone();
            let body = response
                .bytes()
                .await
                .map_err(|error| ClientApiError::from_response(&error))?
                .to_vec();

            Ok(HttpResponse::new(status, headers, body))
        };
        let timeout = TimeoutFuture::new(timeout_ms);
        pin_mut!(request, timeout);
        match select(request, timeout).await {
            Either::Left((result, _)) => result,
            Either::Right(((), _)) => Err(ClientApiError::Timeout),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> HttpClient {
        HttpClient::new(Url::parse("https://phone.example.net").unwrap()).unwrap()
    }

    #[test]
    fn request_url_resolves_against_browser_origin() {
        assert_eq!(
            client().request_url("/profiles/work%20focus").unwrap(),
            Url::parse("https://phone.example.net/profiles/work%20focus").unwrap()
        );
    }

    #[test]
    fn request_url_rejects_relative_paths() {
        assert_eq!(
            client().request_url("profiles"),
            Err(ClientApiError::InvalidRequest {
                path: "profiles".to_owned()
            })
        );
    }
}
