use futures_util::{
    future::{Either, select},
    pin_mut,
};
use gloo_timers::future::TimeoutFuture;
use reqwest::{Method, RequestBuilder, Url};
use serde::{Serialize, de::DeserializeOwned};

use super::{ClientApiError, HttpResponse};

const REQUEST_TIMEOUT_MS: u32 = 15_000;

#[derive(Clone, Debug)]
pub struct HttpClient {
    client: reqwest::Client,
    origin: Url,
}

impl HttpClient {
    #[must_use]
    pub fn from_browser() -> Self {
        let origin = web_sys::window()
            .expect("the CSR client requires a browser window")
            .location()
            .origin()
            .expect("the browser location must expose its origin");
        let origin = Url::parse(&origin).expect("the browser origin must be a valid URL");

        Self::new(origin)
    }

    fn new(origin: Url) -> Self {
        let client = reqwest::Client::builder()
            .build()
            .expect("the shared HTTP client configuration must be valid");

        Self { client, origin }
    }

    pub async fn get_json<Response>(&self, path: &str) -> Result<Response, ClientApiError>
    where
        Response: DeserializeOwned,
    {
        self.send_json(self.request(Method::GET, path)).await
    }

    pub async fn get_response(&self, path: &str) -> Result<HttpResponse, ClientApiError> {
        self.send_response(self.request(Method::GET, path)).await
    }

    pub async fn post_json<Body>(&self, path: &str, body: &Body) -> Result<(), ClientApiError>
    where
        Body: Serialize + ?Sized,
    {
        self.send_no_content(self.request(Method::POST, path).json(body))
            .await
    }

    pub async fn patch_json<Body>(&self, path: &str, body: &Body) -> Result<(), ClientApiError>
    where
        Body: Serialize + ?Sized,
    {
        self.send_no_content(self.request(Method::PATCH, path).json(body))
            .await
    }

    pub async fn delete(&self, path: &str) -> Result<(), ClientApiError> {
        self.send_no_content(self.request(Method::DELETE, path))
            .await
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.client.request(method, self.request_url(path))
    }

    fn request_url(&self, path: &str) -> Url {
        assert!(
            path.starts_with('/'),
            "client API paths must be same-origin absolute paths"
        );
        self.origin
            .join(path)
            .expect("an encoded client API path must form a valid URL")
    }

    async fn send_json<Response>(&self, request: RequestBuilder) -> Result<Response, ClientApiError>
    where
        Response: DeserializeOwned,
    {
        let response = self.send_response(request).await?;
        response.require_success()?;
        response.json()
    }

    async fn send_no_content(&self, request: RequestBuilder) -> Result<(), ClientApiError> {
        self.send_response(request).await?.require_no_content()
    }

    async fn send_response(&self, request: RequestBuilder) -> Result<HttpResponse, ClientApiError> {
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
        let timeout = TimeoutFuture::new(REQUEST_TIMEOUT_MS);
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
        HttpClient::new(Url::parse("https://phone.example.net").unwrap())
    }

    #[test]
    fn request_url_resolves_against_browser_origin() {
        assert_eq!(
            client().request_url("/profiles/work%20focus"),
            Url::parse("https://phone.example.net/profiles/work%20focus").unwrap()
        );
    }

    #[test]
    #[should_panic(expected = "same-origin absolute paths")]
    fn request_url_rejects_relative_paths() {
        client().request_url("profiles");
    }
}
