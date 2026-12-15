//! Enforces each browser request's `grpc-timeout`. The fetch transport ignores the deadline that
//! [`crate::request`] sends, and Mimux's server does not enforce it either, so without this a
//! request on a dead mobile link waits until the browser gives up. Native clients need no layer:
//! tonic's channel already ends a request that gets no answer by its deadline.
//!
//! A fetch that has not received its whole answer by its deadline aborts and fails with
//! `DEADLINE_EXCEEDED`. A request without a deadline is left unbounded.
//!
//! The same transport carries the route's unlock and reports a refusal because the device is
//! locked, which a server sends in the answer's headers since it refuses before any handler runs.

use std::time::Duration;

const GRPC_TIMEOUT_HEADER: &str = "grpc-timeout";
/// The gRPC protocol allows at most eight digits before the unit.
const GRPC_TIMEOUT_DIGITS_MAX: usize = 8;

/// Reads the deadline gRPC carries as one to eight digits and a unit: `H`, `M`, `S`, `m`
/// (milliseconds), `u` (microseconds), or `n` (nanoseconds).
fn grpc_timeout(headers: &tonic::codegen::http::HeaderMap) -> Option<Duration> {
    let value = headers.get(GRPC_TIMEOUT_HEADER)?.to_str().ok()?;
    let digits = value.get(..value.len().checked_sub(1)?)?;
    if digits.is_empty()
        || digits.len() > GRPC_TIMEOUT_DIGITS_MAX
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let amount: u64 = digits.parse().ok()?;
    match value.get(digits.len()..)? {
        "H" => Some(Duration::from_secs(amount * 60 * 60)),
        "M" => Some(Duration::from_secs(amount * 60)),
        "S" => Some(Duration::from_secs(amount)),
        "m" => Some(Duration::from_millis(amount)),
        "u" => Some(Duration::from_micros(amount)),
        "n" => Some(Duration::from_nanos(amount)),
        _ => None,
    }
}

/// Whether an answer's headers carry a refusal because the device must unlock first.
fn refuses_locked_device(headers: &tonic::codegen::http::HeaderMap) -> bool {
    tonic::Status::from_header_map(headers)
        .is_some_and(|status| crate::RpcError::from_status(&status).is_device_locked())
}

#[cfg(all(target_arch = "wasm32", feature = "grpc-web"))]
pub use browser::Deadlines;

#[cfg(all(target_arch = "wasm32", feature = "grpc-web"))]
mod browser {
    use std::{
        future::Future,
        pin::Pin,
        task::{Context, Poll},
    };

    use tonic::codegen::{Service, http};
    use tonic_web_wasm_client::{Client, Error, ResponseBody, options::FetchOptions};

    use super::{grpc_timeout, refuses_locked_device};
    use crate::gateway_route::GatewayRoute;

    /// A browser transport whose fetches abort at their `grpc-timeout`, including while their
    /// answer's body arrives; the fetch transport reports the abort as `DEADLINE_EXCEEDED`. Each
    /// fetch goes to its route's destination as it starts, with the destination's authorization
    /// and the route's unlock, and the route hears of a refusal because the device is locked.
    #[derive(Clone, Debug)]
    pub struct Deadlines {
        route: GatewayRoute,
        options: FetchOptions,
    }

    impl Deadlines {
        pub const fn new(route: GatewayRoute, options: FetchOptions) -> Self {
            Self { route, options }
        }
    }

    impl Service<http::Request<tonic::body::Body>> for Deadlines {
        type Response = http::Response<ResponseBody>;
        type Error = Error;
        type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Error>>>>;

        fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Error>> {
            Poll::Ready(Ok(()))
        }

        fn call(&mut self, mut request: http::Request<tonic::body::Body>) -> Self::Future {
            let destination = self.route.destination();
            let endpoint = match destination.browser_endpoint() {
                Ok(endpoint) => endpoint.to_owned(),
                Err(status) => return Box::pin(async move { Err(status.into()) }),
            };
            if let Some(authorization) = destination.authorization() {
                request
                    .headers_mut()
                    .insert(http::header::AUTHORIZATION, authorization.clone());
            }
            if let Some(unlock) = self.route.unlock() {
                request.headers_mut().insert(
                    http::HeaderName::from_static(mimux_wire::device_lock::UNLOCK_HEADER),
                    unlock,
                );
            }
            let options = match grpc_timeout(request.headers()) {
                Some(timeout) => self.options.clone().timeout(timeout),
                None => self.options.clone(),
            };
            let response = Client::new_with_options(endpoint.clone(), options).call(request);
            let route = self.route.clone();
            Box::pin(async move {
                let response = response.await;
                report_locked_refusal(&route, &endpoint, &response);
                response
            })
        }
    }

    /// Tells `route` when the box at `endpoint` refused a call because the device must unlock
    /// first.
    fn report_locked_refusal<B, E>(
        route: &GatewayRoute,
        endpoint: &str,
        response: &Result<http::Response<B>, E>,
    ) {
        if let Ok(answer) = response
            && refuses_locked_device(answer.headers())
        {
            route.report_device_locked(endpoint);
        }
    }
}

#[cfg(test)]
mod tests {
    use tonic::codegen::http::HeaderMap;

    use super::*;

    fn timeout(value: &str) -> Option<Duration> {
        let mut headers = HeaderMap::new();
        headers.insert(GRPC_TIMEOUT_HEADER, value.parse().unwrap());
        grpc_timeout(&headers)
    }

    #[test]
    fn deadlines_read_every_grpc_unit_and_refuse_malformed_values() {
        assert_eq!(timeout("2H"), Some(Duration::from_hours(2)));
        assert_eq!(timeout("3M"), Some(Duration::from_mins(3)));
        assert_eq!(timeout("15S"), Some(Duration::from_secs(15)));
        assert_eq!(timeout("15000m"), Some(Duration::from_secs(15)));
        assert_eq!(
            timeout("99999999u"),
            Some(Duration::from_micros(99_999_999))
        );
        assert_eq!(timeout("7n"), Some(Duration::from_nanos(7)));
        for malformed in ["", "S", "15", "15s", "123456789S", "-1S", "1.5S", " 1S"] {
            assert_eq!(timeout(malformed), None, "{malformed:?}");
        }
        assert_eq!(grpc_timeout(&HeaderMap::new()), None);
    }

    #[test]
    fn only_a_refusal_because_the_device_is_locked_reports_one() {
        use mimux_wire::pb::{ErrorDetail, ErrorReason};
        use prost::Message as _;

        let headers_of = |reason: ErrorReason| {
            let detail = ErrorDetail {
                reason: reason.into(),
                ..ErrorDetail::default()
            };
            let mut headers = HeaderMap::new();
            tonic::Status::with_details(
                tonic::Code::PermissionDenied,
                "refused",
                detail.encode_to_vec().into(),
            )
            .add_header(&mut headers)
            .unwrap();
            headers
        };
        assert!(refuses_locked_device(&headers_of(
            ErrorReason::DeviceLocked
        )));
        assert!(!refuses_locked_device(&headers_of(
            ErrorReason::AccessDenied
        )));
        assert!(!refuses_locked_device(&HeaderMap::new()));
    }

    #[test]
    fn deadlines_read_back_what_tonic_sends() {
        for deadline in [
            Duration::from_millis(250),
            Duration::from_secs(15),
            Duration::from_mins(26),
            Duration::from_hours(1),
        ] {
            let mut request = tonic::Request::new(());
            request.set_timeout(deadline);
            let headers = request.metadata().clone().into_headers();
            assert_eq!(grpc_timeout(&headers), Some(deadline));
        }
    }
}
