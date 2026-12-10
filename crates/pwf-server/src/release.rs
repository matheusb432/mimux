use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

use tonic::{
    Status,
    body::Body,
    codegen::{Bytes, http},
};
use tower::Service;

const VERSION: &str = pwf_wire::RELEASE;

/// Applies [`ReleaseService`] to a whole server, so health and reflection answers carry the
/// release too.
#[derive(Clone, Copy)]
pub(crate) struct ReleaseLayer;

impl<S> tower::Layer<S> for ReleaseLayer {
    type Service = ReleaseService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        ReleaseService(inner)
    }
}

/// Refuses a pwf request from a client of another release, and marks every answer with this
/// release, so clients tell an answer from a server that never answered.
#[derive(Clone)]
pub struct ReleaseService<S>(S);

impl<S> ReleaseService<S> {
    pub const fn new(service: S) -> Self {
        Self(service)
    }
}

impl<S: tonic::server::NamedService> tonic::server::NamedService for ReleaseService<S> {
    const NAME: &'static str = S::NAME;
}

impl<S> Service<http::Request<Body>> for ReleaseService<S>
where
    S: Service<http::Request<Body>, Response = http::Response<Body>>,
    S::Future: Send + 'static,
    S::Error: 'static,
{
    type Response = http::Response<Body>;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.0.poll_ready(context)
    }

    fn call(&mut self, request: http::Request<Body>) -> Self::Future {
        if request.uri().path().starts_with("/pwf.v1.")
            && request.headers().get(pwf_wire::CLIENT_VERSION_METADATA_KEY)
                != Some(&http::HeaderValue::from_static(VERSION))
        {
            let mut response = Status::failed_precondition(format!(
                "pwf-server requires client version {VERSION}. Run `mimux doctor` to find which builds differ and how to install matching ones."
            )).into_http();
            response.headers_mut().insert(
                "pwf-server-version",
                http::HeaderValue::from_static(VERSION),
            );
            return Box::pin(async { Ok(response) });
        }
        let response = self.0.call(request);
        Box::pin(async move {
            let mut response = response.await?;
            response.headers_mut().insert(
                "pwf-server-version",
                http::HeaderValue::from_static(VERSION),
            );
            Ok(response.map(|body| Body::new(VersionedTrailers(body))))
        })
    }
}

/// Stamps the trailers, where a stream's failure status travels, as the initial headers are
/// stamped, so clients can tell that status from a local transport failure.
struct VersionedTrailers(Body);

impl http_body::Body for VersionedTrailers {
    type Data = Bytes;
    type Error = Status;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, Status>>> {
        Pin::new(&mut self.0)
            .poll_frame(context)
            .map_ok(|mut frame| {
                if let Some(trailers) = frame.trailers_mut() {
                    trailers.insert(
                        "pwf-server-version",
                        http::HeaderValue::from_static(VERSION),
                    );
                }
                frame
            })
    }

    fn is_end_stream(&self) -> bool {
        self.0.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.0.size_hint()
    }
}
