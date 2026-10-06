use mimux_models::terminal_activity::{
    TerminalActivitySessionName, TerminalActivitySnapshot, TerminalActivitySubscriptions,
    TerminalAttentionVersion, TerminalSessionActivities, TerminalSessionActivity, TerminalTitle,
};
use prost::Message as _;
use thiserror::Error;

use crate::pb;

pub const TERMINAL_ACTIVITY_FRAME_BYTES_MAX: usize = 1024 * 1024;
pub const TERMINAL_ACTIVITY_CLIENT_FRAME_BYTES_MAX: usize = 8192;

#[derive(Debug, Error)]
#[error("invalid terminal activity frame")]
pub struct DecodeTerminalActivityError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalActivityClientFrame {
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
                .map(decode_name)
                .collect::<Result<Vec<_>, _>>()?;
            let viewed = subscriptions
                .viewed_session_name
                .map(decode_name)
                .transpose()?;
            Ok(TerminalActivityClientFrame::Subscribe(
                TerminalActivitySubscriptions::try_new(names, viewed)
                    .map_err(|_| DecodeTerminalActivityError)?,
            ))
        }
        Some(pb::terminal_activity_client_frame::Payload::Refresh(true)) => {
            Ok(TerminalActivityClientFrame::Refresh)
        }
        _ => Err(DecodeTerminalActivityError),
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
        TerminalActivitySnapshot::Known(sessions) => {
            let sessions = sessions
                .iter()
                .map(|(name, activity)| pb::TerminalSessionActivity {
                    session_name: name.to_string(),
                    attention: activity
                        .attention
                        .map(|attention| pb::TerminalAttentionVersion {
                            generation: attention.generation(),
                            revision: attention.revision(),
                        }),
                    title: activity.title.as_ref().map(ToString::to_string),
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

pub fn decode(encoded: &[u8]) -> Result<TerminalActivitySnapshot, DecodeTerminalActivityError> {
    if encoded.len() > TERMINAL_ACTIVITY_FRAME_BYTES_MAX {
        return Err(DecodeTerminalActivityError);
    }
    let frame = pb::TerminalActivityServerFrame::decode(encoded)
        .map_err(|_| DecodeTerminalActivityError)?;
    let snapshot = match frame.payload.ok_or(DecodeTerminalActivityError)? {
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
                    let name = decode_name(session.session_name)?;
                    let attention = session.attention.map(|attention| {
                        TerminalAttentionVersion::new(attention.generation, attention.revision)
                    });
                    let title = session
                        .title
                        .map(TerminalTitle::try_new)
                        .transpose()
                        .map_err(|_| DecodeTerminalActivityError)?;
                    Ok((name, TerminalSessionActivity { attention, title }))
                })
                .collect::<Result<Vec<_>, _>>()?;
            TerminalActivitySnapshot::Known(
                TerminalSessionActivities::try_new(entries)
                    .map_err(|_| DecodeTerminalActivityError)?,
            )
        }
        _ => return Err(DecodeTerminalActivityError),
    };
    Ok(snapshot)
}

fn decode_name(raw: String) -> Result<TerminalActivitySessionName, DecodeTerminalActivityError> {
    TerminalActivitySessionName::try_new(raw).map_err(|_| DecodeTerminalActivityError)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activities_round_trip_without_inventing_attention_or_titles() {
        let sessions = TerminalSessionActivities::try_new([
            (
                TerminalActivitySessionName::try_new("work".to_owned()).unwrap(),
                TerminalSessionActivity {
                    attention: Some(TerminalAttentionVersion::new(19, 2)),
                    title: TerminalTitle::from_text("\u{2733} Fix bug"),
                },
            ),
            (
                TerminalActivitySessionName::try_new("work-1".to_owned()).unwrap(),
                TerminalSessionActivity::default(),
            ),
        ])
        .unwrap();
        let snapshot = TerminalActivitySnapshot::Known(sessions);
        assert_eq!(decode(&encode(&snapshot)).unwrap(), snapshot);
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
                    }],
                },
            )),
        };
        assert!(decode(&frame.encode_to_vec()).is_err());
    }

    #[test]
    fn subscriptions_carry_the_viewed_session_only_when_it_is_subscribed() {
        let work = TerminalActivitySessionName::try_new("work".to_owned()).unwrap();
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
                            attention: None,
                            title: None,
                        };
                        2
                    ],
                },
            )),
        };
        assert!(decode(&frame.encode_to_vec()).is_err());
    }
}
