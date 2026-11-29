//! Bounded UDP relay for measuring QUIC traffic under controlled link conditions.

use std::{collections::VecDeque, net::SocketAddr, sync::Arc, time::Duration};

use anyhow::Result;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::{net::UdpSocket, time::Instant};

const QUEUE_BYTES_MAX: usize = 256 * 1024;
/// Bounds the browser sockets the relay keeps dropping, far above the connections one run abandons.
const ABANDONED_PEERS_MAX: usize = 64;
const DATAGRAM_BYTES_MAX: usize = 65536;
const IPV4_UDP_HEADER_BYTES: usize = 28;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub struct StreamLink {
    /// Rate in each direction, including IPv4 and UDP headers; zero means unlimited.
    pub bytes_per_second: u32,
    pub delay_ms: u32,
    pub loss_per_thousand: u16,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub struct StreamTraffic {
    /// Sender traffic, including dropped datagrams, retransmissions, IPv4 and UDP headers.
    pub upload_bytes: u64,
    pub download_bytes: u64,
    pub datagrams: u64,
    pub dropped_datagrams: u64,
    pub queue_bytes_max: usize,
}

#[derive(Default)]
struct State {
    link: StreamLink,
    paused_until: Option<Instant>,
    traffic: StreamTraffic,
    /// The browser socket whose datagrams the relay forwards and answers.
    peer: Option<SocketAddr>,
    /// Browser sockets whose datagrams the relay drops both ways for good, as a phone leaves a
    /// connection whose state it dropped while suspended, while new connections pass.
    abandoned_peers: VecDeque<SocketAddr>,
}

impl State {
    fn record_datagram(&mut self, bytes: usize, upload: bool) {
        let length = (bytes + IPV4_UDP_HEADER_BYTES) as u64;
        if upload {
            self.traffic.upload_bytes += length;
        } else {
            self.traffic.download_bytes += length;
        }
        self.traffic.datagrams += 1;
    }
}

pub(crate) struct StreamNetwork {
    state: Arc<Mutex<State>>,
    task: tokio::task::JoinHandle<()>,
}

struct Datagram {
    deadline: Instant,
    bytes: Vec<u8>,
    target: SocketAddr,
}

struct Direction {
    queue: VecDeque<Datagram>,
    queue_bytes: usize,
    available: Instant,
    random: u64,
}

impl Direction {
    fn new(seed: u64) -> Self {
        Self {
            queue: VecDeque::new(),
            queue_bytes: 0,
            available: Instant::now(),
            random: seed,
        }
    }

    fn enqueue(&mut self, bytes: &[u8], target: SocketAddr, state: &mut State, upload: bool) {
        let length = bytes.len() + IPV4_UDP_HEADER_BYTES;
        state.record_datagram(bytes.len(), upload);
        let now = Instant::now();
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        if state.paused_until.is_some_and(|until| now < until)
            || self.queue_bytes + bytes.len() > QUEUE_BYTES_MAX
        {
            state.traffic.dropped_datagrams += 1;
            return;
        }
        let transmission = if state.link.bytes_per_second == 0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64(
                f64::from(u32::try_from(length).unwrap_or(u32::MAX))
                    / f64::from(state.link.bytes_per_second),
            )
        };
        self.available = self.available.max(now) + transmission;
        if self.random % 1000 < u64::from(state.link.loss_per_thousand) {
            state.traffic.dropped_datagrams += 1;
            return;
        }
        let deadline = self.available + Duration::from_millis(u64::from(state.link.delay_ms));
        self.queue_bytes += bytes.len();
        state.traffic.queue_bytes_max = state.traffic.queue_bytes_max.max(self.queue_bytes);
        self.queue.push_back(Datagram {
            deadline,
            bytes: bytes.to_vec(),
            target,
        });
    }

    fn deadline(&self) -> Instant {
        self.queue.front().map_or_else(
            || Instant::now() + Duration::from_secs(3600),
            |packet| packet.deadline,
        )
    }

    async fn send(&mut self, socket: &UdpSocket) {
        let Some(packet) = self.queue.pop_front() else {
            return;
        };
        self.queue_bytes -= packet.bytes.len();
        let _ = socket.send_to(&packet.bytes, packet.target).await;
    }
}

impl StreamNetwork {
    pub(crate) async fn start(port: u16) -> Result<Self> {
        let browser = UdpSocket::bind(("127.0.0.1", port)).await?;
        let server = UdpSocket::bind("127.0.0.1:0").await?;
        let target = SocketAddr::from(([127, 0, 0, 2], port));
        let state = Arc::new(Mutex::new(State::default()));
        let shared = Arc::clone(&state);
        let task = tokio::spawn(async move {
            let mut inbound = vec![0; DATAGRAM_BYTES_MAX];
            let mut outbound = vec![0; DATAGRAM_BYTES_MAX];
            let mut upload = Direction::new(42);
            let mut download = Direction::new(43);
            loop {
                tokio::select! {
                    received = browser.recv_from(&mut inbound) => {
                        let Ok((length, source)) = received else { break; };
                        let mut state = shared.lock();
                        if state.abandoned_peers.contains(&source) {
                            state.traffic.dropped_datagrams += 1;
                            continue;
                        }
                        state.peer = Some(source);
                        upload.enqueue(&inbound[..length], target, &mut state, true);
                    },
                    received = server.recv_from(&mut outbound) => {
                        let Ok((length, _)) = received else { break; };
                        let mut state = shared.lock();
                        if let Some(peer) = state.peer.filter(|peer| !state.abandoned_peers.contains(peer)) {
                            download.enqueue(&outbound[..length], peer, &mut state, false);
                        }
                    },
                    () = tokio::time::sleep_until(upload.deadline()), if !upload.queue.is_empty() => upload.send(&server).await,
                    () = tokio::time::sleep_until(download.deadline()), if !download.queue.is_empty() => download.send(&browser).await,
                }
            }
        });
        Ok(Self { state, task })
    }

    pub(crate) fn pause(&self, duration: Duration) {
        self.state.lock().paused_until = Some(Instant::now() + duration);
    }

    /// Drops the current connection's datagrams both ways from now on; the next connection the
    /// browser opens, from another socket, passes.
    pub(crate) fn abandon_current_connection(&self) {
        let mut state = self.state.lock();
        if let Some(peer) = state.peer.take() {
            if state.abandoned_peers.len() == ABANDONED_PEERS_MAX {
                state.abandoned_peers.pop_front();
            }
            state.abandoned_peers.push_back(peer);
        }
    }

    pub(crate) fn configure(&self, link: StreamLink) {
        self.state.lock().link = link;
    }

    pub(crate) fn reset_traffic(&self) {
        self.state.lock().traffic = StreamTraffic::default();
    }

    pub(crate) fn traffic(&self) -> StreamTraffic {
        self.state.lock().traffic
    }
}

impl Drop for StreamNetwork {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_accounts_for_loss_and_bounds_queued_memory() {
        let target = SocketAddr::from(([127, 0, 0, 1], 1234));
        let mut state = State {
            link: StreamLink {
                loss_per_thousand: 1000,
                ..StreamLink::default()
            },
            ..State::default()
        };
        let mut direction = Direction::new(42);
        direction.enqueue(&[0; 100], target, &mut state, true);
        assert_eq!(state.traffic.upload_bytes, 128);
        assert_eq!(state.traffic.dropped_datagrams, 1);
        assert!(direction.queue.is_empty());
        state.link = StreamLink {
            bytes_per_second: 1000,
            delay_ms: 100,
            loss_per_thousand: 0,
        };
        let packet = vec![0; DATAGRAM_BYTES_MAX];
        for _ in 0..10 {
            direction.enqueue(&packet, target, &mut state, false);
        }
        assert_eq!(direction.queue_bytes, QUEUE_BYTES_MAX);
        assert_eq!(state.traffic.dropped_datagrams, 7);
        assert!(direction.deadline() > Instant::now() + Duration::from_secs(60));
    }
}
