//! The quake's agents that need the owner as `Quake1` carries them to Mimux Shell: the
//! `Attention` property, and the `AnswerAgent` and `ShowAgent` requests that act on one of its
//! entries. [The extension's guide](../../../../docs/agents/gnome-shell.md#contract) owns the
//! contract.

use gtk4::glib::{self, VariantDict, prelude::*};
use mimux_models::agents::{AgentActivityRevision, AgentAnswer, SessionMark};

use crate::window_shell::agents::desk_attention::{
    DeskAttention, DeskAttentionEntry, DeskAttentionId, DeskAttentionKind,
};

/// The `Attention` property: `a{sv}` with `mark`, `needs-owner`, `failed`, or empty while
/// nothing needs the owner, `entries`, `aa{sv}` in the inbox's order, and `available`, false
/// while the quake cannot say what waits, as without its server.
#[must_use]
pub fn attention_variant(attention: &DeskAttention) -> glib::Variant {
    let dict = VariantDict::new(None);
    dict.insert(
        "mark",
        match attention.mark {
            Some(SessionMark::NeedsOwner) => "needs-owner",
            Some(SessionMark::Failed) => "failed",
            Some(SessionMark::Attention | SessionMark::Finished) | None => "",
        },
    );
    let entries = attention.entries.iter().map(entry_variant);
    dict.insert_value(
        "entries",
        &glib::Variant::array_from_iter_with_type(glib::VariantTy::VARDICT, entries),
    );
    dict.insert("available", attention.available);
    dict.end()
}

/// One entry: `id`, `revision`, `session`, a companion’s `tab-session`, `host` (empty on this
/// machine), `maker`, `title`, `kind` (`permission`, `question`, or `failed`), `detail`, `since-ms`
/// since the Unix epoch, `answers` as `a(ss)` of an answer's key and label, and `answer-typed`.
fn entry_variant(entry: &DeskAttentionEntry) -> glib::Variant {
    let dict = VariantDict::new(None);
    dict.insert("id", entry.id.as_str());
    dict.insert("revision", entry.revision.get());
    dict.insert("session", entry.session.name().to_string());
    if let Some(base) = entry.session.companion_base() {
        dict.insert("tab-session", base.name().to_string());
    }
    dict.insert(
        "host",
        entry
            .session
            .host()
            .map_or_else(String::new, |host| host.as_ref().to_owned()),
    );
    dict.insert("maker", entry.harness.agent_name());
    dict.insert("title", entry.title.as_str());
    dict.insert(
        "kind",
        match entry.kind {
            DeskAttentionKind::Permission => "permission",
            DeskAttentionKind::Question => "question",
            DeskAttentionKind::Failed => "failed",
        },
    );
    dict.insert("detail", entry.detail.as_str());
    dict.insert("since-ms", entry.since.unix_micros().div_euclid(1000));
    let answers: Vec<(String, String)> = entry
        .answers
        .iter()
        .filter_map(|choice| Some((answer_key(&choice.answer)?, choice.label.clone())))
        .collect();
    dict.insert_value("answers", &answers.to_variant());
    dict.insert("answer-typed", entry.answer_typed);
    dict.end()
}

fn answer_key(answer: &AgentAnswer) -> Option<String> {
    match answer {
        AgentAnswer::AllowOnce => Some("allow-once".to_owned()),
        AgentAnswer::Deny => Some("deny".to_owned()),
        AgentAnswer::Retry => Some("retry".to_owned()),
        AgentAnswer::Option(index) => Some(format!("option-{index}")),
        AgentAnswer::Questions(_) => None,
    }
}

fn parse_answer_key(key: &str) -> Option<AgentAnswer> {
    match key {
        "allow-once" => Some(AgentAnswer::AllowOnce),
        "deny" => Some(AgentAnswer::Deny),
        "retry" => Some(AgentAnswer::Retry),
        _ => key
            .strip_prefix("option-")
            .and_then(|index| index.parse().ok())
            .map(AgentAnswer::Option),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum AttentionRequestError {
    #[error("an attention request is a dictionary naming an entry's `id`")]
    Malformed,
    #[error("an answer names its entry's `revision` and an `answer` the entry lists")]
    Answer,
}

/// An `AnswerAgent` call: the entry, the revision of the wait it answers, and the answer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AttentionAnswer {
    pub id: DeskAttentionId,
    pub revision: AgentActivityRevision,
    pub answer: AgentAnswer,
}

impl AttentionAnswer {
    pub fn from_variant(request: &glib::Variant) -> Result<Self, AttentionRequestError> {
        let dict = request_dict(request)?;
        let id = entry_id(&dict)?;
        let revision = dict
            .lookup::<u64>("revision")
            .ok()
            .flatten()
            .ok_or(AttentionRequestError::Answer)?;
        let answer = dict
            .lookup::<String>("answer")
            .ok()
            .flatten()
            .as_deref()
            .and_then(parse_answer_key)
            .ok_or(AttentionRequestError::Answer)?;
        Ok(Self {
            id,
            revision: AgentActivityRevision::new(revision),
            answer,
        })
    }
}

/// The entry a `ShowAgent` call names.
pub fn shown_entry(request: &glib::Variant) -> Result<DeskAttentionId, AttentionRequestError> {
    entry_id(&request_dict(request)?)
}

fn request_dict(request: &glib::Variant) -> Result<VariantDict, AttentionRequestError> {
    if request.type_().as_str() != "a{sv}" {
        return Err(AttentionRequestError::Malformed);
    }
    Ok(VariantDict::new(Some(request)))
}

fn entry_id(dict: &VariantDict) -> Result<DeskAttentionId, AttentionRequestError> {
    dict.lookup::<String>("id")
        .ok()
        .flatten()
        .and_then(DeskAttentionId::from_request)
        .ok_or(AttentionRequestError::Malformed)
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        HostSession, RemoteHost, SessionName,
        agents::{AgentHarness, AgentTime},
    };

    use super::*;
    use crate::window_shell::agents::AgentAnswerChoice;

    fn request(text: &str) -> glib::Variant {
        glib::Variant::parse(Some(glib::VariantTy::VARDICT), text).unwrap()
    }

    fn choice(label: &str, answer: AgentAnswer) -> AgentAnswerChoice {
        AgentAnswerChoice {
            label: label.to_owned(),
            answer,
            suggested: false,
        }
    }

    #[test]
    fn the_property_lists_each_entry_with_its_answers_and_mark() {
        let id = DeskAttentionId::from_request("gus/claude/c-1".to_owned()).unwrap();
        let attention = DeskAttention {
            mark: Some(SessionMark::NeedsOwner),
            entries: vec![DeskAttentionEntry {
                id: id.clone(),
                revision: AgentActivityRevision::new(7),
                session: HostSession::remote(
                    RemoteHost::try_new("gus".to_owned()).unwrap(),
                    SessionName::try_new("scratch-work".to_owned()).unwrap(),
                ),
                harness: AgentHarness::ClaudeCode,
                title: "Refactor".to_owned(),
                kind: DeskAttentionKind::Permission,
                detail: "just test".to_owned(),
                since: AgentTime::from_unix_micros(5_000_123),
                answers: vec![
                    choice("Allow once", AgentAnswer::AllowOnce),
                    choice("Deny", AgentAnswer::Deny),
                ],
                answer_typed: false,
            }],
            available: true,
        };
        let variant = attention_variant(&attention);
        assert_eq!(variant.type_().as_str(), "a{sv}");
        let dict = VariantDict::new(Some(&variant));
        assert_eq!(
            dict.lookup::<String>("mark").unwrap().as_deref(),
            Some("needs-owner")
        );
        let entries = dict.lookup_value("entries", None).unwrap();
        assert_eq!(entries.type_().as_str(), "aa{sv}");
        let entry = VariantDict::new(Some(&entries.child_value(0)));
        assert_eq!(
            entry.lookup::<String>("id").unwrap().as_deref(),
            Some("gus/claude/c-1")
        );
        assert_eq!(entry.lookup::<u64>("revision").unwrap(), Some(7));
        assert_eq!(
            entry.lookup::<String>("session").unwrap().as_deref(),
            Some("scratch-work")
        );
        assert_eq!(
            entry.lookup::<String>("tab-session").unwrap().as_deref(),
            Some("work")
        );
        assert_eq!(
            entry.lookup::<String>("host").unwrap().as_deref(),
            Some("gus")
        );
        assert_eq!(
            entry.lookup::<String>("maker").unwrap().as_deref(),
            Some("Claude")
        );
        assert_eq!(entry.lookup::<i64>("since-ms").unwrap(), Some(5000));
        assert_eq!(
            entry.lookup::<Vec<(String, String)>>("answers").unwrap(),
            Some(vec![
                ("allow-once".to_owned(), "Allow once".to_owned()),
                ("deny".to_owned(), "Deny".to_owned()),
            ])
        );
        assert_eq!(entry.lookup::<bool>("answer-typed").unwrap(), Some(false));
        assert_eq!(dict.lookup::<bool>("available").unwrap(), Some(true));
        let empty = VariantDict::new(Some(&attention_variant(&DeskAttention::default())));
        assert_eq!(empty.lookup::<String>("mark").unwrap().as_deref(), Some(""));
        assert_eq!(empty.lookup::<bool>("available").unwrap(), Some(false));
    }

    #[test]
    fn answers_and_shows_parse_their_entry_and_refuse_malformed_requests() {
        assert_eq!(
            AttentionAnswer::from_variant(&request(
                "{'id': <'/codex/c-2'>, 'revision': <uint64 3>, 'answer': <'option-1'>}"
            )),
            Ok(AttentionAnswer {
                id: DeskAttentionId::from_request("/codex/c-2".to_owned()).unwrap(),
                revision: AgentActivityRevision::new(3),
                answer: AgentAnswer::Option(1),
            })
        );
        for malformed in [
            "{'revision': <uint64 3>, 'answer': <'deny'>}",
            "{'id': <'x'>, 'answer': <'deny'>}",
            "{'id': <'x'>, 'revision': <uint64 3>, 'answer': <'maybe'>}",
            "{'id': <'x'>, 'revision': <'3'>, 'answer': <'deny'>}",
        ] {
            assert!(
                AttentionAnswer::from_variant(&request(malformed)).is_err(),
                "{malformed}"
            );
        }
        assert_eq!(
            shown_entry(&request("{'id': <'/claude/c-1'>}")),
            Ok(DeskAttentionId::from_request("/claude/c-1".to_owned()).unwrap())
        );
        assert!(shown_entry(&glib::Variant::parse(None, "('x',)").unwrap()).is_err());
    }
}
