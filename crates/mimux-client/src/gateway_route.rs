//! Where a browser client's calls go. Every clone of a client built on one [`GatewayRoute`],
//! including those long-lived tasks captured, sends each call to the route's destination at the
//! moment it starts, so moving the route moves them all.
//!
//! The route also carries what a passcode-locked device proves it unlocked with, to whichever box
//! it leads, and tells its observer when a box refuses a call because the device is locked.

use std::{
    fmt,
    sync::{Arc, PoisonError, RwLock},
};

use mimux_models::{
    MachineName,
    connections::{ConnectionCredential, device_lock::UnlockToken},
};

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

/// Learns the endpoint of each box that refused a call because the device must unlock first.
type DeviceLockedObserver = Arc<dyn Fn(&str) + Send + Sync>;

/// A destination every client built on the route shares and follows when it moves, with the
/// unlock its calls carry wherever it leads.
#[derive(Clone)]
pub struct GatewayRoute(Arc<RouteState>);

struct RouteState {
    destination: RwLock<GatewayDestination>,
    /// The `Mimux-Unlock` value, marked sensitive so debug output redacts it.
    unlock: RwLock<Option<http::HeaderValue>>,
    device_locked: RwLock<Option<DeviceLockedObserver>>,
}

impl fmt::Debug for GatewayRoute {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GatewayRoute")
            .field("destination", &self.destination())
            .field("unlocked", &self.unlock().is_some())
            .finish_non_exhaustive()
    }
}

impl GatewayRoute {
    #[must_use]
    pub fn new(destination: GatewayDestination) -> Self {
        Self(Arc::new(RouteState {
            destination: RwLock::new(destination),
            unlock: RwLock::new(None),
            device_locked: RwLock::new(None),
        }))
    }

    /// Where a call starting now goes.
    #[must_use]
    pub fn destination(&self) -> GatewayDestination {
        self.0
            .destination
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Sends every call that starts from now on to `destination`, with the route's unlock.
    pub fn set(&self, destination: GatewayDestination) {
        *self
            .0
            .destination
            .write()
            .unwrap_or_else(PoisonError::into_inner) = destination;
    }

    /// Has every call that starts from now on prove the device unlocked with `token`, whichever
    /// box the route leads to, or prove nothing without one.
    pub fn set_unlock(&self, token: Option<&UnlockToken>) {
        let unlock = token.and_then(|token| {
            let mut value = http::HeaderValue::from_str(token.expose()).ok()?;
            value.set_sensitive(true);
            Some(value)
        });
        *self
            .0
            .unlock
            .write()
            .unwrap_or_else(PoisonError::into_inner) = unlock;
    }

    /// The `Mimux-Unlock` value a call starting now sends, if any.
    #[must_use]
    pub fn unlock(&self) -> Option<http::HeaderValue> {
        self.0
            .unlock
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Calls `observer` with the endpoint of each box that refuses a call of this route because
    /// the device must unlock first, in place of any earlier observer.
    pub fn observe_device_locked(&self, observer: impl Fn(&str) + Send + Sync + 'static) {
        *self
            .0
            .device_locked
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(observer));
    }

    /// Tells the observer that the box at `endpoint` refused a call because the device must
    /// unlock first.
    pub fn report_device_locked(&self, endpoint: &str) {
        let observer = self
            .0
            .device_locked
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(observer) = observer {
            observer(endpoint);
        }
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

    #[test]
    fn a_route_keeps_its_unlock_across_moves_and_redacts_it() {
        let route = GatewayRoute::new(GatewayDestination::new(
            "https://tower.example".to_owned(),
            None,
            None,
        ));
        assert_eq!(route.unlock(), None);
        let token = UnlockToken::parse("bm90LWEtcmVhbC10b2tlbg".to_owned()).unwrap();
        route.set_unlock(Some(&token));
        route.set(GatewayDestination::new(
            "https://gus.example".to_owned(),
            None,
            None,
        ));
        let unlock = route.unlock().unwrap();
        assert_eq!(unlock.to_str().unwrap(), "bm90LWEtcmVhbC10b2tlbg");
        assert!(unlock.is_sensitive());
        assert!(!format!("{route:?}").contains("bm90"));
        route.set_unlock(None);
        assert_eq!(route.unlock(), None);
    }

    #[test]
    fn a_route_tells_its_latest_observer_which_box_refused_a_locked_device() {
        let route = GatewayRoute::new(GatewayDestination::new(
            "https://tower.example".to_owned(),
            None,
            None,
        ));
        route.report_device_locked("https://unobserved.example");
        let first = Arc::new(RwLock::new(Vec::<String>::new()));
        let latest = Arc::new(RwLock::new(Vec::<String>::new()));
        let seen = Arc::clone(&first);
        route
            .observe_device_locked(move |endpoint| seen.write().unwrap().push(endpoint.to_owned()));
        let seen = Arc::clone(&latest);
        route.clone().observe_device_locked(move |endpoint| {
            seen.write().unwrap().push(endpoint.to_owned());
        });
        route.report_device_locked("https://tower.example");
        assert!(first.read().unwrap().is_empty());
        assert_eq!(*latest.read().unwrap(), ["https://tower.example"]);
    }
}
