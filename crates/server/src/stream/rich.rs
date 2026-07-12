//! Rich session handler: tails Claude's native transcript through the adapter
//! and streams the resulting events as JSON Text frames — read-only replay,
//! no input path (the Summary view never accepts input).

use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
};

use application::ports::AgentsRepo;
use axum::extract::ws::{Message, WebSocket};
use domain::tracking::AgentStatus;
use futures_util::{SinkExt, StreamExt, stream::SplitSink};
use infra::{
    agents_file::FileAgentsRepo,
    hub::SessionHub,
    registry::SessionRegistry,
    tail::LineBuffer,
    transcript::{Adapter, claude::ClaudeAdapter},
};
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use transport::{
    limits::HEARTBEAT_PERIOD_MS,
    protocol::{TermServerMsg, encode_term_server},
};
use wire::Envelope;

use crate::event::{ClientMsg, Event, Mode};

/// Whether a `resume` cursor can be answered from the ring or has fallen off it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResumeAnswer {
    /// The next needed seq is still retained — replay the tail.
    Replay,
    /// The cursor predates the oldest retained seq on an EXISTING hub — replay
    /// from `after` would leave a gap, so tell the client to reset and then
    /// replay the full retained ring so it rebuilds from what the server still
    /// holds instead of an empty feed.
    Reset,
    /// The hub is fresh/replaced (first connection) yet the client holds state
    /// from a prior transcript (`after > 0`) — e.g. a `/clear` minted a new hub
    /// under the same name with seq restarting at 1. Replaying seq-1 content
    /// would merge into the client's stale feed and be deduped away, so tell it
    /// to reset before it merges anything.
    ResetStaleCursor,
}

/// Decide how to answer `resume { after }` given whether this is the hub's first
/// connection and the ring's oldest retained seq.
///
/// `after` means "I already have everything through this seq"; the next seq the
/// client needs is `after + 1`.
///
/// - A first connection onto a fresh/replaced hub while the client still holds a prior-transcript
///   cursor (`after > 0`) must `ResetStaleCursor` — the seqs no longer refer to the same content.
/// - Otherwise, if the next needed seq predates the oldest retained seq the ring can no longer
///   bridge the gap, so the answer is `Reset`.
/// - Otherwise `Replay` the retained tail.
fn resume_answer(first_connection: bool, after: u64, oldest: Option<u64>) -> ResumeAnswer {
    if first_connection && after > 0 {
        return ResumeAnswer::ResetStaleCursor;
    }
    match oldest {
        Some(oldest) if after.saturating_add(1) < oldest => ResumeAnswer::Reset,
        _ => ResumeAnswer::Replay,
    }
}

/// Answer a ring-predate `Reset`: send the `Reset` frame, then replay every
/// currently-retained ring envelope — both through `ctrl_tx`, the writer's
/// single FIFO control channel, so `Reset` is guaranteed to land before the
/// replayed envelopes. (Routing the replay through `hub.resend`/broadcast
/// instead would race the writer's unbiased `select!` against `ctrl_tx` and
/// could deliver an envelope before the `Reset` that is supposed to precede
/// it.) `replay(0)` yields the full retained tail, since the caller already
/// established that the client's cursor predates the oldest retained seq.
async fn send_reset_and_replay(hub: &SessionHub, ctrl_tx: &mpsc::Sender<String>) {
    let reset = encode_term_server(&TermServerMsg::Reset);
    if ctrl_tx.send(reset).await.is_err() {
        return;
    }
    for env in hub.replay(0) {
        let json = serde_json::to_string(&env).expect("Envelope always serializes");
        if ctrl_tx.send(json).await.is_err() {
            break;
        }
    }
}

/// Send `text` as a Text frame, cooperatively cancellable mid-send. Returns
/// `true` to keep the writer running, `false` to break (cancelled or peer gone).
async fn send_or_break(
    ws_tx: &mut SplitSink<WebSocket, Message>,
    stop: &CancellationToken,
    text: String,
) -> bool {
    tokio::select! {
        () = stop.cancelled() => false,
        sent = ws_tx.send(Message::text(text)) => sent.is_ok(),
    }
}

/// Tailer thread: follow the transcript file, map each line through the Claude
/// adapter, and push the resulting events to the hub. Seeds its byte offset from
/// the hub so a reconnect resumes where the last connection left off rather than
/// re-reading the whole transcript into fresh seqs.
fn spawn_tailer(
    hub: Arc<SessionHub>,
    path: PathBuf,
    stop: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        use std::{
            io::{Read, Seek, SeekFrom},
            sync::atomic::Ordering,
        };
        let mut adapter = ClaudeAdapter::new();
        let mut lb = LineBuffer::new();
        let mut offset: u64 = hub.last_offset();
        let mut buf = [0u8; 8192];
        while !stop.load(Ordering::Relaxed) {
            if let Ok(mut f) = std::fs::File::open(&path) {
                let _ = f.seek(SeekFrom::Start(offset));
                loop {
                    match f.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            offset += n as u64;
                            hub.set_last_offset(offset);
                            for line in lb.push(&buf[..n]) {
                                for ev in adapter.map(&line) {
                                    hub.push(ev);
                                }
                            }
                        }
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    })
}

/// Writer task: the SINGLE owner of `ws_tx`. Forwards broadcast envelopes as
/// Text frames, answers a broadcast `Lagged` (the client fell behind the ring)
/// with a `reset`, and relays out-of-band control frames from `ctrl_rx` — all
/// through the one sink so nothing can interleave mid-frame.
fn spawn_writer(
    mut rx: broadcast::Receiver<Envelope>,
    mut ws_tx: SplitSink<WebSocket, Message>,
    mut ctrl_rx: mpsc::Receiver<String>,
    stop: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        // App-level heartbeats are the rich client's SOLE liveness signal (no WS
        // ping, browser Pongs don't count), so an idle Summary session needs them
        // to avoid a needless 45s reconnect. Start one period out — a just-connected
        // client isn't pinged immediately — and Delay so a stalled writer coalesces
        // missed ticks into one instead of bursting (mirrors the terminal bridge).
        let period = std::time::Duration::from_millis(HEARTBEAT_PERIOD_MS);
        let mut heartbeat = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => break,
                recv = rx.recv() => match recv {
                    Ok(env) => {
                        // An Envelope over finite serde types always serializes; an
                        // empty frame would be a silent corruption, so panic rather
                        // than emit one (matches encode_term_server's reasoning).
                        let json = serde_json::to_string(&env)
                            .expect("Envelope always serializes");
                        if !send_or_break(&mut ws_tx, &stop, json).await {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        // The client's seq view now has a gap — tell it to reset
                        // instead of silently dropping the lagged frames.
                        let reset = encode_term_server(&TermServerMsg::Reset);
                        if !send_or_break(&mut ws_tx, &stop, reset).await {
                            break;
                        }
                    }
                    Err(_) => break,
                },
                Some(text) = ctrl_rx.recv() => {
                    if !send_or_break(&mut ws_tx, &stop, text).await {
                        break;
                    }
                }
                _ = heartbeat.tick() => {
                    // A control frame, not a seq'd Envelope, so it interleaves with
                    // the broadcast stream harmlessly through the one ws_tx owner.
                    let hb = encode_term_server(&TermServerMsg::Heartbeat);
                    if !send_or_break(&mut ws_tx, &stop, hb).await {
                        break;
                    }
                }
            }
        }
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            ws_tx.send(Message::Close(None)),
        )
        .await;
    })
}

/// Rich mode: tail the session's transcript through the Claude adapter, stream
/// the resulting events as JSON Text frames, and answer `resume`. Read-only —
/// no input path.
///
/// `hub` comes from the name-keyed registry, so a reconnect for the same session
/// shares one monotonic seq space and replay ring across connections.
pub(crate) async fn handle_rich(
    socket: WebSocket,
    name: String,
    transcript: PathBuf,
    hub: Arc<SessionHub>,
    registry: Arc<SessionRegistry>,
    repo: FileAgentsRepo,
) {
    // First connection for this session vs a resume onto an existing hub.
    // Captured before any push so a resume skips the announce and lets the
    // client's `resume` cursor replay from the ring instead of re-seeding.
    let first_connection = hub.is_empty();

    // Subscribe BEFORE the first push so the broadcast buffer holds the session
    // event and every line; the writer's recv loop then delivers them in order,
    // exactly once — no replay seed needed. (Anti pre-subscription race.)
    let rx = hub.subscribe();

    if first_connection {
        // Announce the session first (seq=1, replayable).
        hub.push(Event::Session {
            name: name.clone(),
            cwd: transcript
                .parent()
                .and_then(|p| p.to_str())
                .unwrap_or("")
                .to_string(),
            agent: Some("claude".to_string()),
            mode: Mode::Rich,
        });
    }

    let stop = Arc::new(AtomicBool::new(false));
    let tailer = spawn_tailer(hub.clone(), transcript, stop.clone());

    let (ws_tx, mut ws_rx) = socket.split();

    // Control channel for out-of-band server frames (currently `reset`) that must
    // reach the client through the writer — the single ws_tx owner — so they can
    // never interleave mid-frame with an Envelope send.
    let (ctrl_tx, ctrl_rx) = mpsc::channel::<String>(8);

    let writer_stop = CancellationToken::new();
    let writer = spawn_writer(rx, ws_tx, ctrl_rx, writer_stop.clone());

    while let Some(Ok(msg)) = ws_rx.next().await {
        match msg {
            Message::Text(t) => match serde_json::from_str::<ClientMsg>(&t) {
                Ok(ClientMsg::Resume { after }) => {
                    match resume_answer(first_connection, after, hub.oldest_seq()) {
                        ResumeAnswer::Reset => {
                            // Existing hub, ring-predate: reset the client's feed
                            // AND replay the retained ring, or it rebuilds empty
                            // despite the server still holding the tail.
                            send_reset_and_replay(&hub, &ctrl_tx).await;
                        }
                        ResumeAnswer::ResetStaleCursor => {
                            // Fresh/replaced hub (e.g. `/clear`) with nothing
                            // meaningful to replay — bare reset, the new
                            // session's events stream naturally after it.
                            let reset = encode_term_server(&TermServerMsg::Reset);
                            // Route through the writer so ordering with Envelopes is
                            // preserved; a closed channel means the writer is already
                            // gone, so dropping the frame is correct.
                            let _ = ctrl_tx.send(reset).await;
                        }
                        ResumeAnswer::Replay => {
                            for env in hub.replay(after) {
                                hub.resend(env);
                            }
                        }
                    }
                }
                // Rich mode does not enforce server-side liveness yet (deferred
                // follow-up), so an inbound ack is a self-documenting no-op rather
                // than a mis-parse. Kept as its own named arm on purpose.
                #[allow(clippy::match_same_arms)]
                Ok(ClientMsg::HeartbeatAck) => {}
                _ => {}
            },
            Message::Close(_) => break,
            _ => {}
        }
    }

    // Teardown: cancel the writer cooperatively (it sends a bounded Close
    // instead of being aborted mid-frame), then join the tailer thread off
    // this runtime worker — its poll loop can hold the thread ~150ms.
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    writer_stop.cancel();
    let _ = writer.await;
    let _ = tokio::task::spawn_blocking(move || tailer.join()).await;

    // Reclaim the hub only when this was the LAST viewer (its broadcast rx is now
    // dropped with the joined writer) AND the hook subprocess has marked the
    // session Ended in the shared store. A still-Running session keeps its hub so
    // a transient reconnect resumes from the ring instead of forcing a full client
    // reset; a `/clear` already replaces the hub by transcript path. The Ended read
    // touches the filesystem, so it runs off the async worker; re-checking
    // subscriber_count() immediately before evict narrows (but cannot fully
    // close) the window a new viewer could subscribe in — a viewer that has
    // fetched the hub Arc from the registry but not yet subscribed is invisible
    // to subscriber_count, so closing it fully would need registry-level handout
    // tracking. Accepted: this only evicts an Ended session, whose transcript is
    // immutable, so a racing viewer still streams the same content and self-heals
    // on reconnect.
    if hub.subscriber_count() == 0 {
        let ended = {
            let name = name.clone();
            tokio::task::spawn_blocking(move || session_ended(&repo, &name))
                .await
                .unwrap_or(false)
        };
        if ended && hub.subscriber_count() == 0 {
            registry.evict(&name);
        }
    }
}

/// Whether the tracked-agents store marks `name` as `Ended`. `false` for an
/// unknown session (nothing to reclaim yet).
fn session_ended(repo: &FileAgentsRepo, name: &str) -> bool {
    repo.load()
        .sessions
        .get(name)
        .is_some_and(|r| r.status == AgentStatus::Ended)
}

#[cfg(test)]
mod tests {
    use infra::hub::SessionHub;
    use tokio::sync::mpsc;
    use wire::Event;

    use super::{ResumeAnswer, resume_answer, send_reset_and_replay};

    #[test]
    fn empty_ring_replays() {
        // Nothing retained yet — replay yields nothing, which is correct.
        assert_eq!(resume_answer(false, 0, None), ResumeAnswer::Replay);
        assert_eq!(resume_answer(false, 42, None), ResumeAnswer::Replay);
    }

    #[test]
    fn cursor_at_or_after_ring_head_replays() {
        // oldest retained = 5. The client needs seq 5 next (after = 4): present.
        assert_eq!(resume_answer(false, 4, Some(5)), ResumeAnswer::Replay);
        // Fully caught up (after >= oldest): still a replay (yields the tail).
        assert_eq!(resume_answer(false, 9, Some(5)), ResumeAnswer::Replay);
    }

    #[test]
    fn cursor_predating_ring_resets() {
        // oldest retained = 5, client only has through seq 2: it needs seq 3,
        // which fell off the ring — replay would leave a gap, so reset.
        assert_eq!(resume_answer(false, 2, Some(5)), ResumeAnswer::Reset);
        assert_eq!(resume_answer(false, 0, Some(5)), ResumeAnswer::Reset);
    }

    #[test]
    fn resume_from_zero_on_full_history_replays() {
        // Fresh session: seq 1 still retained (oldest = 1). resume{after:0} must
        // replay everything, never reset — the common first-reconnect case.
        assert_eq!(resume_answer(false, 0, Some(1)), ResumeAnswer::Replay);
    }

    #[test]
    fn no_overflow_at_max_cursor() {
        // after + 1 must not panic on overflow; u64::MAX is never < any oldest.
        assert_eq!(
            resume_answer(false, u64::MAX, Some(5)),
            ResumeAnswer::Replay
        );
    }

    #[test]
    fn first_connection_with_prior_cursor_resets_stale() {
        // A `/clear` minted a fresh hub (seq restarts at 1) under the same name,
        // but the client still holds `after > 0` from the old transcript. Replay
        // would merge seq-1 content into its stale feed, so reset instead —
        // regardless of what the fresh ring currently holds.
        assert_eq!(
            resume_answer(true, 5, Some(1)),
            ResumeAnswer::ResetStaleCursor
        );
        assert_eq!(resume_answer(true, 5, None), ResumeAnswer::ResetStaleCursor);
        assert_eq!(
            resume_answer(true, 1, Some(1)),
            ResumeAnswer::ResetStaleCursor
        );
    }

    #[test]
    fn first_connection_from_zero_replays() {
        // A genuine first connection with no prior state (`after == 0`) replays
        // the full fresh history — it must never reset the (empty) client feed.
        assert_eq!(resume_answer(true, 0, Some(1)), ResumeAnswer::Replay);
        assert_eq!(resume_answer(true, 0, None), ResumeAnswer::Replay);
    }

    #[tokio::test]
    async fn ring_predate_reset_sends_reset_then_replays_retained_ring() {
        // Cap 4: pushing 6 events evicts seq 1-2, retaining seq 3-6 — a stand-in
        // for a >RING_CAP rich session where a still-Running hub's ring no
        // longer covers `after`.
        let hub = SessionHub::new(4);
        for i in 0..6u32 {
            hub.push(Event::Status {
                text: format!("s{i}"),
                busy: false,
            });
        }
        assert_eq!(hub.oldest_seq(), Some(3));

        let (tx, mut rx) = mpsc::channel::<String>(16);
        send_reset_and_replay(&hub, &tx).await;
        drop(tx);

        let mut frames = Vec::new();
        while let Some(f) = rx.recv().await {
            frames.push(f);
        }

        assert_eq!(
            frames.len(),
            1 + 4,
            "expected Reset + 4 retained envelopes, got {frames:#?}"
        );
        assert!(
            frames[0].contains(r#""type":"reset""#),
            "first frame must be Reset: {}",
            frames[0]
        );
        for (i, f) in frames[1..].iter().enumerate() {
            let want_seq = i as u64 + 3;
            assert!(
                f.contains(&format!("\"seq\":{want_seq}")),
                "frame {i} should carry seq {want_seq}: {f}"
            );
        }
    }
}
