//! A window's wakes of hosts, which its desktop or quake task runs: each asks the server to send
//! the host's wake packet, then follows the catalog's listing of the host under [the shared wake
//! progress](RemoteHostWakeProgress), while the task asks the server to try the hosts every
//! [`REMOTE_HOST_WAKE_CHECK_INTERVAL`].

use mimux_application::ghostty::ports::{DesktopClient as _, DesktopWakeError};
use mimux_models::{
    REMOTE_HOST_WAKE_CHECK_INTERVAL, RemoteHost, RemoteHostSessions, RemoteHostTime,
    RemoteHostWakeProgress,
};

use super::{client::RpcDesktopClient, renderer::ShellRenderer};
use crate::window_shell::{ShellCommand, host_wake::HostWake};

/// The wakes the window asked for, at most one per host.
#[derive(Debug, Default)]
pub(crate) struct DesktopHostWakes(Vec<HostWake>);

impl DesktopHostWakes {
    /// Starts waking `host`, unless a wake of it is under way; returns whether it started.
    pub(crate) fn start(&mut self, host: &RemoteHost) -> bool {
        if self
            .0
            .iter()
            .any(|wake| &wake.host == host && wake.progress.is_pending())
        {
            return false;
        }
        self.0.retain(|wake| &wake.host != host);
        self.0.push(HostWake {
            host: host.clone(),
            progress: RemoteHostWakeProgress::Sending,
        });
        true
    }

    /// Records how the server answered the request to wake `host` at `now`.
    pub(crate) fn answered(
        &mut self,
        host: &RemoteHost,
        answer: &Result<(), DesktopWakeError>,
        now: RemoteHostTime,
    ) {
        if let Some(wake) = self.0.iter_mut().find(|wake| &wake.host == host) {
            wake.progress = match answer {
                Ok(()) => wake.progress.sent(now),
                Err(DesktopWakeError::Refused(refusal)) => wake.progress.refused(*refusal),
                Err(DesktopWakeError::Failed(_)) => wake.progress.failed(),
            };
        }
    }

    /// Follows the hosts as `remote_hosts` lists them at `now`, without the wakes whose outcome
    /// no longer describes their host.
    pub(crate) fn follow(&mut self, remote_hosts: &[RemoteHostSessions], now: RemoteHostTime) {
        self.0 = self
            .0
            .iter()
            .filter_map(|wake| {
                let listed = remote_hosts.iter().find(|listed| listed.host == wake.host);
                Some(HostWake {
                    host: wake.host.clone(),
                    progress: wake.progress.follow(listed, now)?,
                })
            })
            .collect();
    }

    /// Whether a wake waits for its host, so the server should be asked to try the hosts.
    pub(crate) fn waiting(&self) -> bool {
        self.0
            .iter()
            .any(|wake| matches!(wake.progress, RemoteHostWakeProgress::Waiting { .. }))
    }

    pub(crate) const fn wakes(&self) -> &Vec<HostWake> {
        &self.0
    }

    /// Asks the server through `client` to send `host`'s wake packet for the window, which hears
    /// how it goes from the published wakes.
    pub(crate) async fn wake(
        &mut self,
        host: RemoteHost,
        client: &RpcDesktopClient,
        renderer: &ShellRenderer,
    ) {
        if !self.start(&host) {
            return;
        }
        renderer
            .notify(ShellCommand::HostWakes(self.0.clone()))
            .await;
        let answer = client.wake_remote_host(&host).await;
        if let Err(error) = &answer {
            tracing::info!(
                host = %host,
                error = format!("{error:#}"),
                "the server did not send a wake packet"
            );
        }
        self.answered(&host, &answer, wake_now());
    }

    /// Asks the server through `client` to try the hosts again while a wake waits, so a host that
    /// woke is listed within seconds, and has the window say again how long the wake has taken.
    pub(crate) async fn check(
        &self,
        client: &RpcDesktopClient,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let refreshed = client.refresh_remote_hosts().await;
        renderer
            .notify(ShellCommand::HostWakes(self.0.clone()))
            .await;
        refreshed
    }
}

/// The time the wakes follow.
pub(crate) fn wake_now() -> RemoteHostTime {
    RemoteHostTime::from_unix_millis(
        crate::window_shell::agents::current_agent_time()
            .unix_micros()
            .div_euclid(1_000),
    )
}

/// Ticks every [`REMOTE_HOST_WAKE_CHECK_INTERVAL`]; the desktop asks the server to try the hosts
/// on each tick while a wake waits.
pub(crate) fn wake_check_timer() -> tokio::time::Interval {
    let start = tokio::time::Instant::now() + REMOTE_HOST_WAKE_CHECK_INTERVAL;
    let mut timer = tokio::time::interval_at(start, REMOTE_HOST_WAKE_CHECK_INTERVAL);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    timer
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::{
        RemoteHostConnection, RemoteHostListing, RemoteHostWake, RemoteHostWakeRefusal,
    };

    use super::*;

    fn host() -> RemoteHost {
        RemoteHost::try_new("tower".to_owned()).unwrap()
    }

    fn listed(listing: RemoteHostListing) -> RemoteHostSessions {
        RemoteHostSessions {
            host: host(),
            listing,
            connection: RemoteHostConnection::default(),
            wake: RemoteHostWake::Ready,
            wakeable_hosts: Vec::new(),
        }
    }

    fn at(seconds: i64) -> RemoteHostTime {
        RemoteHostTime::from_unix_millis(seconds * 1_000)
    }

    #[test]
    fn a_wake_waits_once_sent_until_its_host_is_listed_answering_and_starts_once_at_a_time() {
        let mut wakes = DesktopHostWakes::default();
        assert!(wakes.start(&host()));
        assert!(
            !wakes.start(&host()),
            "a wake under way is not asked for again"
        );
        assert!(
            !wakes.waiting(),
            "nothing to check before the server sent the packet"
        );
        wakes.answered(&host(), &Ok(()), at(1));
        assert!(wakes.waiting());
        let asleep = listed(RemoteHostListing::Unreachable {
            reason: "ssh: connect to host tower port 22: Connection timed out".to_owned(),
            cause: mimux_models::RemoteHostUnavailableCause::AsleepOrOff,
            last_known_sessions: Vec::new(),
        });
        wakes.follow(std::slice::from_ref(&asleep), at(20));
        assert!(wakes.waiting());
        wakes.follow(&[listed(RemoteHostListing::Running(Vec::new()))], at(25));
        assert_eq!(wakes.wakes()[0].progress, RemoteHostWakeProgress::Answered);
        assert!(!wakes.waiting());
        assert!(
            wakes.start(&host()),
            "a settled wake can be asked for again"
        );
    }

    #[test]
    fn a_refused_wake_keeps_the_refusal_and_waits_for_nothing() {
        let mut wakes = DesktopHostWakes::default();
        wakes.start(&host());
        wakes.answered(
            &host(),
            &Err(DesktopWakeError::Refused(
                RemoteHostWakeRefusal::OtherNetwork,
            )),
            at(1),
        );
        assert_eq!(
            wakes.wakes()[0].progress,
            RemoteHostWakeProgress::Refused(RemoteHostWakeRefusal::OtherNetwork)
        );
        assert!(!wakes.waiting());
    }
}
