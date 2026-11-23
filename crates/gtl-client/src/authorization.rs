//! The credential a viewer channel attaches to each request: none on mimux-server's local socket,
//! whose file permissions authorize it, and a bearer token on mimux-server's authenticated
//! listener.

use tonic::{
    Request, Status,
    metadata::{Ascii, MetadataValue},
    service::{Interceptor, interceptor::InterceptedService},
    transport::Channel,
};

#[derive(Clone, Debug, Default)]
pub struct ChannelAuthorization(Option<MetadataValue<Ascii>>);

impl ChannelAuthorization {
    /// Sends `authorization` as the `authorization` header of every request, such as
    /// `Bearer <credential>`.
    #[must_use]
    pub const fn bearer(authorization: MetadataValue<Ascii>) -> Self {
        Self(Some(authorization))
    }
}

impl Interceptor for ChannelAuthorization {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, Status> {
        if let Some(authorization) = &self.0 {
            request
                .metadata_mut()
                .insert("authorization", authorization.clone());
        }
        Ok(request)
    }
}

pub(crate) type AuthorizedChannel = InterceptedService<Channel, ChannelAuthorization>;
