//! The phone's wakes of hosts: it asks the box the app calls to send a host's wake packet, then
//! follows that box's listing of the host under [the shared wake progress](RemoteHostWakeProgress),
//! asking it to try the hosts every [`REMOTE_HOST_WAKE_CHECK_INTERVAL`], until the host answers,
//! when its tabs reattach on their own, or the wait ends.

use std::collections::BTreeMap;

use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use mimux_client::{MimuxClient, request};
use mimux_models::{
    REMOTE_HOST_WAKE_CHECK_INTERVAL, RemoteHost, RemoteHostSessions, RemoteHostTime,
    RemoteHostWake, RemoteHostWakeProgress, RemoteHostWakeRefusal,
    connections::{ConnectionOrigin, WorkspaceGateway},
};
use mimux_wire::pb;
use num_traits::ToPrimitive as _;

use super::{gateway::Gateway, workspace_boxes::BoxReachability};
use crate::{
    shared::{error::log_error, grpc::RequestError, wall_clock},
    views::terminal::available_terminal_sessions::AvailableTerminalSessionsContext,
};

/// One wake the app asked for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct HostWake {
    pub(crate) host: RemoteHost,
    pub(crate) progress: RemoteHostWakeProgress,
    /// The box asked to send the wake packet, as the app names it.
    pub(crate) sender: String,
}

/// The wakes the app asked for, at most one per host, and the device's clock as their waits
/// last read it.
#[derive(Clone, Copy)]
pub(crate) struct HostWakes {
    wakes: RwSignal<Vec<HostWake>>,
    now: RwSignal<RemoteHostTime>,
    /// The hosts as the box the app calls last listed them.
    hosts: StoredValue<Vec<RemoteHostSessions>>,
    client: StoredValue<MimuxClient>,
    gateway: Gateway,
}

/// Each wake in `wakes` once the box the app calls lists its host as `hosts` says at `now`, without
/// the wakes whose outcome no longer describes their host.
fn followed_wakes(
    wakes: &[HostWake],
    hosts: &[RemoteHostSessions],
    now: RemoteHostTime,
) -> Vec<HostWake> {
    wakes
        .iter()
        .filter_map(|wake| {
            let listed = hosts.iter().find(|listed| listed.host == wake.host);
            Some(HostWake {
                progress: wake.progress.follow(listed, now)?,
                ..wake.clone()
            })
        })
        .collect()
}

/// The refusal a failed `WakeRemoteHost` names, when it names one.
fn wake_refusal(error: &RequestError) -> Option<RemoteHostWakeRefusal> {
    let reason = pb::ErrorReason::try_from(error.api_detail()?.reason).ok()?;
    RemoteHostWakeRefusal::try_from(reason).ok()
}

/// Another box than `in_use` that answers and whose last authentication answer lists `host` as a
/// box it can wake now, as Connections can move the app to.
pub(crate) fn box_that_can_wake(
    host: &RemoteHost,
    in_use: &ConnectionOrigin,
    reachability: &BTreeMap<ConnectionOrigin, BoxReachability>,
    peers_by_box: &[(ConnectionOrigin, Vec<WorkspaceGateway>)],
) -> Option<ConnectionOrigin> {
    peers_by_box
        .iter()
        .filter(|(origin, _)| {
            origin != in_use && reachability.get(origin) == Some(&BoxReachability::Answering)
        })
        .find(|(_, peers)| {
            peers.iter().any(|peer| {
                peer.machine.as_ref() == host.as_ref() && peer.wake == RemoteHostWake::Ready
            })
        })
        .map(|(origin, _)| origin.clone())
}

impl HostWakes {
    /// Provides the wakes, following the listings of the box the app calls. Call after the
    /// available sessions are provided.
    pub(crate) fn provide() {
        let available = expect_context::<AvailableTerminalSessionsContext>();
        let wakes = Self {
            wakes: RwSignal::new(Vec::new()),
            now: RwSignal::new(RemoteHostTime::from_unix_millis(wall_clock::now_unix_ms())),
            hosts: StoredValue::new(Vec::new()),
            client: StoredValue::new(expect_context::<MimuxClient>()),
            gateway: expect_context::<Gateway>(),
        };
        Effect::new(move |_| {
            let hosts = available.remote_hosts();
            wakes.follow(
                &hosts,
                RemoteHostTime::from_unix_millis(wall_clock::now_unix_ms()),
            );
            wakes.hosts.set_value(hosts);
        });
        provide_context(wakes);
    }

    /// The wake of `host` the app asked for, while its outcome still describes the host.
    pub(crate) fn get_by_host(self, host: &RemoteHost) -> Option<HostWake> {
        self.wakes
            .with(|wakes| wakes.iter().find(|wake| &wake.host == host).cloned())
    }

    /// The device's clock as the waits last read it.
    pub(crate) fn now(self) -> RemoteHostTime {
        self.now.get()
    }

    fn follow(self, hosts: &[RemoteHostSessions], now: RemoteHostTime) {
        let followed = self
            .wakes
            .try_with_untracked(|wakes| followed_wakes(wakes, hosts, now));
        if let Some(followed) = followed
            && self.wakes.try_with_untracked(|wakes| *wakes != followed) == Some(true)
        {
            self.wakes.try_set(followed);
        }
        self.now.try_set(now);
    }

    fn update_progress(
        self,
        host: &RemoteHost,
        update: impl FnOnce(RemoteHostWakeProgress) -> RemoteHostWakeProgress,
    ) {
        self.wakes.try_update(|wakes| {
            if let Some(wake) = wakes.iter_mut().find(|wake| &wake.host == host) {
                wake.progress = update(wake.progress);
            }
        });
    }

    /// Asks the box the app calls to send `host`'s wake packet, unless a wake of it is under way,
    /// then waits for the host.
    pub(crate) fn wake(self, host: RemoteHost) {
        let pending = self.wakes.with_untracked(|wakes| {
            wakes
                .iter()
                .any(|wake| wake.host == host && wake.progress.is_pending())
        });
        if pending {
            return;
        }
        let sender = self.gateway.name_untracked();
        self.wakes.update(|wakes| {
            wakes.retain(|wake| wake.host != host);
            wakes.push(HostWake {
                host: host.clone(),
                progress: RemoteHostWakeProgress::Sending,
                sender,
            });
        });
        let client = self.client.get_value();
        spawn_local(self.send(client, host));
    }

    /// Asks the box `client` calls to send `host`'s wake packet, then waits for the host once it
    /// sent it.
    async fn send(self, client: MimuxClient, host: RemoteHost) {
        let result = client
            .terminal_sessions()
            .wake_remote_host(request(pb::WakeRemoteHostRequest {
                host: host.to_string(),
            }))
            .await;
        let error = match result {
            Ok(_) => {
                let now = RemoteHostTime::from_unix_millis(wall_clock::now_unix_ms());
                self.update_progress(&host, |progress| progress.sent(now));
                return self.wait_for(&client, &host).await;
            }
            Err(status) => RequestError::from(status),
        };
        if let Some(refusal) = wake_refusal(&error) {
            self.update_progress(&host, |progress| progress.refused(refusal));
        } else {
            log_error("waking a host failed", error);
            self.update_progress(&host, RemoteHostWakeProgress::failed);
        }
    }

    /// Whether the wake of `host` waits for it to answer.
    fn waits_for(self, host: &RemoteHost) -> bool {
        let waiting = |wake: &HostWake| {
            &wake.host == host && matches!(wake.progress, RemoteHostWakeProgress::Waiting { .. })
        };
        self.wakes
            .try_with_untracked(|wakes| wakes.iter().any(waiting))
            .unwrap_or_default()
    }

    /// Asks the box the app calls to try the hosts every [`REMOTE_HOST_WAKE_CHECK_INTERVAL`]
    /// while the wake of `host` waits, which the shared progress ends at its time limit.
    async fn wait_for(self, client: &MimuxClient, host: &RemoteHost) {
        let interval_ms = REMOTE_HOST_WAKE_CHECK_INTERVAL
            .as_millis()
            .to_u32()
            .unwrap_or(u32::MAX);
        while self.waits_for(host) {
            TimeoutFuture::new(interval_ms).await;
            ask_to_try_hosts(client).await;
            let Some(hosts) = self.hosts.try_get_value() else {
                return;
            };
            self.follow(
                &hosts,
                RemoteHostTime::from_unix_millis(wall_clock::now_unix_ms()),
            );
        }
    }
}

/// Asks the box `client` calls to try the hosts again; a failure only delays the next listing.
async fn ask_to_try_hosts(client: &MimuxClient) {
    if let Err(error) = client
        .terminal_sessions()
        .refresh_remote_hosts(request(pb::RefreshRemoteHostsRequest {}))
        .await
    {
        log_error(
            "asking the box to try a host it woke failed",
            RequestError::from(error),
        );
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        MachineName, RemoteHostConnection, RemoteHostListing, RemoteHostUnavailableCause,
        connections::HttpsConnectionOrigin,
    };

    use super::*;

    fn host(name: &str) -> RemoteHost {
        RemoteHost::try_new(name.to_owned()).unwrap()
    }

    fn origin(name: &str) -> ConnectionOrigin {
        ConnectionOrigin::parse(&format!("https://{name}.example.ts.net")).unwrap()
    }

    fn peer(name: &str, wake: RemoteHostWake) -> WorkspaceGateway {
        WorkspaceGateway {
            machine: MachineName::try_new(name.to_owned()).unwrap(),
            origin: Some(HttpsConnectionOrigin::try_from(origin(name)).unwrap()),
            wake,
        }
    }

    #[test]
    fn a_box_that_can_wake_answers_lists_the_host_ready_and_is_not_the_one_in_use() {
        let ready = RemoteHostWake::Ready;
        let away = RemoteHostWake::Refused(RemoteHostWakeRefusal::OtherNetwork);
        let peers = [
            (origin("gus"), vec![peer("tower", away)]),
            (origin("lab"), vec![peer("tower", ready)]),
            (origin("attic"), vec![peer("tower", ready)]),
        ];
        let reachability = BTreeMap::from([
            (origin("gus"), BoxReachability::Answering),
            (origin("lab"), BoxReachability::Silent),
            (origin("attic"), BoxReachability::Answering),
        ]);
        assert_eq!(
            box_that_can_wake(&host("tower"), &origin("gus"), &reachability, &peers),
            Some(origin("attic"))
        );
        assert_eq!(
            box_that_can_wake(&host("tower"), &origin("attic"), &reachability, &peers),
            None,
            "the box in use says for itself what it can do"
        );
        assert_eq!(
            box_that_can_wake(&host("notebook"), &origin("gus"), &reachability, &peers),
            None
        );
    }

    #[test]
    fn wakes_follow_their_hosts_listing_and_leave_once_their_outcome_is_stale() {
        let listed = |name: &str, listing| RemoteHostSessions {
            host: host(name),
            listing,
            connection: RemoteHostConnection::default(),
            wake: RemoteHostWake::Ready,
            wakeable_hosts: Vec::new(),
        };
        let wake = |name: &str, progress| HostWake {
            host: host(name),
            progress,
            sender: "gus".to_owned(),
        };
        let sent_at = RemoteHostTime::from_unix_millis(1_000);
        let hosts = [
            listed("tower", RemoteHostListing::Running(Vec::new())),
            listed(
                "lab",
                RemoteHostListing::Unreachable {
                    reason: "timed out".to_owned(),
                    cause: RemoteHostUnavailableCause::AsleepOrOff,
                    last_known_sessions: Vec::new(),
                },
            ),
        ];
        assert_eq!(
            followed_wakes(
                &[
                    wake("tower", RemoteHostWakeProgress::Waiting { sent_at }),
                    wake("lab", RemoteHostWakeProgress::Waiting { sent_at }),
                    wake("notebook", RemoteHostWakeProgress::TimedOut),
                ],
                &hosts,
                RemoteHostTime::from_unix_millis(2_000),
            ),
            [
                wake("tower", RemoteHostWakeProgress::Answered),
                wake("lab", RemoteHostWakeProgress::Waiting { sent_at }),
                wake("notebook", RemoteHostWakeProgress::TimedOut),
            ]
        );
        assert_eq!(
            followed_wakes(
                &[wake("tower", RemoteHostWakeProgress::Failed)],
                &hosts,
                RemoteHostTime::from_unix_millis(2_000),
            ),
            Vec::<HostWake>::new(),
            "an answering host leaves no failed wake behind"
        );
    }
}
