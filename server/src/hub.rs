//! SessionHub — assigns a monotonic `seq` to each event, keeps a bounded ring
//! buffer for `resume` replay, and fans events out to ws viewers via a
//! broadcast channel. Interior mutability so it can be shared as `Arc<SessionHub>`
//! across the tailer thread and the ws writer without a wrapping Mutex on the hub.

use std::{
    collections::VecDeque,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use tokio::sync::broadcast;

use crate::event::{Envelope, Event};

pub struct SessionHub {
    seq: AtomicU64,
    ring: Mutex<VecDeque<Envelope>>,
    cap: usize,
    tx: broadcast::Sender<Envelope>,
}

impl SessionHub {
    /// `cap` = max events retained for replay. Broadcast lag beyond `cap`
    /// drops the slowest receiver's oldest items (handled by the writer).
    pub fn new(cap: usize) -> Self {
        let (tx, _rx) = broadcast::channel(cap.max(16));
        Self {
            seq: AtomicU64::new(1),
            ring: Mutex::new(VecDeque::with_capacity(cap)),
            cap,
            tx,
        }
    }

    /// Frame `event` with the next `seq`, store it in the ring, broadcast it,
    /// and return the framed `Envelope`.
    pub fn push(&self, event: Event) -> Envelope {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst);
        let env = Envelope { v: 1, seq, event };
        {
            let mut ring = self.ring.lock().unwrap();
            ring.push_back(env.clone());
            while ring.len() > self.cap {
                ring.pop_front();
            }
        }
        // Ignore "no receivers" — events still land in the ring for later replay.
        let _ = self.tx.send(env.clone());
        env
    }

    /// All retained envelopes with `seq` strictly greater than `after`.
    pub fn replay(&self, after: u64) -> Vec<Envelope> {
        self.ring
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.seq > after)
            .cloned()
            .collect()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Envelope> {
        self.tx.subscribe()
    }

    /// Re-broadcast an already-framed envelope (used to answer `resume`); does
    /// not touch `seq` or the ring.
    pub fn resend(&self, env: Envelope) {
        let _ = self.tx.send(env);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;

    fn ev(text: &str) -> Event {
        Event::Output { text: text.into() }
    }

    #[test]
    fn push_assigns_monotonic_seq_starting_at_one() {
        let hub = SessionHub::new(16);
        let a = hub.push(ev("a"));
        let b = hub.push(ev("b"));
        assert_eq!((a.seq, b.seq), (1, 2));
        assert_eq!(a.v, 1);
    }

    #[test]
    fn replay_returns_only_events_after_seq() {
        let hub = SessionHub::new(16);
        for t in ["a", "b", "c"] {
            hub.push(ev(t));
        }
        let tail = hub.replay(1);
        assert_eq!(tail.len(), 2);
        assert_eq!(tail[0].seq, 2);
        assert_eq!(tail[1].seq, 3);
        assert!(hub.replay(3).is_empty());
    }

    #[test]
    fn ring_is_bounded_and_drops_oldest() {
        let hub = SessionHub::new(2);
        for t in ["a", "b", "c"] {
            hub.push(ev(t));
        }
        // capacity 2 → only seq 2 and 3 retained; replay(0) can't resurrect seq 1.
        let all = hub.replay(0);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].seq, 2);
    }

    #[tokio::test]
    async fn subscribers_receive_pushed_events() {
        let hub = SessionHub::new(16);
        let mut rx = hub.subscribe();
        let pushed = hub.push(ev("hello"));
        let got = rx.recv().await.unwrap();
        assert_eq!(got, pushed);
    }
}
