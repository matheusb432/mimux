//! `SessionHub` — assigns a monotonic `seq` to each event, keeps a bounded ring
//! buffer for `resume` replay, and fans events out to ws viewers via a
//! broadcast channel. Interior mutability so it can be shared as `Arc<SessionHub>`
//! across the tailer thread and the ws writer without a wrapping Mutex on the hub.

use std::{
    collections::VecDeque,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use tokio::sync::broadcast;
use wire::{Envelope, Event};

pub struct SessionHub {
    seq: AtomicU64,
    ring: Mutex<VecDeque<Envelope>>,
    cap: usize,
    tx: broadcast::Sender<Envelope>,
    /// Byte offset the transcript tailer has consumed, persisted above any single
    /// connection so a reconnecting tailer resumes where it left off instead of
    /// re-reading (and re-pushing) the whole file from byte 0.
    last_offset: AtomicU64,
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
            last_offset: AtomicU64::new(0),
        }
    }

    /// Frame `event` with the next `seq`, store it in the ring, broadcast it,
    /// and return the framed `Envelope`.
    ///
    /// Seq assignment, ring insert, and broadcast all happen under the ring
    /// lock so concurrent pushers cannot interleave them — replay and live
    /// subscribers both observe strictly increasing `seq`.
    pub fn push(&self, event: Event) -> Envelope {
        let mut ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let env = Envelope { v: 1, seq, event };
        ring.push_back(env.clone());
        while ring.len() > self.cap {
            ring.pop_front();
        }
        // Ignore "no receivers" — events still land in the ring for later replay.
        let _ = self.tx.send(env.clone());
        env
    }

    /// All retained envelopes with `seq` strictly greater than `after`.
    pub fn replay(&self, after: u64) -> Vec<Envelope> {
        self.ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|e| e.seq > after)
            .cloned()
            .collect()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Envelope> {
        self.tx.subscribe()
    }

    /// Number of live broadcast receivers (ws writers) currently attached. The
    /// rich handler reads this at teardown to decide whether it was the last
    /// viewer before reclaiming the hub.
    #[must_use]
    pub fn subscriber_count(&self) -> usize {
        self.tx.receiver_count()
    }

    /// Re-broadcast an already-framed envelope (used to answer `resume`); does
    /// not touch `seq` or the ring.
    pub fn resend(&self, env: Envelope) {
        let _ = self.tx.send(env);
    }

    /// `true` before any event has been pushed — a fresh hub with no history.
    /// The rich handler uses this to decide whether the connection is the first
    /// for a session (announce + tail from 0) or a resume onto an existing seq
    /// space (skip the announce, let the client's `resume` fill the gap).
    pub fn is_empty(&self) -> bool {
        self.seq.load(Ordering::Relaxed) == 1
    }

    /// Smallest `seq` still retained in the ring, or `None` when empty. A
    /// `resume` cursor older than this cannot be replayed without a gap.
    pub fn oldest_seq(&self) -> Option<u64> {
        self.ring
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .front()
            .map(|e| e.seq)
    }

    /// Byte offset the transcript tailer has consumed so far.
    pub fn last_offset(&self) -> u64 {
        self.last_offset.load(Ordering::Relaxed)
    }

    /// Persist the tailer's consumed byte offset for the next connection.
    pub fn set_last_offset(&self, offset: u64) {
        self.last_offset.store(offset, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use wire::Event;

    use super::*;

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

    #[test]
    fn concurrent_pushers_keep_ring_and_broadcast_in_seq_order() {
        let hub = std::sync::Arc::new(SessionHub::new(1024));
        let mut rx = hub.subscribe();

        let threads: Vec<_> = (0..4)
            .map(|_| {
                let hub = hub.clone();
                std::thread::spawn(move || {
                    for _ in 0..100 {
                        hub.push(ev("x"));
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }

        let all = hub.replay(0);
        assert_eq!(all.len(), 400);
        assert!(
            all.windows(2).all(|w| w[0].seq < w[1].seq),
            "ring must hold strictly increasing seq"
        );

        let mut last = 0;
        for _ in 0..400 {
            let env = rx.blocking_recv().unwrap();
            assert!(
                env.seq > last,
                "broadcast went backwards: {} then {}",
                last,
                env.seq
            );
            last = env.seq;
        }
    }

    #[test]
    fn is_empty_true_until_first_push() {
        let hub = SessionHub::new(16);
        assert!(hub.is_empty(), "a fresh hub has no history");
        hub.push(ev("a"));
        assert!(!hub.is_empty(), "any push marks the hub non-empty");
    }

    #[test]
    fn oldest_seq_tracks_ring_front() {
        let hub = SessionHub::new(2);
        assert_eq!(hub.oldest_seq(), None, "empty ring has no oldest seq");
        hub.push(ev("a"));
        assert_eq!(hub.oldest_seq(), Some(1));
        // Overflow the cap-2 ring: seq 1 is evicted, so the oldest becomes 2.
        hub.push(ev("b"));
        hub.push(ev("c"));
        assert_eq!(hub.oldest_seq(), Some(2));
    }

    #[test]
    fn last_offset_get_set_round_trips() {
        let hub = SessionHub::new(16);
        assert_eq!(hub.last_offset(), 0, "fresh hub starts at offset 0");
        hub.set_last_offset(4096);
        assert_eq!(hub.last_offset(), 4096);
        hub.set_last_offset(8192);
        assert_eq!(hub.last_offset(), 8192);
    }

    #[test]
    fn subscriber_count_tracks_live_receivers() {
        let hub = SessionHub::new(16);
        assert_eq!(hub.subscriber_count(), 0, "no subscribers on a fresh hub");
        let rx1 = hub.subscribe();
        let rx2 = hub.subscribe();
        assert_eq!(hub.subscriber_count(), 2);
        drop(rx1);
        assert_eq!(hub.subscriber_count(), 1, "dropping a receiver decrements");
        drop(rx2);
        assert_eq!(hub.subscriber_count(), 0, "last drop returns to zero");
    }

    #[test]
    fn subscribers_receive_pushed_events() {
        let hub = SessionHub::new(16);
        let mut rx = hub.subscribe();
        let pushed = hub.push(ev("hello"));
        let got = rx.blocking_recv().unwrap();
        assert_eq!(got, pushed);
    }
}
