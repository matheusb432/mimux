//! What a terminal's program reports about itself through OSC 7501, the Program Status Protocol,
//! and when such a report asks for its owner's attention.

use super::TerminalNotification;
use crate::agents::{AgentHarness, codex_action_required};

/// What a program asks of its owner while it reports `blocked`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProgramBlock {
    Permission,
    Question,
    /// The program needs its owner to sign in.
    Authentication,
    /// The program named no kind, or one this version does not know.
    Unspecified,
}

impl ProgramBlock {
    /// Reads the protocol's `kind` word.
    #[must_use]
    pub fn from_kind(kind: Option<&str>) -> Self {
        match kind {
            Some("permission") => Self::Permission,
            Some("question") => Self::Question,
            Some("auth") => Self::Authentication,
            _ => Self::Unspecified,
        }
    }
}

/// A program's own word for what it does, as its root status record says.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProgramState {
    Idle,
    Working,
    Done,
    Blocked(ProgramBlock),
    Error,
    /// A word this version does not know.
    Other,
}

impl ProgramState {
    /// Reads the protocol's `state` and `kind` words.
    #[must_use]
    pub fn from_words(state: &str, kind: Option<&str>) -> Self {
        match state {
            "idle" => Self::Idle,
            "working" => Self::Working,
            "done" => Self::Done,
            "blocked" => Self::Blocked(ProgramBlock::from_kind(kind)),
            "error" => Self::Error,
            _ => Self::Other,
        }
    }

    /// Whether the owner has something to see: a finished turn, a question, or a failure.
    const fn asks_for_attention(self) -> bool {
        matches!(self, Self::Done | Self::Blocked(_) | Self::Error)
    }
}

/// One root status report: the state, the program that sent it, and its message.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProgramStatus {
    pub state: ProgramState,
    /// The program's name for itself, such as `codex`; empty when it gave none.
    pub app: String,
    pub message: String,
}

impl ProgramStatus {
    /// What a notification says about this status, which only asking states have.
    fn notice(&self) -> Option<TerminalNotification> {
        let program = program_name(&self.app);
        let title = match self.state {
            ProgramState::Done => format!("{program} finished"),
            ProgramState::Blocked(ProgramBlock::Permission) => {
                format!("{program} needs permission")
            }
            ProgramState::Blocked(ProgramBlock::Question) => format!("{program} asks"),
            ProgramState::Blocked(ProgramBlock::Authentication) => {
                format!("{program} needs you to sign in")
            }
            ProgramState::Blocked(ProgramBlock::Unspecified) => format!("{program} is waiting"),
            ProgramState::Error => format!("{program}'s turn failed"),
            ProgramState::Idle | ProgramState::Working | ProgramState::Other => return None,
        };
        TerminalNotification::from_text(&title, &self.message)
    }
}

/// Names a known agent as its notifications do, and any other program by its own word.
fn program_name(app: &str) -> &str {
    match app {
        "claude" | "claude-code" | "claude_code" => AgentHarness::ClaudeCode.agent_name(),
        "codex" => AgentHarness::Codex.agent_name(),
        "" => "The program",
        app => app,
    }
}

/// One terminal's program status and its turn counter, which rises each time the status leaves
/// `working`, and when either change asks for attention.
///
/// A turn that ends on an asking state raises attention once, through its turn report; a status
/// reached outside a turn, such as a sign-in a program asks for as it starts, raises it through
/// its status report.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProgramActivity {
    status: Option<ProgramStatus>,
    turn: u64,
    codex_title_alerted: bool,
}

impl ProgramActivity {
    /// What a status snapshot says, taken without raising attention.
    #[must_use]
    pub fn new(status: Option<ProgramStatus>, turn: u64, title: &str) -> Self {
        let mut activity = Self {
            status,
            turn,
            codex_title_alerted: false,
        };
        activity.codex_title_alerted = activity.codex_working() && codex_action_required(title);
        activity
    }

    fn codex_working(&self) -> bool {
        self.status
            .as_ref()
            .is_some_and(|status| status.app == "codex" && status.state == ProgramState::Working)
    }

    /// Codex can queue a question without ending its turn or reporting a block.
    pub fn report_title(&mut self, title: &str) -> Option<TerminalNotification> {
        if !codex_action_required(title) {
            self.codex_title_alerted = false;
        } else if !self.codex_title_alerted && self.codex_working() {
            self.codex_title_alerted = true;
            return TerminalNotification::from_text("Codex asks", "");
        }
        None
    }

    /// Takes a new root status, `None` once the program cleared it.
    pub fn report_status(&mut self, status: Option<ProgramStatus>) -> Option<TerminalNotification> {
        let previous = self.state();
        self.status = status;
        let state = self.state()?;
        let outside_turn = previous != Some(ProgramState::Working);
        (outside_turn && state.asks_for_attention() && previous != Some(state))
            .then(|| self.notice())
            .flatten()
    }

    /// Takes the end of a turn: the counter after it and the word it ended on, which carries no
    /// `blocked` kind; the current status supplies it.
    pub fn end_turn(&mut self, turn: u64, ended_on: ProgramState) -> Option<TerminalNotification> {
        let advanced = turn > self.turn;
        self.turn = self.turn.max(turn);
        let ends_on_current = self.state().is_some_and(|state| {
            std::mem::discriminant(&state) == std::mem::discriminant(&ended_on)
        });
        (advanced && ended_on.asks_for_attention() && ends_on_current)
            .then(|| self.notice())
            .flatten()
    }

    /// Takes a snapshot after reports were missed, raising attention for a turn that ended on an
    /// asking state or a new asking status meanwhile.
    pub fn recover(&mut self, snapshot: Self) -> Option<TerminalNotification> {
        let previous = self.state();
        let advanced = snapshot.turn > self.turn;
        let alerted = self.codex_title_alerted;
        *self = snapshot;
        let state = self.state()?;
        if self.codex_title_alerted && !alerted {
            return TerminalNotification::from_text("Codex asks", "");
        }
        if alerted && self.codex_question() {
            return None;
        }
        (state.asks_for_attention() && (advanced || previous != Some(state)))
            .then(|| self.notice())
            .flatten()
    }

    fn state(&self) -> Option<ProgramState> {
        self.status.as_ref().map(|status| status.state)
    }

    fn codex_question(&self) -> bool {
        self.status.as_ref().is_some_and(|status| {
            status.app == "codex"
                && matches!(
                    status.state,
                    ProgramState::Blocked(ProgramBlock::Question | ProgramBlock::Unspecified)
                )
        })
    }

    fn notice(&self) -> Option<TerminalNotification> {
        if self.codex_title_alerted && self.codex_question() {
            return None;
        }
        self.status.as_ref().and_then(ProgramStatus::notice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(state: &str, kind: Option<&str>) -> ProgramStatus {
        ProgramStatus {
            state: ProgramState::from_words(state, kind),
            app: "codex".to_owned(),
            message: String::new(),
        }
    }

    fn said(notice: Option<TerminalNotification>) -> Option<String> {
        notice.map(|notice| notice.to_string())
    }

    #[test]
    fn a_turn_raises_attention_once_when_it_ends_on_an_asking_state() {
        let mut activity = ProgramActivity::default();
        assert_eq!(activity.report_status(Some(status("idle", None))), None);
        assert_eq!(activity.report_status(Some(status("working", None))), None);
        assert_eq!(activity.report_status(Some(status("done", None))), None);
        assert_eq!(
            said(activity.end_turn(1, ProgramState::Done)).as_deref(),
            Some("Codex finished")
        );
        assert_eq!(activity.end_turn(1, ProgramState::Done), None);

        activity.report_status(Some(status("working", None)));
        activity.report_status(Some(status("blocked", Some("permission"))));
        assert_eq!(
            said(activity.end_turn(2, ProgramState::from_words("blocked", None))).as_deref(),
            Some("Codex needs permission")
        );
    }

    #[test]
    fn a_blocked_question_and_its_title_raise_one_notice_in_either_order() {
        let title = "[ ! ] Action Required";
        let blocked = ProgramState::Blocked(ProgramBlock::Unspecified);
        for title_first in [false, true] {
            let mut activity = ProgramActivity::default();
            activity.report_status(Some(status("working", None)));
            if title_first {
                assert_eq!(
                    said(activity.report_title(title)).as_deref(),
                    Some("Codex asks")
                );
            }
            assert_eq!(
                activity.report_status(Some(status("blocked", Some("question")))),
                None
            );
            assert_eq!(activity.report_title(title), None);
            assert_eq!(activity.end_turn(1, blocked).is_some(), !title_first);
        }
    }

    #[test]
    fn an_interrupted_turn_raises_nothing() {
        let mut activity = ProgramActivity::new(Some(status("working", None)), 4, "");
        assert_eq!(activity.report_status(Some(status("idle", None))), None);
        assert_eq!(activity.end_turn(5, ProgramState::Idle), None);
    }

    #[test]
    fn asking_outside_a_turn_raises_attention_through_the_status() {
        let mut activity = ProgramActivity::new(Some(status("idle", None)), 0, "");
        assert_eq!(
            said(activity.report_status(Some(status("blocked", Some("auth"))))).as_deref(),
            Some("Codex needs you to sign in")
        );
        assert_eq!(
            activity.report_status(Some(status("blocked", Some("auth")))),
            None
        );
        assert_eq!(
            said(activity.report_status(Some(status("blocked", Some("question"))))).as_deref(),
            Some("Codex asks")
        );
        assert_eq!(
            said(activity.report_status(Some(status("error", None)))).as_deref(),
            Some("Codex's turn failed")
        );
        assert_eq!(activity.report_status(None), None);
    }

    #[test]
    fn a_turn_ending_on_another_state_than_the_current_one_raises_nothing() {
        let mut activity = ProgramActivity::new(Some(status("working", None)), 0, "");
        activity.report_status(Some(status("done", None)));
        activity.report_status(Some(status("working", None)));
        assert_eq!(activity.end_turn(1, ProgramState::Done), None);
    }

    #[test]
    fn recovery_raises_attention_for_what_changed_while_reports_were_missed() {
        let mut activity = ProgramActivity::new(Some(status("working", None)), 3, "");
        assert_eq!(
            said(activity.recover(ProgramActivity::new(Some(status("done", None)), 4, "")))
                .as_deref(),
            Some("Codex finished")
        );
        assert_eq!(
            activity.recover(ProgramActivity::new(Some(status("done", None)), 4, "")),
            None
        );
        assert_eq!(
            said(activity.recover(ProgramActivity::new(Some(status("done", None)), 6, "")))
                .as_deref(),
            Some("Codex finished")
        );
        assert_eq!(
            activity.recover(ProgramActivity::new(Some(status("working", None)), 6, "")),
            None
        );
    }

    #[test]
    fn notices_name_known_agents_and_carry_the_programs_message() {
        let mut activity = ProgramActivity::default();
        let notice = activity.report_status(Some(ProgramStatus {
            state: ProgramState::Error,
            app: "claude".to_owned(),
            message: "rate limited".to_owned(),
        }));
        assert_eq!(
            said(notice).as_deref(),
            Some("Claude's turn failed: rate limited")
        );
        let notice = ProgramActivity::default().report_status(Some(ProgramStatus {
            state: ProgramState::Blocked(ProgramBlock::Unspecified),
            app: String::new(),
            message: String::new(),
        }));
        assert_eq!(said(notice).as_deref(), Some("The program is waiting"));
    }
}
