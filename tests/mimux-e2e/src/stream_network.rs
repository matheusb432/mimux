//! A local UDP link for testing browser recovery from real packet loss.

use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::Result;

pub(crate) struct StreamNetwork {
    paused_until: Arc<Mutex<Option<Instant>>>,
    task: tokio::task::JoinHandle<()>,
}

impl StreamNetwork {
    pub(crate) async fn start(port: u16) -> Result<Self> {
        let browser = tokio::net::UdpSocket::bind(("127.0.0.1", port)).await?;
        let server = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
        server.connect(("127.0.0.2", port)).await?;
        let paused_until = Arc::new(Mutex::new(None::<Instant>));
        let paused = paused_until.clone();
        let task = tokio::spawn(async move {
            let mut peer = None::<SocketAddr>;
            let mut inbound = vec![0; 65536];
            let mut outbound = vec![0; 65536];
            loop {
                tokio::select! {
                    received = browser.recv_from(&mut inbound) => {
                        let Ok((length, source)) = received else { break; };
                        peer = Some(source);
                        if is_forwarding(&paused) { let _ = server.send(&inbound[..length]).await; }
                    },
                    received = server.recv(&mut outbound) => {
                        let Ok(length) = received else { break; };
                        if is_forwarding(&paused) && let Some(peer) = peer { let _ = browser.send_to(&outbound[..length], peer).await; }
                    }
                }
            }
        });
        Ok(Self { paused_until, task })
    }

    pub(crate) fn pause(&self, duration: Duration) {
        if let Ok(mut until) = self.paused_until.lock() {
            *until = Some(Instant::now() + duration);
        }
    }
}
impl Drop for StreamNetwork {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn is_forwarding(paused: &Mutex<Option<Instant>>) -> bool {
    paused
        .lock()
        .is_ok_and(|deadline| deadline.is_none_or(|deadline| Instant::now() >= deadline))
}
