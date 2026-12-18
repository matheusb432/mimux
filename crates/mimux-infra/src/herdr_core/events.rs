//! The lines `hc events --json` prints, decoded at the adapter's boundary, and the view of this
//! machine's sessions they keep current.
//!
//! The first line is the subscription's snapshot; each later line is a JSON-RPC notification: an
//! `event` with its sequence, type, terminal, and data, a `heartbeat`, or `missed` with a fresh
//! snapshot for a subscriber that fell behind.

use std::collections::HashMap;

use mimux_application::ports::terminal_activity_client::TerminalPaneInspection;
use mimux_models::{
    SessionName,
    terminal_activity::{
        TerminalNotification, TerminalPaneId,
        program_status::{ProgramActivity, ProgramState, ProgramStatus},
    },
};
use serde::Deserialize;

use super::{reply::TerminalState, terminal_name::HerdrTerminalName};

/// A snapshot of the terminals and the sequence that events after it continue.
#[derive(Debug, Deserialize)]
pub(super) struct EventSnapshot {
    seq: u64,
    terminals: Vec<EventTerminal>,
}

/// A terminal record, reduced to what activity reads.
#[derive(Debug, Deserialize)]
struct EventTerminal {
    /// `t7` for this machine's terminals, `machine/t7` for another machine's.
    address: String,
    name: Option<String>,
    state: TerminalState,
    #[serde(default)]
    title: String,
    foreground: Option<EventForeground>,
    status: Option<EventStatus>,
    #[serde(default)]
    turn: u64,
}

#[derive(Debug, Deserialize)]
struct EventForeground {
    name: String,
}

/// One OSC 7501 record as herdr-core stores it.
#[derive(Debug, Deserialize)]
struct EventStatus {
    state: String,
    kind: Option<String>,
    #[serde(default)]
    app: String,
    #[serde(default)]
    msg: String,
}

impl EventStatus {
    fn into_status(self) -> ProgramStatus {
        ProgramStatus {
            state: ProgramState::from_words(&self.state, self.kind.as_deref()),
            app: self.app,
            message: self.msg,
        }
    }
}

#[derive(Debug, Deserialize)]
struct Notification {
    method: String,
    #[serde(default)]
    params: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct EventParams {
    seq: u64,
    #[serde(rename = "type")]
    event_type: String,
    terminal: Option<String>,
    #[serde(default)]
    data: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct StatusData {
    status: Option<EventStatus>,
}

#[derive(Debug, Deserialize)]
struct TurnData {
    turn: u64,
    state: String,
}

#[derive(Debug, Deserialize)]
struct TitleData {
    title: String,
}

/// What changed for one session that its observer reports.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum SessionChange {
    Attention(TerminalNotification),
    TitleSet,
    Ended,
}

/// One of this machine's live terminals that a session name addresses.
#[derive(Debug)]
struct ViewSession {
    name: SessionName,
    /// The terminal's number, which its address writes.
    pane: TerminalPaneId,
    title: String,
    foreground: String,
    program: ProgramActivity,
}

impl ViewSession {
    /// Takes over what the view knew of this session before a snapshot replaced it, reporting
    /// the snapshot's attention and title changes.
    fn carry_over(&mut self, known: Self) -> Vec<(SessionName, SessionChange)> {
        let snapshot = std::mem::replace(&mut self.program, known.program);
        let attention = self.program.recover(snapshot).map(SessionChange::Attention);
        let title = (known.title != self.title).then_some(SessionChange::TitleSet);
        attention
            .into_iter()
            .chain(title)
            .map(|change| (self.name.clone(), change))
            .collect()
    }
}

/// This machine's live, named terminals as the event stream describes them.
#[derive(Debug, Default)]
pub(super) struct HerdrCoreView {
    seq: u64,
    /// Keyed by terminal address, which events name.
    sessions: HashMap<String, ViewSession>,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum EventLineError {
    #[error("herdr-core printed an event line that is not the JSON it prints: {0}")]
    Json(#[from] serde_json::Error),
}

impl EventSnapshot {
    pub(super) fn decode(line: &[u8]) -> Result<Self, EventLineError> {
        Ok(serde_json::from_slice(line)?)
    }
}

impl HerdrCoreView {
    /// One pane per session, which the session shows.
    pub(super) fn panes(&self) -> Vec<TerminalPaneInspection> {
        self.sessions
            .values()
            .map(|session| TerminalPaneInspection {
                session_name: session.name.clone(),
                pane_id: session.pane,
                foreground_process_name: session.foreground.clone(),
                displayed: true,
                title: session.title.clone(),
            })
            .collect()
    }

    /// Replaces the view with `snapshot`, reporting what changed since the view's last facts:
    /// attention a program's missed reports raised, new titles, and ended sessions.
    pub(super) fn recover(&mut self, snapshot: EventSnapshot) -> Vec<(SessionName, SessionChange)> {
        let mut changes = Vec::new();
        let mut previous = std::mem::take(&mut self.sessions);
        self.seq = snapshot.seq;
        for terminal in snapshot.terminals {
            let Some((address, mut session)) = view_session(terminal) else {
                continue;
            };
            match previous.remove(&address) {
                Some(known) if known.name == session.name => {
                    changes.extend(session.carry_over(known));
                }
                // The address now holds another session, so the one it held ended.
                Some(known) => changes.push((known.name, SessionChange::Ended)),
                None => {}
            }
            self.sessions.insert(address, session);
        }
        changes.extend(
            previous
                .into_values()
                .map(|session| (session.name, SessionChange::Ended)),
        );
        changes
    }

    /// Applies one notification line, reporting what it changed for a session.
    pub(super) fn apply(
        &mut self,
        line: &[u8],
    ) -> Result<Vec<(SessionName, SessionChange)>, EventLineError> {
        let notification: Notification = serde_json::from_slice(line)?;
        match notification.method.as_str() {
            "event" => {
                let event: EventParams = serde_json::from_value(notification.params)?;
                if event.seq <= self.seq {
                    return Ok(Vec::new());
                }
                self.seq = event.seq;
                self.apply_event(event)
            }
            "missed" => Ok(self.recover(serde_json::from_value(notification.params)?)),
            _ => Ok(Vec::new()),
        }
    }

    fn apply_event(
        &mut self,
        event: EventParams,
    ) -> Result<Vec<(SessionName, SessionChange)>, EventLineError> {
        let Some(address) = event.terminal else {
            return Ok(Vec::new());
        };
        let change = match event.event_type.as_str() {
            "created" | "restarted" => {
                let terminal: EventTerminal = serde_json::from_value(event.data)?;
                return Ok(self.replace(&address, terminal));
            }
            "finished" | "removed" => {
                return Ok(self
                    .sessions
                    .remove(&address)
                    .map(|session| (session.name, SessionChange::Ended))
                    .into_iter()
                    .collect());
            }
            "status" => {
                let data: StatusData = serde_json::from_value(event.data)?;
                self.session(&address).and_then(|session| {
                    let status = data.status.map(EventStatus::into_status);
                    session
                        .program
                        .report_status(status)
                        .map(SessionChange::Attention)
                })
            }
            "turn" => {
                let data: TurnData = serde_json::from_value(event.data)?;
                self.session(&address).and_then(|session| {
                    let ended_on = ProgramState::from_words(&data.state, None);
                    session
                        .program
                        .end_turn(data.turn, ended_on)
                        .map(SessionChange::Attention)
                })
            }
            "title" => {
                let data: TitleData = serde_json::from_value(event.data)?;
                let Some(session) = self.session(&address) else {
                    return Ok(Vec::new());
                };
                session.title = data.title;
                let attention = session.program.report_title(&session.title);
                return Ok(attention
                    .into_iter()
                    .map(SessionChange::Attention)
                    .chain([SessionChange::TitleSet])
                    .map(|change| (session.name.clone(), change))
                    .collect());
            }
            "foreground" => {
                let foreground: Option<EventForeground> = serde_json::from_value(event.data)?;
                if let Some(session) = self.session(&address) {
                    session.foreground =
                        foreground.map_or_else(String::new, |foreground| foreground.name);
                }
                None
            }
            "lost" => {
                if let Some(session) = self.session(&address) {
                    session.foreground.clear();
                }
                None
            }
            _ => None,
        };
        Ok(change
            .and_then(|change| Some((self.sessions.get(&address)?.name.clone(), change)))
            .into_iter()
            .collect())
    }

    /// Takes a whole record for `address`, ending the session it held when its name changed.
    fn replace(
        &mut self,
        address: &str,
        terminal: EventTerminal,
    ) -> Vec<(SessionName, SessionChange)> {
        let previous = self.sessions.remove(address);
        let mut changes = Vec::new();
        match view_session(terminal) {
            Some((address, session)) => {
                if let Some(previous) = previous
                    && previous.name != session.name
                {
                    changes.push((previous.name, SessionChange::Ended));
                }
                self.sessions.insert(address, session);
            }
            None => changes.extend(previous.map(|previous| (previous.name, SessionChange::Ended))),
        }
        changes
    }

    fn session(&mut self, address: &str) -> Option<&mut ViewSession> {
        self.sessions.get_mut(address)
    }
}

/// The session a terminal record holds: a live terminal of this machine whose name a session
/// name addresses.
fn view_session(terminal: EventTerminal) -> Option<(String, ViewSession)> {
    if terminal.state != TerminalState::Live {
        return None;
    }
    let pane = TerminalPaneId::from_herdr_core_address(&terminal.address)?;
    let name = SessionName::try_new(terminal.name?).ok()?;
    HerdrTerminalName::try_from(&name).ok()?;
    let status = terminal.status.map(EventStatus::into_status);
    Some((
        terminal.address,
        ViewSession {
            name,
            pane,
            program: ProgramActivity::new(status, terminal.turn, &terminal.title),
            title: terminal.title,
            foreground: terminal
                .foreground
                .map_or_else(String::new, |foreground| foreground.name),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(raw: &str) -> SessionName {
        SessionName::try_new(raw.to_owned()).unwrap()
    }

    fn snapshot(json: &str) -> EventSnapshot {
        EventSnapshot::decode(json.as_bytes()).unwrap()
    }

    fn view_of(json: &str) -> HerdrCoreView {
        let mut view = HerdrCoreView::default();
        assert_eq!(view.recover(snapshot(json)), []);
        view
    }

    fn event(seq: u64, event_type: &str, terminal: &str, data: &str) -> String {
        format!(
            r#"{{"jsonrpc":"2.0","method":"event","params":{{"seq":{seq},"type":"{event_type}","terminal":"{terminal}","data":{data}}}}}"#
        )
    }

    fn lists(view: &HerdrCoreView, session: &str) -> bool {
        view.panes()
            .iter()
            .any(|pane| pane.session_name == name(session))
    }

    fn apply(view: &mut HerdrCoreView, line: &str) -> Vec<(SessionName, SessionChange)> {
        view.apply(line.as_bytes()).unwrap()
    }

    fn attention(session: &str, text: &str) -> (SessionName, SessionChange) {
        let (title, body) = text.split_once(": ").unwrap_or((text, ""));
        (
            name(session),
            SessionChange::Attention(TerminalNotification::from_text(title, body).unwrap()),
        )
    }

    const WORK: &str = r#"{"seq":5,"terminals":[
        {"address":"t1","name":"work","state":"live","title":"~/projects","foreground":{"name":"zsh","pid":1,"argv":[],"cwd":"/"},"status":null,"turn":0},
        {"address":"t2","state":"live","title":"","foreground":null},
        {"address":"t3","name":"t9","state":"live"},
        {"address":"t4","name":"old","state":"finished"},
        {"address":"box/t1","name":"far","state":"live"}
    ]}"#;

    #[test]
    fn sessions_are_this_machines_live_terminals_a_session_name_addresses() {
        let view = view_of(WORK);

        assert_eq!(
            view.panes(),
            [TerminalPaneInspection {
                session_name: name("work"),
                pane_id: TerminalPaneId::new(1),
                foreground_process_name: "zsh".to_owned(),
                displayed: true,
                title: "~/projects".to_owned(),
            }]
        );
        assert!(lists(&view, "work"));
        assert!(!lists(&view, "far"));
    }

    #[test]
    fn an_agents_turn_raises_attention_when_it_ends_and_titles_report_themselves() {
        let mut view = view_of(WORK);
        let working =
            r#"{"status":{"app":"codex","state":"working"},"records":{},"reported":true}"#;
        let done = r#"{"status":{"app":"codex","state":"done"},"records":{},"reported":true}"#;

        assert_eq!(apply(&mut view, &event(6, "status", "t1", working)), []);
        assert_eq!(apply(&mut view, &event(7, "status", "t1", done)), []);
        assert_eq!(
            apply(
                &mut view,
                &event(8, "turn", "t1", r#"{"turn":1,"state":"done"}"#)
            ),
            [attention("work", "Codex finished")]
        );
        assert_eq!(
            apply(&mut view, &event(9, "title", "t1", r#"{"title":"✳ Fix"}"#)),
            [(name("work"), SessionChange::TitleSet)]
        );
        assert_eq!(view.panes()[0].title, "✳ Fix");
        assert_eq!(
            apply(&mut view, &event(9, "title", "t1", r#"{"title":"stale"}"#)),
            [],
            "events at or below the view's sequence are already applied"
        );
        assert_eq!(apply(&mut view, &event(10, "status", "t2", done)), []);
    }

    #[test]
    fn a_working_codex_alerts_once_per_flashing_question_title() {
        let mut view = view_of(WORK);
        let title =
            |seq, text: &str| event(seq, "title", "t1", &format!(r#"{{"title":"{text}"}}"#));
        let changed = (name("work"), SessionChange::TitleSet);
        let asks = attention("work", "Codex asks");
        let first = "[ ! ] Action Required";
        let second = "[ . ] Action Required";
        assert_eq!(
            apply(&mut view, &title(6, first)),
            std::slice::from_ref(&changed)
        );
        apply(&mut view, &title(7, "Running"));
        let working = r#"{"status":{"app":"codex","state":"working"}}"#;
        apply(&mut view, &event(8, "status", "t1", working));
        assert_eq!(
            apply(&mut view, &title(9, first)),
            [asks.clone(), changed.clone()]
        );
        assert_eq!(
            apply(&mut view, &title(10, second)),
            std::slice::from_ref(&changed)
        );
        apply(&mut view, &title(11, "Running"));
        assert_eq!(apply(&mut view, &title(12, second)), [asks, changed]);
    }

    #[test]
    fn recovering_a_working_codex_question_alerts_on_entry() {
        let mut view = view_of(WORK);
        let waiting = r#"{"seq":10,"terminals":[
            {"address":"t1","name":"work","state":"live","title":"[ ! ] Action Required","status":{"app":"codex","state":"working"}}
        ]}"#;
        assert_eq!(
            view.recover(snapshot(waiting)),
            [
                attention("work", "Codex asks"),
                (name("work"), SessionChange::TitleSet)
            ]
        );
        assert_eq!(view.recover(snapshot(waiting)), []);
    }

    #[test]
    fn foregrounds_follow_the_program_and_ended_terminals_leave_the_view() {
        let mut view = view_of(WORK);
        apply(
            &mut view,
            &event(
                6,
                "foreground",
                "t1",
                r#"{"name":"codex","pid":2,"argv":[],"cwd":"/"}"#,
            ),
        );
        assert_eq!(view.panes()[0].foreground_process_name, "codex");

        assert_eq!(
            apply(
                &mut view,
                &event(
                    7,
                    "finished",
                    "t1",
                    r#"{"reason":"exited","exit_code":0,"signal":null,"finished_ms":1}"#
                )
            ),
            [(name("work"), SessionChange::Ended)]
        );
        assert_eq!(view.panes(), []);

        let created = r#"{"address":"t5","name":"next","state":"live","title":"","foreground":null,"status":null,"turn":0}"#;
        assert_eq!(apply(&mut view, &event(8, "created", "t5", created)), []);
        assert!(lists(&view, "next"));
        assert_eq!(
            apply(&mut view, &event(9, "removed", "t5", "{}")),
            [(name("next"), SessionChange::Ended)]
        );
    }

    #[test]
    fn a_missed_snapshot_raises_what_changed_meanwhile_and_ends_what_went() {
        let mut view = view_of(
            r#"{"seq":1,"terminals":[
                {"address":"t1","name":"work","state":"live","title":"a","status":{"app":"codex","state":"working"},"turn":2},
                {"address":"t2","name":"gone","state":"live"}
            ]}"#,
        );
        let missed = r#"{"jsonrpc":"2.0","method":"missed","params":{"seq":40,"terminals":[
            {"address":"t1","name":"work","state":"live","title":"b","status":{"app":"codex","state":"blocked","kind":"question","msg":"Which file?"},"turn":3}
        ]}}"#;

        let mut changes = apply(&mut view, missed);
        changes.sort_by_key(|(session, _)| session.to_string());
        assert_eq!(
            changes,
            [
                (name("gone"), SessionChange::Ended),
                attention("work", "Codex asks: Which file?"),
                (name("work"), SessionChange::TitleSet),
            ]
        );
        assert_eq!(
            apply(&mut view, &event(40, "title", "t1", r#"{"title":"old"}"#)),
            []
        );
        assert_eq!(
            apply(
                &mut view,
                r#"{"jsonrpc":"2.0","method":"heartbeat","params":{"seq":40}}"#
            ),
            []
        );
    }

    #[test]
    fn a_snapshot_that_gives_an_address_another_name_ends_the_session_it_held() {
        let mut view =
            view_of(r#"{"seq":1,"terminals":[{"address":"t1","name":"work","state":"live"}]}"#);

        assert_eq!(
            view.recover(snapshot(
                r#"{"seq":1,"terminals":[{"address":"t1","name":"next","state":"live"}]}"#
            )),
            [(name("work"), SessionChange::Ended)]
        );
        assert!(lists(&view, "next"));
    }

    #[test]
    fn lines_that_are_not_herdr_cores_json_are_errors() {
        let mut view = HerdrCoreView::default();
        assert!(view.apply(b"not json").is_err());
        assert!(
            view.apply(br#"{"method":"event","params":{"type":"title"}}"#)
                .is_err()
        );
        assert!(EventSnapshot::decode(b"{}").is_err());
    }
}
