//! Terminal activity frames. Sessions on other hosts travel in their own fields, so a peer that
//! predates them still exchanges this machine's sessions and ignores the rest.

use mimux_models::{
    RemoteHost,
    terminal_activity::{
        TerminalActivitySession, TerminalActivitySessionName, TerminalActivitySnapshot,
        TerminalActivitySubscriptions, TerminalAttentionVersion, TerminalSessionActivities,
        TerminalSessionActivitiesChanges, TerminalSessionActivity, TerminalTitle, TerminalTool,
    },
};
use prost::Message as _;
use thiserror::Error;

use crate::{
    DeflateStreamError, pb,
    stream_deflate::{COMPRESSION_BYTES_MIN, StreamDeflater, StreamInflater},
};

pub const TERMINAL_ACTIVITY_FRAME_BYTES_MAX: usize = 1024 * 1024;
/// Fits the largest subscription: every tab on another host, with the longest host and name.
pub const TERMINAL_ACTIVITY_CLIENT_FRAME_BYTES_MAX: usize = 32 * 1024;

#[derive(Debug, Error)]
#[error("invalid terminal activity frame")]
pub struct DecodeTerminalActivityError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalActivityClientFrame {
    Refresh,
    Subscribe(TerminalActivitySubscriptions),
}

/// Asks another host's Mimux for its own `subscriptions` alone, as this machine follows that
/// host's sessions through `mimux terminal activity watch`; sessions on other hosts are left out.
#[must_use]
pub fn encode_host_subscription(subscriptions: &TerminalActivitySubscriptions) -> Vec<u8> {
    let local = |session: &&TerminalActivitySession| session.host().is_none();
    pb::TerminalActivityClientFrame {
        payload: Some(pb::terminal_activity_client_frame::Payload::Subscriptions(
            pb::TerminalActivitySubscriptions {
                session_names: subscriptions
                    .sessions()
                    .iter()
                    .filter(local)
                    .map(|session| session.name().to_string())
                    .collect(),
                viewed_session_name: subscriptions
                    .viewed()
                    .filter(local)
                    .map(|viewed| viewed.name().to_string()),
                accepts_changes: true,
                subscribed_sessions_only: true,
                ..pb::TerminalActivitySubscriptions::default()
            },
        )),
    }
    .encode_to_vec()
}

#[must_use]
pub fn encode_client(frame: TerminalActivityClientFrame) -> Vec<u8> {
    let payload = match frame {
        TerminalActivityClientFrame::Subscribe(subscriptions) => {
            let (local, remote): (Vec<_>, Vec<_>) = subscriptions
                .sessions()
                .iter()
                .partition(|session| session.host().is_none());
            let viewed = subscriptions.viewed();
            pb::terminal_activity_client_frame::Payload::Subscriptions(
                pb::TerminalActivitySubscriptions {
                    session_names: local
                        .iter()
                        .map(|session| session.name().to_string())
                        .collect(),
                    viewed_session_name: viewed
                        .filter(|viewed| viewed.host().is_none())
                        .map(|viewed| viewed.name().to_string()),
                    remote_sessions: remote
                        .iter()
                        .map(|session| pb::HostSessionName::from(session.as_host_session()))
                        .collect(),
                    viewed_remote_session: viewed
                        .filter(|viewed| viewed.host().is_some())
                        .map(|viewed| pb::HostSessionName::from(viewed.as_host_session())),
                    // Every client of this version follows changes through `decode_following`.
                    accepts_changes: true,
                    subscribed_sessions_only: false,
                },
            )
        }
        TerminalActivityClientFrame::Refresh => {
            pb::terminal_activity_client_frame::Payload::Refresh(true)
        }
    };
    pb::TerminalActivityClientFrame {
        payload: Some(payload),
    }
    .encode_to_vec()
}

pub fn decode_client(
    encoded: &[u8],
) -> Result<TerminalActivityClientFrame, DecodeTerminalActivityError> {
    decode_client_frame(encoded).map(|decoded| decoded.frame)
}

/// A client frame, whether a subscribing client follows changes frames, and whether it hears
/// only the sessions it subscribes to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DecodedClientFrame {
    pub frame: TerminalActivityClientFrame,
    pub accepts_changes: bool,
    pub subscribed_sessions_only: bool,
}

pub fn decode_client_frame(
    encoded: &[u8],
) -> Result<DecodedClientFrame, DecodeTerminalActivityError> {
    if encoded.len() > TERMINAL_ACTIVITY_CLIENT_FRAME_BYTES_MAX {
        return Err(DecodeTerminalActivityError);
    }
    let frame = pb::TerminalActivityClientFrame::decode(encoded)
        .map_err(|_| DecodeTerminalActivityError)?;
    let (accepts_changes, subscribed_sessions_only) = match &frame.payload {
        Some(pb::terminal_activity_client_frame::Payload::Subscriptions(subscriptions)) => (
            subscriptions.accepts_changes,
            subscriptions.subscribed_sessions_only,
        ),
        _ => (false, false),
    };
    let frame = match frame.payload {
        Some(pb::terminal_activity_client_frame::Payload::Subscriptions(subscriptions)) => {
            let sessions = subscriptions
                .session_names
                .into_iter()
                .map(decode_local_session)
                .chain(
                    subscriptions
                        .remote_sessions
                        .into_iter()
                        .map(decode_remote_session),
                )
                .collect::<Result<Vec<_>, _>>()?;
            let viewed = match (
                subscriptions.viewed_session_name,
                subscriptions.viewed_remote_session,
            ) {
                (Some(_), Some(_)) => return Err(DecodeTerminalActivityError),
                (Some(name), None) => Some(decode_local_session(name)?),
                (None, Some(session)) => Some(decode_remote_session(session)?),
                (None, None) => None,
            };
            Ok(TerminalActivityClientFrame::Subscribe(
                TerminalActivitySubscriptions::try_new(sessions, viewed)
                    .map_err(|_| DecodeTerminalActivityError)?,
            ))
        }
        Some(pb::terminal_activity_client_frame::Payload::Refresh(true)) => {
            Ok(TerminalActivityClientFrame::Refresh)
        }
        _ => Err(DecodeTerminalActivityError),
    }?;
    Ok(DecodedClientFrame {
        frame,
        accepts_changes,
        subscribed_sessions_only,
    })
}

/// Compresses the server frames that `mimux terminal activity watch` relays to another host's
/// Mimux, continuing one history across the stream's frames.
#[derive(Default)]
pub struct TerminalActivityFrameDeflater {
    deflater: StreamDeflater,
}

impl TerminalActivityFrameDeflater {
    /// Wraps an encoded server frame of at least [`COMPRESSION_BYTES_MIN`] bytes in a `deflated`
    /// frame, and returns smaller ones as they are.
    ///
    /// # Errors
    ///
    /// A failed compression leaves the stream's history unknown to its peer, so the stream must
    /// end.
    pub fn deflate(&mut self, frame: Vec<u8>) -> Result<Vec<u8>, DeflateStreamError> {
        if frame.len() < COMPRESSION_BYTES_MIN {
            return Ok(frame);
        }
        let deflated = self.deflater.deflate(&frame)?;
        Ok(pb::TerminalActivityServerFrame {
            payload: Some(pb::terminal_activity_server_frame::Payload::Deflated(
                deflated,
            )),
        }
        .encode_to_vec())
    }
}

/// Undoes [`TerminalActivityFrameDeflater`] for one stream; create one per stream.
#[derive(Default)]
pub struct TerminalActivityFrameInflater {
    inflater: StreamInflater,
}

impl TerminalActivityFrameInflater {
    /// The server frame a relayed frame carries, for [`decode_following`].
    ///
    /// # Errors
    ///
    /// Rejects malformed frames and compressed frames that expand past the frame bound or hold
    /// another compressed frame. After an error the history is unusable, so the stream must end.
    pub fn inflate(&mut self, frame: Vec<u8>) -> Result<Vec<u8>, DecodeTerminalActivityError> {
        if frame.len() > TERMINAL_ACTIVITY_FRAME_BYTES_MAX {
            return Err(DecodeTerminalActivityError);
        }
        let decoded = pb::TerminalActivityServerFrame::decode(frame.as_slice())
            .map_err(|_| DecodeTerminalActivityError)?;
        let Some(pb::terminal_activity_server_frame::Payload::Deflated(deflated)) = decoded.payload
        else {
            return Ok(frame);
        };
        let inflated = self
            .inflater
            .inflate(&deflated, TERMINAL_ACTIVITY_FRAME_BYTES_MAX)
            .map_err(|_| DecodeTerminalActivityError)?;
        let nested = pb::TerminalActivityServerFrame::decode(inflated.as_slice())
            .map_err(|_| DecodeTerminalActivityError)?;
        if matches!(
            nested.payload,
            Some(pb::terminal_activity_server_frame::Payload::Deflated(_))
        ) {
            return Err(DecodeTerminalActivityError);
        }
        Ok(inflated)
    }
}

#[must_use]
pub fn encode(snapshot: &TerminalActivitySnapshot) -> Vec<u8> {
    let payload = match snapshot {
        TerminalActivitySnapshot::Unsupported => {
            pb::terminal_activity_server_frame::Payload::Unsupported(true)
        }
        TerminalActivitySnapshot::Unavailable => {
            pb::terminal_activity_server_frame::Payload::Unavailable(true)
        }
        TerminalActivitySnapshot::Known(activities) => {
            let mut sessions = Vec::new();
            let mut remote_sessions = Vec::new();
            for (session, activity) in activities.iter() {
                let activity = encode_activity(session, activity);
                match session.host() {
                    None => sessions.push(activity),
                    Some(host) => remote_sessions.push(pb::RemoteTerminalSessionActivity {
                        host: host.to_string(),
                        activity: Some(activity),
                    }),
                }
            }
            pb::terminal_activity_server_frame::Payload::Sessions(pb::TerminalSessionActivities {
                sessions,
                remote_sessions,
            })
        }
    };
    pb::TerminalActivityServerFrame {
        payload: Some(payload),
    }
    .encode_to_vec()
}

/// A frame carrying `changes` to the previous frame's sessions, for clients that accept changes.
#[must_use]
pub fn encode_changes(changes: &TerminalSessionActivitiesChanges) -> Vec<u8> {
    let mut sessions = Vec::new();
    let mut remote_sessions = Vec::new();
    for (session, activity) in &changes.upserted {
        let activity = encode_activity(session, activity);
        match session.host() {
            None => sessions.push(activity),
            Some(host) => remote_sessions.push(pb::RemoteTerminalSessionActivity {
                host: host.to_string(),
                activity: Some(activity),
            }),
        }
    }
    pb::TerminalActivityServerFrame {
        payload: Some(pb::terminal_activity_server_frame::Payload::Changes(
            pb::TerminalSessionActivityChanges {
                sessions,
                remote_sessions,
                removed_sessions: changes
                    .removed
                    .iter()
                    .map(|session| pb::HostSessionName::from(session.as_host_session()))
                    .collect(),
            },
        )),
    }
    .encode_to_vec()
}

/// The snapshot a frame leaves a client that held `previous`: a snapshot frame replaces it, and a
/// changes frame changes the sessions it knew.
pub fn decode_following(
    previous: &TerminalActivitySnapshot,
    encoded: &[u8],
) -> Result<TerminalActivitySnapshot, DecodeTerminalActivityError> {
    if encoded.len() > TERMINAL_ACTIVITY_FRAME_BYTES_MAX {
        return Err(DecodeTerminalActivityError);
    }
    let frame = pb::TerminalActivityServerFrame::decode(encoded)
        .map_err(|_| DecodeTerminalActivityError)?;
    let Some(pb::terminal_activity_server_frame::Payload::Changes(changes)) = frame.payload else {
        return decode_frame(frame);
    };
    let TerminalActivitySnapshot::Known(activities) = previous else {
        return Err(DecodeTerminalActivityError);
    };
    let local = changes
        .sessions
        .into_iter()
        .map(|activity| decode_activity(None, activity));
    let remote = changes.remote_sessions.into_iter().map(|remote| {
        let host = RemoteHost::try_new(remote.host).map_err(|_| DecodeTerminalActivityError)?;
        decode_activity(
            Some(host),
            remote.activity.ok_or(DecodeTerminalActivityError)?,
        )
    });
    let changes = TerminalSessionActivitiesChanges {
        upserted: local.chain(remote).collect::<Result<_, _>>()?,
        removed: changes
            .removed_sessions
            .into_iter()
            .map(decode_any_session)
            .collect::<Result<_, _>>()?,
    };
    activities
        .with_changes(changes)
        .map(TerminalActivitySnapshot::Known)
        .map_err(|_| DecodeTerminalActivityError)
}

fn encode_activity(
    session: &TerminalActivitySession,
    activity: &TerminalSessionActivity,
) -> pb::TerminalSessionActivity {
    pb::TerminalSessionActivity {
        session_name: session.name().to_string(),
        attention: activity
            .attention
            .map(|attention| pb::TerminalAttentionVersion {
                generation: attention.generation(),
                revision: attention.revision(),
            }),
        title: activity.title.as_ref().map(ToString::to_string),
        tool: activity
            .tool
            .map_or(pb::TerminalTool::Unspecified, encode_tool)
            .into(),
    }
}

#[must_use]
pub const fn encode_tool(tool: TerminalTool) -> pb::TerminalTool {
    match tool {
        TerminalTool::Pwf => pb::TerminalTool::Pwf,
        TerminalTool::Gtl => pb::TerminalTool::Gtl,
    }
}

/// The tool `raw` names; none when unspecified or a value this build does not know.
#[must_use]
pub fn decode_tool(raw: i32) -> Option<TerminalTool> {
    match pb::TerminalTool::try_from(raw).ok()? {
        pb::TerminalTool::Pwf => Some(TerminalTool::Pwf),
        pb::TerminalTool::Gtl => Some(TerminalTool::Gtl),
        pb::TerminalTool::Unspecified => None,
    }
}

/// A snapshot frame; changes frames need [`decode_following`].
pub fn decode(encoded: &[u8]) -> Result<TerminalActivitySnapshot, DecodeTerminalActivityError> {
    if encoded.len() > TERMINAL_ACTIVITY_FRAME_BYTES_MAX {
        return Err(DecodeTerminalActivityError);
    }
    let frame = pb::TerminalActivityServerFrame::decode(encoded)
        .map_err(|_| DecodeTerminalActivityError)?;
    decode_frame(frame)
}

fn decode_frame(
    frame: pb::TerminalActivityServerFrame,
) -> Result<TerminalActivitySnapshot, DecodeTerminalActivityError> {
    let snapshot = match frame.payload.ok_or(DecodeTerminalActivityError)? {
        pb::terminal_activity_server_frame::Payload::Unsupported(true) => {
            TerminalActivitySnapshot::Unsupported
        }
        pb::terminal_activity_server_frame::Payload::Unavailable(true) => {
            TerminalActivitySnapshot::Unavailable
        }
        pb::terminal_activity_server_frame::Payload::Sessions(activities) => {
            let local = activities
                .sessions
                .into_iter()
                .map(|activity| decode_activity(None, activity));
            let remote = activities.remote_sessions.into_iter().map(|remote| {
                let host =
                    RemoteHost::try_new(remote.host).map_err(|_| DecodeTerminalActivityError)?;
                decode_activity(
                    Some(host),
                    remote.activity.ok_or(DecodeTerminalActivityError)?,
                )
            });
            TerminalActivitySnapshot::Known(
                TerminalSessionActivities::try_new(
                    local.chain(remote).collect::<Result<Vec<_>, _>>()?,
                )
                .map_err(|_| DecodeTerminalActivityError)?,
            )
        }
        _ => return Err(DecodeTerminalActivityError),
    };
    Ok(snapshot)
}

fn decode_activity(
    host: Option<RemoteHost>,
    activity: pb::TerminalSessionActivity,
) -> Result<(TerminalActivitySession, TerminalSessionActivity), DecodeTerminalActivityError> {
    let name = decode_name(activity.session_name)?;
    let session = match host {
        None => TerminalActivitySession::local(name),
        Some(host) => TerminalActivitySession::remote(host, name),
    };
    let attention = activity
        .attention
        .map(|attention| TerminalAttentionVersion::new(attention.generation, attention.revision));
    let title = activity
        .title
        .map(TerminalTitle::try_new)
        .transpose()
        .map_err(|_| DecodeTerminalActivityError)?;
    Ok((
        session,
        TerminalSessionActivity {
            attention,
            title,
            tool: decode_tool(activity.tool),
        },
    ))
}

fn decode_local_session(
    raw: String,
) -> Result<TerminalActivitySession, DecodeTerminalActivityError> {
    decode_name(raw).map(TerminalActivitySession::local)
}

/// A session on this machine, or on the host it names.
fn decode_any_session(
    session: pb::HostSessionName,
) -> Result<TerminalActivitySession, DecodeTerminalActivityError> {
    if session.host.is_some() {
        decode_remote_session(session)
    } else {
        decode_local_session(session.session_name)
    }
}

/// A remote entry must name its host.
fn decode_remote_session(
    session: pb::HostSessionName,
) -> Result<TerminalActivitySession, DecodeTerminalActivityError> {
    let host = RemoteHost::try_new(session.host.ok_or(DecodeTerminalActivityError)?)
        .map_err(|_| DecodeTerminalActivityError)?;
    Ok(TerminalActivitySession::remote(
        host,
        decode_name(session.session_name)?,
    ))
}

fn decode_name(raw: String) -> Result<TerminalActivitySessionName, DecodeTerminalActivityError> {
    TerminalActivitySessionName::try_new(raw).map_err(|_| DecodeTerminalActivityError)
}

#[cfg(test)]
mod tests {
    use mimux_models::terminal_activity::{
        TERMINAL_ACTIVITY_REMOTE_SESSIONS_MAX, TERMINAL_ACTIVITY_SESSIONS_MAX,
    };

    use super::*;

    fn name(raw: &str) -> TerminalActivitySessionName {
        TerminalActivitySessionName::try_new(raw.to_owned()).unwrap()
    }

    fn local(raw: &str) -> TerminalActivitySession {
        TerminalActivitySession::local(name(raw))
    }

    fn remote(host: &str, raw: &str) -> TerminalActivitySession {
        TerminalActivitySession::remote(RemoteHost::try_new(host.to_owned()).unwrap(), name(raw))
    }

    fn subscribe_frame(
        subscriptions: pb::TerminalActivitySubscriptions,
    ) -> pb::TerminalActivityClientFrame {
        pb::TerminalActivityClientFrame {
            payload: Some(pb::terminal_activity_client_frame::Payload::Subscriptions(
                subscriptions,
            )),
        }
    }

    /// The longest text of repeated `unit` that `accepts` takes, up to `units_max` units.
    fn longest(unit: &str, units_max: usize, accepts: impl Fn(String) -> bool) -> String {
        (1..=units_max)
            .rev()
            .map(|count| unit.repeat(count))
            .find(|text| accepts(text.clone()))
            .unwrap()
    }

    #[test]
    fn activities_round_trip_without_inventing_attention_titles_or_tools() {
        let sessions = TerminalSessionActivities::try_new([
            (
                local("work"),
                TerminalSessionActivity {
                    attention: Some(TerminalAttentionVersion::new(19, 2)),
                    title: TerminalTitle::from_text("pwf"),
                    tool: Some(TerminalTool::Pwf),
                },
            ),
            (local("work-1"), TerminalSessionActivity::default()),
            (
                remote("notebook", "work"),
                TerminalSessionActivity {
                    attention: Some(TerminalAttentionVersion::new(7, 0)),
                    title: TerminalTitle::from_text("vim"),
                    tool: None,
                },
            ),
        ])
        .unwrap();
        let snapshot = TerminalActivitySnapshot::Known(sessions.clone());
        assert_eq!(decode(&encode(&snapshot)).unwrap(), snapshot);

        let following = TerminalSessionActivities::try_new([
            (
                local("work"),
                TerminalSessionActivity {
                    attention: Some(TerminalAttentionVersion::new(19, 3)),
                    title: TerminalTitle::from_text("\u{2733} Fix bug"),
                    tool: None,
                },
            ),
            (local("work-1"), TerminalSessionActivity::default()),
            (
                remote("notebook", "notes"),
                TerminalSessionActivity {
                    attention: None,
                    title: TerminalTitle::from_text("vim"),
                    tool: None,
                },
            ),
        ])
        .unwrap();
        let changes = TerminalSessionActivitiesChanges::between(&sessions, &following);
        let frame = encode_changes(&changes);
        assert_eq!(
            decode_following(&snapshot, &frame).unwrap(),
            TerminalActivitySnapshot::Known(following.clone())
        );
        assert!(
            decode_following(&TerminalActivitySnapshot::Unavailable, &frame).is_err(),
            "changes need the sessions they change"
        );
        assert!(decode(&frame).is_err());
        assert_eq!(
            decode_following(
                &TerminalActivitySnapshot::Known(following),
                &encode(&snapshot)
            )
            .unwrap(),
            snapshot,
            "a snapshot frame replaces what the client held"
        );
    }

    #[test]
    fn subscriptions_ask_for_changes_and_frames_of_older_clients_do_not() {
        let subscriptions =
            TerminalActivitySubscriptions::try_new(vec![local("work")], None).unwrap();
        let decoded = decode_client_frame(&encode_client(TerminalActivityClientFrame::Subscribe(
            subscriptions.clone(),
        )))
        .unwrap();
        assert!(decoded.accepts_changes);
        let legacy = subscribe_frame(pb::TerminalActivitySubscriptions {
            session_names: vec!["work".to_owned()],
            ..pb::TerminalActivitySubscriptions::default()
        });
        let decoded = decode_client_frame(&legacy.encode_to_vec()).unwrap();
        assert!(!decoded.accepts_changes);
        assert_eq!(
            decoded.frame,
            TerminalActivityClientFrame::Subscribe(subscriptions)
        );
    }

    #[test]
    fn a_host_subscription_names_only_the_hosts_own_sessions_and_asks_for_them_alone() {
        let subscriptions = TerminalActivitySubscriptions::try_new(
            vec![local("work"), remote("studio", "lab"), local("notes")],
            Some(local("notes")),
        )
        .unwrap();
        let decoded = decode_client_frame(&encode_host_subscription(&subscriptions)).unwrap();
        assert!(decoded.accepts_changes);
        assert!(decoded.subscribed_sessions_only);
        assert_eq!(
            decoded.frame,
            TerminalActivityClientFrame::Subscribe(
                TerminalActivitySubscriptions::try_new(
                    vec![local("work"), local("notes")],
                    Some(local("notes"))
                )
                .unwrap()
            )
        );
        let viewing_elsewhere = TerminalActivitySubscriptions::try_new(
            vec![local("work"), remote("studio", "lab")],
            Some(remote("studio", "lab")),
        )
        .unwrap();
        let decoded = decode_client_frame(&encode_host_subscription(&viewing_elsewhere)).unwrap();
        assert_eq!(
            decoded.frame,
            TerminalActivityClientFrame::Subscribe(
                TerminalActivitySubscriptions::try_new(vec![local("work")], None).unwrap()
            )
        );
    }

    #[test]
    fn relayed_frames_share_one_history_and_decode_as_sent() {
        let snapshots = (0..32_u64).map(|revision| {
            TerminalActivitySnapshot::Known(
                TerminalSessionActivities::try_new([(
                    local("work"),
                    TerminalSessionActivity {
                        attention: Some(TerminalAttentionVersion::new(7, revision)),
                        title: TerminalTitle::from_text(&format!("cargo test ({revision} of 32)")),
                        tool: None,
                    },
                )])
                .unwrap(),
            )
        });
        let mut deflater = TerminalActivityFrameDeflater::default();
        let mut inflater = TerminalActivityFrameInflater::default();
        let mut previous = TerminalActivitySnapshot::Unavailable;
        let mut relayed_bytes = Vec::new();
        for snapshot in snapshots {
            let raw = encode(&snapshot);
            let relayed = deflater.deflate(raw.clone()).unwrap();
            relayed_bytes.push((relayed.len(), raw.len()));
            previous = decode_following(&previous, &inflater.inflate(relayed).unwrap()).unwrap();
            assert_eq!(previous, snapshot);
        }
        let (relayed, raw) = relayed_bytes[31];
        assert!(relayed * 2 < raw, "{relayed} of {raw} bytes");
        let tiny = encode(&TerminalActivitySnapshot::Unavailable);
        assert_eq!(deflater.deflate(tiny.clone()).unwrap(), tiny);
    }

    #[test]
    fn relayed_frames_without_their_history_or_nested_are_rejected() {
        let frame = encode(&TerminalActivitySnapshot::Known(
            TerminalSessionActivities::try_new([(
                local("work"),
                TerminalSessionActivity {
                    attention: Some(TerminalAttentionVersion::new(7, 1)),
                    title: TerminalTitle::from_text("cargo test"),
                    tool: None,
                },
            )])
            .unwrap(),
        ));
        let mut deflater = TerminalActivityFrameDeflater::default();
        let first = deflater.deflate(frame.clone()).unwrap();
        let second = deflater.deflate(frame).unwrap();
        assert!(
            TerminalActivityFrameInflater::default()
                .inflate(second)
                .is_err()
        );
        let nested = TerminalActivityFrameDeflater::default()
            .deflate(first)
            .unwrap();
        assert!(
            TerminalActivityFrameInflater::default()
                .inflate(nested)
                .is_err()
        );
    }

    #[test]
    fn older_peers_see_only_this_machines_sessions_in_their_fields() {
        let snapshot = TerminalActivitySnapshot::Known(
            TerminalSessionActivities::try_new([
                (local("work"), TerminalSessionActivity::default()),
                (
                    remote("notebook", "work"),
                    TerminalSessionActivity::default(),
                ),
            ])
            .unwrap(),
        );
        let activities =
            match pb::TerminalActivityServerFrame::decode(encode(&snapshot).as_slice())
                .unwrap()
                .payload
            {
                Some(pb::terminal_activity_server_frame::Payload::Sessions(activities)) => {
                    Some(activities)
                }
                _ => None,
            }
            .unwrap();
        let names = |sessions: &[pb::TerminalSessionActivity]| {
            sessions
                .iter()
                .map(|session| session.session_name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&activities.sessions), ["work"]);
        assert_eq!(activities.remote_sessions.len(), 1);
        assert_eq!(activities.remote_sessions[0].host, "notebook");

        let subscriptions = TerminalActivitySubscriptions::try_new(
            vec![local("work"), remote("notebook", "work")],
            Some(remote("notebook", "work")),
        )
        .unwrap();
        let encoded = encode_client(TerminalActivityClientFrame::Subscribe(
            subscriptions.clone(),
        ));
        let fields = match pb::TerminalActivityClientFrame::decode(encoded.as_slice())
            .unwrap()
            .payload
        {
            Some(pb::terminal_activity_client_frame::Payload::Subscriptions(fields)) => {
                Some(fields)
            }
            _ => None,
        }
        .unwrap();
        assert_eq!(fields.session_names, ["work"]);
        assert_eq!(fields.viewed_session_name, None);
        assert_eq!(
            decode_client(&encoded).unwrap(),
            TerminalActivityClientFrame::Subscribe(subscriptions)
        );
        let legacy = subscribe_frame(pb::TerminalActivitySubscriptions {
            session_names: vec!["work".to_owned()],
            viewed_session_name: Some("work".to_owned()),
            ..Default::default()
        });
        assert_eq!(
            decode_client(&legacy.encode_to_vec()).unwrap(),
            TerminalActivityClientFrame::Subscribe(
                TerminalActivitySubscriptions::try_new(vec![local("work")], Some(local("work")))
                    .unwrap()
            )
        );
    }

    #[test]
    fn tools_a_build_does_not_know_read_as_none() {
        let frame = |tool: i32| pb::TerminalActivityServerFrame {
            payload: Some(pb::terminal_activity_server_frame::Payload::Sessions(
                pb::TerminalSessionActivities {
                    sessions: vec![pb::TerminalSessionActivity {
                        session_name: "work".to_owned(),
                        attention: None,
                        title: None,
                        tool,
                    }],
                    remote_sessions: Vec::new(),
                },
            )),
        };
        let tool = |raw: i32| {
            let TerminalActivitySnapshot::Known(activities) =
                decode(&frame(raw).encode_to_vec()).unwrap()
            else {
                return Err("the frame names no sessions");
            };
            Ok(activities
                .get(&local("work"))
                .and_then(|activity| activity.tool))
        };
        assert_eq!(
            tool(pb::TerminalTool::Gtl.into()),
            Ok(Some(TerminalTool::Gtl))
        );
        assert_eq!(tool(pb::TerminalTool::Unspecified.into()), Ok(None));
        assert_eq!(tool(99), Ok(None));
    }

    #[test]
    fn rejects_titles_outside_their_printable_form() {
        let frame = pb::TerminalActivityServerFrame {
            payload: Some(pb::terminal_activity_server_frame::Payload::Sessions(
                pb::TerminalSessionActivities {
                    sessions: vec![pb::TerminalSessionActivity {
                        session_name: "work".to_owned(),
                        attention: None,
                        title: Some("Fix\u{7}bug".to_owned()),
                        tool: pb::TerminalTool::Unspecified.into(),
                    }],
                    remote_sessions: Vec::new(),
                },
            )),
        };
        assert!(decode(&frame.encode_to_vec()).is_err());
    }

    #[test]
    fn subscriptions_carry_the_viewed_session_only_when_it_is_subscribed() {
        for viewed in [local("work"), remote("notebook", "work")] {
            let subscriptions = TerminalActivitySubscriptions::try_new(
                vec![local("work"), remote("notebook", "work")],
                Some(viewed),
            )
            .unwrap();
            let encoded = encode_client(TerminalActivityClientFrame::Subscribe(
                subscriptions.clone(),
            ));
            assert_eq!(
                decode_client(&encoded).unwrap(),
                TerminalActivityClientFrame::Subscribe(subscriptions)
            );
        }
        let remote_work = pb::HostSessionName {
            host: Some("notebook".to_owned()),
            session_name: "work".to_owned(),
        };
        for invalid in [
            pb::TerminalActivitySubscriptions {
                session_names: vec!["work".to_owned()],
                viewed_session_name: Some("other".to_owned()),
                ..Default::default()
            },
            pb::TerminalActivitySubscriptions {
                session_names: vec!["work".to_owned()],
                viewed_remote_session: Some(remote_work.clone()),
                ..Default::default()
            },
            pb::TerminalActivitySubscriptions {
                session_names: vec!["work".to_owned()],
                viewed_session_name: Some("work".to_owned()),
                remote_sessions: vec![remote_work.clone()],
                viewed_remote_session: Some(remote_work),
                accepts_changes: true,
                subscribed_sessions_only: false,
            },
        ] {
            assert!(decode_client(&subscribe_frame(invalid).encode_to_vec()).is_err());
        }
    }

    #[test]
    fn rejects_ambiguous_session_identity_and_excessive_subscriptions() {
        let remote_named = |host: Option<&str>, name: &str| pb::HostSessionName {
            host: host.map(str::to_owned),
            session_name: name.to_owned(),
        };
        for (names, remote_sessions) in [
            (vec!["bad.name".to_owned()], Vec::new()),
            (vec!["work".to_owned(); 2], Vec::new()),
            (
                (0..=mimux_models::PROFILE_TERMINAL_TABS_MAX)
                    .map(|index| format!("work-{index}"))
                    .collect(),
                Vec::new(),
            ),
            (
                (0..mimux_models::PROFILE_TERMINAL_TABS_MAX)
                    .map(|index| format!("work-{index}"))
                    .collect(),
                vec![remote_named(Some("notebook"), "work")],
            ),
            (Vec::new(), vec![remote_named(None, "work")]),
            (
                Vec::new(),
                vec![remote_named(Some("-oProxyCommand"), "work")],
            ),
            (Vec::new(), vec![remote_named(Some("notebook"), "bad.name")]),
            (Vec::new(), vec![remote_named(Some("notebook"), "work"); 2]),
        ] {
            let frame = subscribe_frame(pb::TerminalActivitySubscriptions {
                session_names: names,
                remote_sessions,
                ..Default::default()
            });
            assert!(decode_client(&frame.encode_to_vec()).is_err());
        }
        let activity = |name: &str| pb::TerminalSessionActivity {
            session_name: name.to_owned(),
            attention: None,
            title: None,
            tool: pb::TerminalTool::Unspecified.into(),
        };
        for activities in [
            pb::TerminalSessionActivities {
                sessions: vec![activity("work"); 2],
                remote_sessions: Vec::new(),
            },
            pb::TerminalSessionActivities {
                sessions: Vec::new(),
                remote_sessions: vec![
                    pb::RemoteTerminalSessionActivity {
                        host: "notebook".to_owned(),
                        activity: Some(activity("work")),
                    };
                    2
                ],
            },
            pb::TerminalSessionActivities {
                sessions: Vec::new(),
                remote_sessions: vec![pb::RemoteTerminalSessionActivity {
                    host: "notebook".to_owned(),
                    activity: None,
                }],
            },
            pb::TerminalSessionActivities {
                sessions: Vec::new(),
                remote_sessions: vec![pb::RemoteTerminalSessionActivity {
                    host: String::new(),
                    activity: Some(activity("work")),
                }],
            },
        ] {
            let frame = pb::TerminalActivityServerFrame {
                payload: Some(pb::terminal_activity_server_frame::Payload::Sessions(
                    activities,
                )),
            };
            assert!(decode(&frame.encode_to_vec()).is_err());
        }
    }

    #[test]
    fn the_largest_subscriptions_and_snapshots_fit_their_frames() {
        let host = longest("h", 1024, |host| RemoteHost::try_new(host).is_ok());
        let name_text = longest("n", 1024, |name| {
            TerminalActivitySessionName::try_new(name).is_ok()
        });
        let session_name = |index: usize| {
            let suffix = format!("-{index}");
            name(&format!(
                "{}{suffix}",
                &name_text[..name_text.len() - suffix.len()]
            ))
        };
        let remote_session = |index| {
            TerminalActivitySession::remote(
                RemoteHost::try_new(host.clone()).unwrap(),
                session_name(index),
            )
        };
        let sessions: Vec<_> = (0..mimux_models::PROFILE_TERMINAL_TABS_MAX)
            .map(remote_session)
            .collect();
        let viewed = sessions.last().cloned();
        let encoded = encode_client(TerminalActivityClientFrame::Subscribe(
            TerminalActivitySubscriptions::try_new(sessions, viewed).unwrap(),
        ));
        assert!(encoded.len() <= TERMINAL_ACTIVITY_CLIENT_FRAME_BYTES_MAX);
        assert!(decode_client(&encoded).is_ok());

        let title = longest("\u{1f980}", 1024, |title| {
            TerminalTitle::try_new(title).is_ok()
        });
        let activity = || TerminalSessionActivity {
            attention: Some(TerminalAttentionVersion::new(u64::MAX, u64::MAX)),
            title: Some(TerminalTitle::try_new(title.clone()).unwrap()),
            tool: Some(TerminalTool::Gtl),
        };
        let snapshot = TerminalActivitySnapshot::Known(
            TerminalSessionActivities::try_new(
                (0..TERMINAL_ACTIVITY_SESSIONS_MAX)
                    .map(|index| TerminalActivitySession::local(session_name(index)))
                    .chain((0..TERMINAL_ACTIVITY_REMOTE_SESSIONS_MAX).map(remote_session))
                    .map(|session| (session, activity())),
            )
            .unwrap(),
        );
        let encoded = encode(&snapshot);
        assert!(encoded.len() <= TERMINAL_ACTIVITY_FRAME_BYTES_MAX);
        assert_eq!(decode(&encoded).unwrap(), snapshot);
    }
}
