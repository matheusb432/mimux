//! Where a browser client's calls go. Every clone of a client built on one [`GatewayRoute`],
//! including those long-lived tasks captured, sends each call to the route's destination at the
//! moment it starts, so moving the route moves them all.

use std::sync::{Arc, PoisonError, RwLock};

use mimux_models::{MachineName, connections::ConnectionCredential};

/// The box a call goes to: its endpoint, what the call authorizes itself with there, and the
/// box's machine name, which an absent host in its answers names.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GatewayDestination {
    endpoint: String,
    authorization: Option<http::HeaderValue>,
    machine: Option<MachineName>,
}

impl GatewayDestination {
    /// Calls `endpoint` with `credential` as a bearer credential, marked sensitive so debug
    /// output redacts it, or with the endpoint's cookie alone without one; `machine` is absent
    /// until the box names itself.
    #[must_use]
    pub fn new(
        endpoint: String,
        credential: Option<&ConnectionCredential>,
        machine: Option<MachineName>,
    ) -> Self {
        Self {
            endpoint,
            authorization: credential.and_then(|credential| {
                let mut authorization =
                    http::HeaderValue::from_str(&format!("Bearer {}", credential.expose())).ok()?;
                authorization.set_sensitive(true);
                Some(authorization)
            }),
            machine,
        }
    }

    #[must_use]
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    #[must_use]
    pub const fn authorization(&self) -> Option<&http::HeaderValue> {
        self.authorization.as_ref()
    }

    #[must_use]
    pub const fn machine(&self) -> Option<&MachineName> {
        self.machine.as_ref()
    }
}

/// A destination every client built on the route shares and follows when it moves.
#[derive(Clone, Debug)]
pub struct GatewayRoute(Arc<RwLock<GatewayDestination>>);

impl GatewayRoute {
    #[must_use]
    pub fn new(destination: GatewayDestination) -> Self {
        Self(Arc::new(RwLock::new(destination)))
    }

    /// Where a call starting now goes.
    #[must_use]
    pub fn destination(&self) -> GatewayDestination {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Sends every call that starts from now on to `destination`.
    pub fn set(&self, destination: GatewayDestination) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = destination;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_clone_of_a_route_follows_it() {
        let tower = GatewayDestination::new("https://tower.example".to_owned(), None, None);
        let route = GatewayRoute::new(tower.clone());
        let captured = route.clone();
        let credential = ConnectionCredential::parse("1".repeat(64)).unwrap();
        let gus = GatewayDestination::new(
            "https://gus.example".to_owned(),
            Some(&credential),
            Some(MachineName::try_new("gus".to_owned()).unwrap()),
        );
        assert_eq!(captured.destination(), tower);
        route.set(gus.clone());
        assert_eq!(captured.destination(), gus);
        assert_eq!(
            gus.authorization()
                .map(|value| value.to_str().unwrap().to_owned()),
            Some(format!("Bearer {}", "1".repeat(64)))
        );
        assert!(
            gus.authorization()
                .is_some_and(http::HeaderValue::is_sensitive)
        );
    }
}
