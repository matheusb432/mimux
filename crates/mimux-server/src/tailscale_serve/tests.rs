use std::{
    net::{IpAddr, Ipv4Addr},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use mimux_models::connections::{
    HttpsConnectionOrigin, TailscaleAccess, TailscaleNodeAddresses, TailscaleServeReport,
};
use tokio_util::sync::CancellationToken;

use super::{TAILSCALE_SERVE_READ_INTERVAL, TAILSCALE_SERVE_READ_SPACING_MIN, TailscaleServe};
use crate::{
    webtransport::{ListenerAddressChoice, TransportRuntime, test_support::StandInLanAddresses},
    workspace_replication::WorkspaceReplication,
};

/// Stands in for this machine's Tailscale address: Linux routes all of 127.0.0.0/8 to loopback.
const TAILSCALE_STAND_IN: IpAddr = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
const TAILSCALE_ORIGIN: &str = "https://box.example.ts.net";

/// A follower whose every read reports Tailscale Serve mapping this server, counting its reads.
struct Following {
    workspace: WorkspaceReplication,
    transport: Arc<TransportRuntime>,
    reads: Arc<AtomicUsize>,
    shutdown: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl Following {
    async fn start(reads_unasked: bool) -> anyhow::Result<Self> {
        let workspace = WorkspaceReplication::default();
        let transport = TransportRuntime::bind(
            ListenerAddressChoice::Routed {
                loopback: Ipv4Addr::LOCALHOST.into(),
            },
            0,
            Arc::new(StandInLanAddresses::default()),
        )
        .await?;
        let report = TailscaleServeReport {
            access: TailscaleAccess::Enabled(HttpsConnectionOrigin::try_new(TAILSCALE_ORIGIN)?),
            node_addresses: TailscaleNodeAddresses::from_reported([TAILSCALE_STAND_IN]),
        };
        let reads = Arc::new(AtomicUsize::new(0));
        let shutdown = CancellationToken::new();
        let task = tokio::spawn(
            TailscaleServe::new(workspace.clone(), Arc::clone(&transport)).follow(
                {
                    let reads = Arc::clone(&reads);
                    move || {
                        reads.fetch_add(1, Ordering::SeqCst);
                        std::future::ready(report.clone())
                    }
                },
                reads_unasked,
                shutdown.clone(),
            ),
        );
        Ok(Self {
            workspace,
            transport,
            reads,
            shutdown,
            task,
        })
    }

    fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }

    async fn stop(self) -> anyhow::Result<()> {
        self.shutdown.cancel();
        self.task.await?;
        Ok(())
    }
}

#[tokio::test(start_paused = true)]
async fn a_server_that_reads_unasked_reads_at_start_and_every_few_minutes() -> anyhow::Result<()> {
    let following = Following::start(true).await?;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(following.reads(), 1);
    assert_eq!(
        following
            .workspace
            .announced_origin()
            .map(|origin| origin.as_str().to_owned()),
        Some(TAILSCALE_ORIGIN.to_owned()),
        "replication announces the origin each read reports"
    );
    #[cfg(target_os = "linux")]
    assert!(
        crate::webtransport::test_support::udp_port_held(
            TAILSCALE_STAND_IN,
            following.transport.port()
        ),
        "the stream listener binds the addresses each read reports"
    );

    tokio::time::sleep(TAILSCALE_SERVE_READ_INTERVAL.saturating_sub(Duration::from_secs(2))).await;
    assert_eq!(following.reads(), 1);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(following.reads(), 2);
    following.stop().await
}

#[tokio::test(start_paused = true)]
async fn otherwise_it_reads_when_asked_and_spaces_those_reads() -> anyhow::Result<()> {
    let following = Following::start(false).await?;
    tokio::time::sleep(TAILSCALE_SERVE_READ_INTERVAL + Duration::from_secs(1)).await;
    assert_eq!(following.reads(), 0, "nothing asked and no peer joined");

    following.transport.request_tailscale_serve_read();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        following.reads(),
        1,
        "a client reaching this server by name asks"
    );
    following.workspace.request_announced_origin_read();
    tokio::time::sleep(TAILSCALE_SERVE_READ_SPACING_MIN.saturating_sub(Duration::from_secs(3)))
        .await;
    assert_eq!(following.reads(), 1, "the next read waits out the spacing");
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(following.reads(), 2, "replication gaining peers asks");
    following.stop().await
}
