use mimux_models::{
    SessionName,
    terminal_activity::{
        TerminalActivitySnapshot, TerminalActivitySubscriptions, TerminalAttentionVersion,
        TerminalSessionActivities,
    },
};
use prost::Message as _;
use thiserror::Error;

use crate::pb;

pub const TERMINAL_ACTIVITY_FRAME_BYTES_MAX: usize = 1024 * 1024;
pub const TERMINAL_ACTIVITY_CLIENT_FRAME_BYTES_MAX: usize = 8192;

#[derive(Debug, Eq, PartialEq)]
pub enum TerminalActivityServerFrame {
    Snapshot(TerminalActivitySnapshot),
    Heartbeat,
}

#[derive(Debug, Error)]
#[error("invalid terminal activity frame")]
pub struct DecodeTerminalActivityError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalActivityClientFrame {
    HeartbeatAck,
    Refresh,
    Subscribe(TerminalActivitySubscriptions),
}

#[must_use]
pub fn encode_client(frame: TerminalActivityClientFrame) -> Vec<u8> {
    let payload = match frame {
        TerminalActivityClientFrame::Subscribe(subscriptions) => {
            pb::terminal_activity_client_frame::Payload::Subscriptions(
                pb::TerminalActivitySubscriptions {
                    session_names: subscriptions
                        .names()
                        .iter()
                        .map(ToString::to_string)
                        .collect(),
                    viewed_session_name: subscriptions.viewed().map(ToString::to_string),
                },
            )
        }
        TerminalActivityClientFrame::HeartbeatAck => {
            pb::terminal_activity_client_frame::Payload::HeartbeatAck(true)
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
    if encoded.len() > TERMINAL_ACTIVITY_CLIENT_FRAME_BYTES_MAX {
        return Err(DecodeTerminalActivityError);
    }
    let frame = pb::TerminalActivityClientFrame::decode(encoded)
        .map_err(|_| DecodeTerminalActivityError)?;
    match frame.payload {
        Some(pb::terminal_activity_client_frame::Payload::Subscriptions(subscriptions)) => {
            let names = subscriptions
                .session_names
                .into_iter()
                .map(|name| decode_name(&name))
                .collect::<Result<Vec<_>, _>>()?;
            let viewed = subscriptions
                .viewed_session_name
                .as_deref()
                .map(decode_name)
                .transpose()?;
            Ok(TerminalActivityClientFrame::Subscribe(
                TerminalActivitySubscriptions::try_new(names, viewed)
                    .map_err(|_| DecodeTerminalActivityError)?,
            ))
        }
        Some(pb::terminal_activity_client_frame::Payload::HeartbeatAck(true)) => {
            Ok(TerminalActivityClientFrame::HeartbeatAck)
        }
        Some(pb::terminal_activity_client_frame::Payload::Refresh(true)) => {
            Ok(TerminalActivityClientFrame::Refresh)
        }
        _ => Err(DecodeTerminalActivityError),
    }
}

#[must_use]
pub fn encode(frame: &TerminalActivityServerFrame) -> Vec<u8> {
    let payload = match frame {
        TerminalActivityServerFrame::Heartbeat => {
            pb::terminal_activity_server_frame::Payload::Heartbeat(true)
        }
        TerminalActivityServerFrame::Snapshot(TerminalActivitySnapshot::Unsupported) => {
            pb::terminal_activity_server_frame::Payload::Unsupported(true)
        }
        TerminalActivityServerFrame::Snapshot(TerminalActivitySnapshot::Unavailable) => {
            pb::terminal_activity_server_frame::Payload::Unavailable(true)
        }
        TerminalActivityServerFrame::Snapshot(TerminalActivitySnapshot::Known(sessions)) => {
            let sessions = sessions
                .iter()
                .map(|(name, activity)| pb::TerminalSessionActivity {
                    session_name: name.to_string(),
                    attention: activity.map(|attention| pb::TerminalAttentionVersion {
                        generation: attention.generation(),
                        revision: attention.revision(),
                    }),
                })
                .collect();
            pb::terminal_activity_server_frame::Payload::Sessions(pb::TerminalSessionActivities {
                sessions,
            })
        }
    };
    pb::TerminalActivityServerFrame {
        payload: Some(payload),
    }
    .encode_to_vec()
}

pub fn decode(encoded: &[u8]) -> Result<TerminalActivityServerFrame, DecodeTerminalActivityError> {
    if encoded.len() > TERMINAL_ACTIVITY_FRAME_BYTES_MAX {
        return Err(DecodeTerminalActivityError);
    }
    let frame = pb::TerminalActivityServerFrame::decode(encoded)
        .map_err(|_| DecodeTerminalActivityError)?;
    let snapshot = match frame.payload.ok_or(DecodeTerminalActivityError)? {
        pb::terminal_activity_server_frame::Payload::Heartbeat(true) => {
            return Ok(TerminalActivityServerFrame::Heartbeat);
        }
        pb::terminal_activity_server_frame::Payload::Unsupported(true) => {
            TerminalActivitySnapshot::Unsupported
        }
        pb::terminal_activity_server_frame::Payload::Unavailable(true) => {
            TerminalActivitySnapshot::Unavailable
        }
        pb::terminal_activity_server_frame::Payload::Sessions(sessions) => {
            let entries = sessions
                .sessions
                .into_iter()
                .map(|session| {
                    let name = decode_name(&session.session_name)?;
                    let attention = session.attention.map(|attention| {
                        TerminalAttentionVersion::new(attention.generation, attention.revision)
                    });
                    Ok((name, attention))
                })
                .collect::<Result<Vec<_>, _>>()?;
            TerminalActivitySnapshot::Known(
                TerminalSessionActivities::try_new(entries)
                    .map_err(|_| DecodeTerminalActivityError)?,
            )
        }
        _ => return Err(DecodeTerminalActivityError),
    };
    Ok(TerminalActivityServerFrame::Snapshot(snapshot))
}

fn decode_name(raw: &str) -> Result<SessionName, DecodeTerminalActivityError> {
    let name = SessionName::try_new(raw).map_err(|_| DecodeTerminalActivityError)?;
    if name.as_ref() != raw {
        return Err(DecodeTerminalActivityError);
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attention_versions_round_trip_without_inventing_activity_for_unobserved_sessions() {
        let sessions = TerminalSessionActivities::try_new([
            (
                SessionName::try_new("work").unwrap(),
                Some(TerminalAttentionVersion::new(19, 2)),
            ),
            (SessionName::try_new("work-1").unwrap(), None),
        ])
        .unwrap();
        let frame =
            TerminalActivityServerFrame::Snapshot(TerminalActivitySnapshot::Known(sessions));
        assert_eq!(decode(&encode(&frame)).unwrap(), frame);
    }

    #[test]
    fn subscriptions_carry_the_viewed_session_only_when_it_is_subscribed() {
        let work = SessionName::try_new("work").unwrap();
        let subscriptions =
            TerminalActivitySubscriptions::try_new(vec![work.clone()], Some(work.clone())).unwrap();
        let encoded = encode_client(TerminalActivityClientFrame::Subscribe(
            subscriptions.clone(),
        ));
        assert_eq!(
            decode_client(&encoded).unwrap(),
            TerminalActivityClientFrame::Subscribe(subscriptions)
        );
        let frame = pb::TerminalActivityClientFrame {
            payload: Some(pb::terminal_activity_client_frame::Payload::Subscriptions(
                pb::TerminalActivitySubscriptions {
                    session_names: vec!["work".to_owned()],
                    viewed_session_name: Some("other".to_owned()),
                },
            )),
        };
        assert!(decode_client(&frame.encode_to_vec()).is_err());
    }

    #[test]
    fn rejects_ambiguous_session_identity_and_excessive_subscriptions() {
        for names in [
            vec!["bad.name".to_owned()],
            vec!["work".to_owned(); 2],
            (0..=mimux_models::PROFILE_TERMINAL_TABS_MAX)
                .map(|index| format!("work-{index}"))
                .collect(),
        ] {
            let frame = pb::TerminalActivityClientFrame {
                payload: Some(pb::terminal_activity_client_frame::Payload::Subscriptions(
                    pb::TerminalActivitySubscriptions {
                        session_names: names,
                        viewed_session_name: None,
                    },
                )),
            };
            assert!(decode_client(&frame.encode_to_vec()).is_err());
        }
        let frame = pb::TerminalActivityServerFrame {
            payload: Some(pb::terminal_activity_server_frame::Payload::Sessions(
                pb::TerminalSessionActivities {
                    sessions: vec![
                        pb::TerminalSessionActivity {
                            session_name: "work".to_owned(),
                            attention: None
                        };
                        2
                    ],
                },
            )),
        };
        assert!(decode(&frame.encode_to_vec()).is_err());
    }
}
