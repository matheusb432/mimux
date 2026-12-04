//! The window's wakes of hosts: what it offers for waking a host it shows as unavailable, under
//! [the shared wake progress](RemoteHostWakeProgress), from the wakes the desktop task runs and
//! publishes.

use mimux_models::{
    RemoteHost, RemoteHostSessions, RemoteHostTime, RemoteHostWake, RemoteHostWakeProgress,
    RemoteHostWakeRefusal, remote_host_waker,
};

use super::{
    ShellEvent, WindowShell,
    agents::current_agent_time,
    status_card::{host_wake_refusal_status, host_wake_status},
    tabs::NativeTabId,
};

/// A wake the window asked for, as the desktop task last published it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HostWake {
    pub host: RemoteHost,
    pub progress: RemoteHostWakeProgress,
}

/// What the window offers for a host it shows as unavailable.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HostWakeOffer {
    /// Wake wakes the host; `last` says how the last wake went, if one did.
    Wake { last: Option<String> },
    /// A wake runs, as this says.
    Waking(String),
    /// This computer's Mimux cannot wake the host, as this says.
    Refused(String),
}

impl HostWakeOffer {
    /// What the window says beside the action, if anything.
    #[must_use]
    pub fn status(&self) -> Option<&str> {
        match self {
            Self::Wake { last } => last.as_deref(),
            Self::Waking(status) | Self::Refused(status) => Some(status),
        }
    }
}

/// What the window offers for `listed`'s host with `wake`, the wake it asked for, at `now`: a
/// wake under way says how it goes, a host the server can wake offers Wake, and one it cannot
/// says why, naming `waker`, another host that can, except one without a wake target, which says
/// nothing.
fn host_wake_offer(
    listed: &RemoteHostSessions,
    waker: Option<&RemoteHost>,
    wake: Option<&HostWake>,
    now: RemoteHostTime,
) -> Option<HostWakeOffer> {
    let status = wake.map(|wake| host_wake_status(&listed.host, waker, wake.progress, now));
    if wake.is_some_and(|wake| wake.progress.is_pending()) {
        return status.map(HostWakeOffer::Waking);
    }
    match listed.wake_offer()? {
        RemoteHostWake::Ready => Some(HostWakeOffer::Wake { last: status }),
        RemoteHostWake::Refused(refusal) => status
            .or_else(|| {
                (refusal != RemoteHostWakeRefusal::Unconfigured)
                    .then(|| host_wake_refusal_status(&listed.host, waker, refusal))
            })
            .map(HostWakeOffer::Refused),
    }
}

fn wake_now() -> RemoteHostTime {
    RemoteHostTime::from_unix_millis(current_agent_time().unix_micros().div_euclid(1_000))
}

impl WindowShell {
    pub(super) fn observe_host_wakes(&mut self, wakes: Vec<HostWake>) {
        self.host_wakes = wakes;
    }

    /// What the window offers for waking `host`; none in a window whose desktop wakes no host.
    #[must_use]
    pub fn host_wake_offer(&self, host: &RemoteHost) -> Option<HostWakeOffer> {
        if !self.capabilities.host_wakes {
            return None;
        }
        let remote_hosts = &self.catalog.as_ref()?.remote_hosts;
        let listed = remote_hosts.iter().find(|listed| &listed.host == host)?;
        let wake = self.host_wakes.iter().find(|wake| &wake.host == host);
        host_wake_offer(
            listed,
            remote_host_waker(remote_hosts, host),
            wake,
            wake_now(),
        )
    }

    /// The host of tab `id` and what its card offers for waking it.
    #[must_use]
    pub fn tab_host_wake_offer(&self, id: NativeTabId) -> Option<(RemoteHost, HostWakeOffer)> {
        let host = self.tabs.session(id)?.session().host()?.clone();
        let offer = self.host_wake_offer(&host)?;
        Some((host, offer))
    }

    /// What the Hosts page offers for waking each configured host.
    pub(super) fn host_wake_offers(&self) -> Vec<(RemoteHost, HostWakeOffer)> {
        self.catalog.as_ref().map_or_default(|catalog| {
            catalog
                .remote_hosts
                .iter()
                .filter_map(|listed| {
                    Some((listed.host.clone(), self.host_wake_offer(&listed.host)?))
                })
                .collect()
        })
    }

    /// Asks the desktop to wake `host` while the window offers it.
    pub fn wake_host(&mut self, host: RemoteHost) {
        if matches!(
            self.host_wake_offer(&host),
            Some(HostWakeOffer::Wake { .. })
        ) {
            self.send(ShellEvent::WakeHost(host));
        }
    }

    /// Asks the desktop to wake the host of tab `id` while its card offers it.
    pub fn wake_tab_host(&mut self, id: NativeTabId) {
        if let Some(host) = self
            .tabs
            .session(id)
            .and_then(|tab| tab.session().host())
            .cloned()
        {
            self.wake_host(host);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::{RemoteHostConnection, RemoteHostListing, RemoteHostUnavailableCause};

    use super::*;

    fn tower(listing: RemoteHostListing, wake: RemoteHostWake) -> RemoteHostSessions {
        RemoteHostSessions {
            host: RemoteHost::try_new("tower".to_owned()).unwrap(),
            listing,
            connection: RemoteHostConnection::default(),
            wake,
            wakeable_hosts: Vec::new(),
        }
    }

    fn asleep() -> RemoteHostListing {
        RemoteHostListing::Unreachable {
            reason: "ssh: connect to host tower port 22: Connection timed out".to_owned(),
            cause: RemoteHostUnavailableCause::AsleepOrOff,
            last_known_sessions: Vec::new(),
        }
    }

    fn at(seconds: i64) -> RemoteHostTime {
        RemoteHostTime::from_unix_millis(seconds * 1_000)
    }

    #[test]
    fn a_wake_under_way_says_how_it_goes_and_a_settled_one_offers_wake_again() {
        let listed = tower(asleep(), RemoteHostWake::Ready);
        let wake = |progress| HostWake {
            host: listed.host.clone(),
            progress,
        };
        assert_eq!(
            host_wake_offer(&listed, None, None, at(0)),
            Some(HostWakeOffer::Wake { last: None })
        );
        assert_eq!(
            host_wake_offer(
                &listed,
                None,
                Some(&wake(RemoteHostWakeProgress::Waiting { sent_at: at(0) })),
                at(10)
            ),
            Some(HostWakeOffer::Waking(
                "Waking tower… usually about 30 s".to_owned()
            ))
        );
        assert_eq!(
            host_wake_offer(
                &listed,
                None,
                Some(&wake(RemoteHostWakeProgress::Waiting { sent_at: at(0) })),
                at(45)
            ),
            Some(HostWakeOffer::Waking(
                "Still waking tower… it can take up to 3 minutes".to_owned()
            ))
        );
        assert_eq!(
            host_wake_offer(
                &listed,
                None,
                Some(&wake(RemoteHostWakeProgress::TimedOut)),
                at(200)
            ),
            Some(HostWakeOffer::Wake {
                last: Some(
                    "tower didn't answer within 3 minutes. Check that its network cable is \
                     plugged in and that Wake-on-LAN is on."
                        .to_owned()
                )
            })
        );
    }

    #[test]
    fn a_host_this_computer_cannot_wake_says_why_unless_it_has_no_wake_target() {
        let other_network = RemoteHostWake::Refused(RemoteHostWakeRefusal::OtherNetwork);
        assert_eq!(
            host_wake_offer(&tower(asleep(), other_network), None, None, at(0)),
            Some(HostWakeOffer::Refused(
                "This computer isn't on tower's home network, so it can't wake it.".to_owned()
            ))
        );
        let nas = RemoteHost::try_new("nas".to_owned()).unwrap();
        assert_eq!(
            host_wake_offer(
                &tower(asleep(), other_network),
                Some(&nas),
                Some(&HostWake {
                    host: RemoteHost::try_new("tower".to_owned()).unwrap(),
                    progress: RemoteHostWakeProgress::Refused(RemoteHostWakeRefusal::OtherNetwork),
                }),
                at(0)
            ),
            Some(HostWakeOffer::Refused(
                "This computer isn't on tower's home network, but nas is, so nas can wake it."
                    .to_owned()
            )),
            "names another host that answers and can wake tower, also after a refused wake"
        );
        let unconfigured = RemoteHostWake::Refused(RemoteHostWakeRefusal::Unconfigured);
        assert_eq!(
            host_wake_offer(&tower(asleep(), unconfigured), None, None, at(0)),
            None
        );
        assert_eq!(
            host_wake_offer(
                &tower(
                    RemoteHostListing::Unreachable {
                        reason: "mimux: the server is not running".to_owned(),
                        cause: RemoteHostUnavailableCause::MimuxNotAnswering,
                        last_known_sessions: Vec::new(),
                    },
                    RemoteHostWake::Ready
                ),
                None,
                None,
                at(0)
            ),
            None,
            "a host that is on with its Mimux stopped needs no wake"
        );
        assert_eq!(
            host_wake_offer(
                &tower(
                    RemoteHostListing::Running(Vec::new()),
                    RemoteHostWake::Ready
                ),
                None,
                None,
                at(0)
            ),
            None
        );
    }
}
